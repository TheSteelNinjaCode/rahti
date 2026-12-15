use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::routing::MethodFilter;
use tower::ServiceExt;

use super::*;

async fn status(router: &Router, method: Method, path: &str) -> (StatusCode, Option<String>) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let allow = response
        .headers()
        .get("allow")
        .map(|allow| allow.to_str().unwrap().to_string());
    (response.status(), allow)
}

/// The routes are the ones axum's own functions make: a page answers GET
/// and HEAD, and a `route.rs` answers the methods it declares and names
/// them to any other.
#[tokio::test]
async fn a_page_and_the_methods_of_a_route_are_served_as_axum_serves_them() {
    async fn shown() -> crate::Html {
        crate::Html::from_raw("page".to_string())
    }
    async fn read() -> &'static str {
        "read"
    }
    async fn written() -> StatusCode {
        StatusCode::CREATED
    }
    let router = Router::new()
        .route("/notes", page("src/app/notes/page.rs", shown))
        .route(
            "/api/notes",
            route("src/app/api/notes/route.rs", MethodFilter::GET, read).merge(route(
                "src/app/api/notes/route.rs",
                MethodFilter::POST,
                written,
            )),
        );

    assert_eq!(
        status(&router, Method::GET, "/notes").await.0,
        StatusCode::OK
    );
    assert_eq!(
        status(&router, Method::HEAD, "/notes").await.0,
        StatusCode::OK
    );
    assert_eq!(
        status(&router, Method::POST, "/notes").await.0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        status(&router, Method::GET, "/api/notes").await.0,
        StatusCode::OK
    );
    assert_eq!(
        status(&router, Method::POST, "/api/notes").await.0,
        StatusCode::CREATED
    );
    let (refused, allow) = status(&router, Method::DELETE, "/api/notes").await;
    assert_eq!(refused, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(allow.as_deref(), Some("GET,HEAD,POST"));
}
