//! The CSRF cookie of a server outside development. A binary of its own: the
//! mode is read once for a process, and every other test runs in development.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::routing::get;
use axum::{Router, response::Response};
use rahti::Html;
use tower::ServiceExt;

const HOST: &str = "127.0.0.1:3000";

fn app() -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { Html::from_raw("<p>hello</p>".to_string()) }).post(|| async { "ran" }),
        )
        .layer(rahti::csrf())
}

async fn visit(cookies: &str) -> Response {
    let request = Request::get("/")
        .header("host", HOST)
        .header("cookie", cookies)
        .body(Body::empty())
        .expect("a request");
    app().oneshot(request).await.expect("an answer")
}

fn set_cookies(response: &Response) -> Vec<&str> {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|value| value.to_str().expect("text"))
        .collect()
}

/// The browser holds what development set on this port, and reads that name
/// first on plain HTTP: until it is gone, every rpc is refused.
#[tokio::test]
async fn a_page_expires_the_token_development_left_on_this_port() {
    // SAFETY: the only test of this binary, before anything reads the mode.
    unsafe { std::env::set_var("RAHTI_DEV", "0") };

    let first = visit("pp_csrf_3000=old; theme=dark").await;
    let set = set_cookies(&first);
    assert_eq!(set[0], "pp_csrf_3000=; Path=/; Max-Age=0");
    assert!(set[1].starts_with("__Host-pp_csrf="), "{set:?}");
    assert!(set[1].ends_with("; Secure"), "{set:?}");
    assert_eq!(set.len(), 2);

    // A browser that already has its token keeps it.
    let held = visit("__Host-pp_csrf=mine; pp_csrf_3000=old").await;
    assert_eq!(set_cookies(&held), ["pp_csrf_3000=; Path=/; Max-Age=0"]);

    // Another port's token is another application's.
    let clean = visit("__Host-pp_csrf=mine; pp_csrf_3001=theirs").await;
    assert_eq!(set_cookies(&clean), [""; 0]);

    // The development token itself is still no token here.
    let call = Request::post("/")
        .header("host", HOST)
        .header("x-pp-function", "save")
        .header("cookie", "pp_csrf_3000=old")
        .header("x-csrf-token", "old")
        .body(Body::empty())
        .expect("a request");
    let refused = app().oneshot(call).await.expect("an answer");
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
}
