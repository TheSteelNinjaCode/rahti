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

/// A page may hand back any response axum takes: what it renders or a
/// redirect from one function, and headers of its own.
#[tokio::test]
async fn a_page_returns_any_response() {
    use axum::http::HeaderMap;
    use axum::response::{IntoResponse, Redirect, Response};

    fn shown() -> crate::Html {
        crate::Html::from_raw("page".to_string())
    }
    async fn either(uri: axum::http::Uri) -> crate::Result<Response> {
        if uri.query().is_some() {
            return Ok(Redirect::permanent("/moved").into_response());
        }
        let mut response = shown().into_response();
        response
            .headers_mut()
            .insert("link", "</es>; rel=\"alternate\"".parse().unwrap());
        Ok(response)
    }
    async fn listed() -> ([(&'static str, &'static str); 1], crate::Html) {
        ([("x-robots-tag", "noindex")], shown())
    }
    async fn mapped() -> (StatusCode, HeaderMap, crate::Html) {
        (StatusCode::GONE, HeaderMap::new(), shown())
    }
    async fn text() -> String {
        "as it is".to_string()
    }
    let router = Router::new()
        .route("/either", page("src/app/either/page.rs", either))
        .route("/listed", page("src/app/listed/page.rs", listed))
        .route("/mapped", page("src/app/mapped/page.rs", mapped))
        .route("/text", page("src/app/text/page.rs", text));
    let ask = async |path: &str| {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        router.clone().oneshot(request).await.unwrap()
    };
    let is_page = |response: &Response| {
        response
            .extensions()
            .get::<crate::html::PageBody>()
            .is_some()
    };

    let response = ask("/either").await;
    assert_eq!(response.headers()["link"], "</es>; rel=\"alternate\"");
    assert!(is_page(&response));
    let response = ask("/either?old").await;
    assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(response.headers()["location"], "/moved");
    assert!(!is_page(&response));
    let response = ask("/listed").await;
    assert_eq!(response.headers()["x-robots-tag"], "noindex");
    assert!(is_page(&response));
    let response = ask("/mapped").await;
    assert_eq!(response.status(), StatusCode::GONE);
    assert!(is_page(&response));
    let response = ask("/text").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(!is_page(&response));
}
