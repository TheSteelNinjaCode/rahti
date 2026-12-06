use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::{get, post};

use super::*;

async fn echo_cookies(headers: HeaderMap) -> String {
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string()
}

fn router() -> Router {
    Router::new()
        .route(
            "/page",
            get(|| async {
                (
                    [(
                        header::SET_COOKIE,
                        "pp_csrf_3000=token; Path=/; SameSite=Strict",
                    )],
                    "page",
                )
                    .into_response()
            }),
        )
        .route(
            "/page",
            post(|headers: HeaderMap| async move {
                let token = headers
                    .get("x-csrf-token")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("");
                format!("{}|{token}", headers["x-pp-function"].to_str().unwrap())
            }),
        )
        .route(
            "/signin",
            get(|| async { ([(header::SET_COOKIE, "session=abc; HttpOnly")], "") }),
        )
        .route(
            "/signout",
            get(|| async { ([(header::SET_COOKIE, "session=; Max-Age=0")], "") }),
        )
        .route("/cookies", get(echo_cookies))
}

/// A cookie handed out by one response goes back with the next request, and
/// a cleared one stops going.
#[tokio::test]
async fn cookies_are_kept_and_cleared_like_a_browser_does() {
    let mut browser = Client::new(router());
    assert_eq!(browser.get("/cookies").await.body, "");

    browser.get("/signin").await;
    assert_eq!(browser.cookie("session"), Some("abc"));
    assert_eq!(browser.get("/cookies").await.body, "session=abc");

    browser.get("/signout").await;
    assert_eq!(browser.cookie("session"), None);
    assert_eq!(browser.get("/cookies").await.body, "");
}

/// An rpc with no token yet loads its page for one, then sends it back in the
/// header the CSRF check compares with the cookie.
#[tokio::test]
async fn an_rpc_fetches_and_sends_the_csrf_token() {
    let mut browser = Client::new(router());
    let answer = browser.rpc("/page", "save", "{}").await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.body, "save|token");
    assert_eq!(browser.cookie("pp_csrf_3000"), Some("token"));
}

#[tokio::test]
async fn a_response_reads_as_text_json_and_a_location() {
    let router = Router::new()
        .route(
            "/json",
            get(|| async { axum::Json(serde_json::json!({ "ok": true })) }),
        )
        .route(
            "/away",
            get(|| async { axum::response::Redirect::to("/there") }),
        );
    let mut browser = Client::new(router);
    assert_eq!(browser.get("/json").await.json()["ok"], true);
    assert_eq!(browser.get("/away").await.location(), Some("/there"));
}
