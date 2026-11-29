use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use axum::response::IntoResponse;
use axum::routing::get;
use tower::ServiceExt;

use super::*;

fn app() -> Router {
    let page = "<p>compressible markup</p>".repeat(200);
    Router::new()
        .route(
            "/page",
            get({
                let page = page.clone();
                move || async move { crate::Html::from_raw(page) }
            }),
        )
        .route("/tiny", get(|| async { "ok" }))
        .route(
            "/stream",
            get({
                let page = page.clone();
                move || async move { ([(header::CONTENT_TYPE, "text/event-stream")], page) }
            }),
        )
        .route(
            "/video",
            get(move || async move { ([(header::CONTENT_TYPE, "video/mp4")], page).into_response() }),
        )
        .layer(layer())
}

async fn encoding(path: &str, accept: Option<&str>) -> (Option<String>, usize) {
    let mut request = Request::builder().uri(path);
    if let Some(accept) = accept {
        request = request.header(header::ACCEPT_ENCODING, accept);
    }
    let response = app()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let encoding = response
        .headers()
        .get(header::CONTENT_ENCODING)
        .map(|value| value.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (encoding, body.len())
}

#[tokio::test]
async fn a_page_is_compressed_with_the_encoding_the_browser_accepts() {
    let (plain, plain_len) = encoding("/page", None).await;
    let (brotli, brotli_len) = encoding("/page", Some("gzip, deflate, br")).await;
    let (gzip, gzip_len) = encoding("/page", Some("gzip")).await;

    assert_eq!(plain, None);
    assert_eq!(brotli.as_deref(), Some("br"));
    assert_eq!(gzip.as_deref(), Some("gzip"));
    assert!(brotli_len < plain_len / 10, "{brotli_len} of {plain_len}");
    assert!(gzip_len < plain_len / 10, "{gzip_len} of {plain_len}");
}

#[tokio::test]
async fn streams_small_bodies_and_compressed_media_are_left_alone() {
    for path in ["/tiny", "/stream", "/video"] {
        let (encoding, _) = encoding(path, Some("gzip, br")).await;
        assert_eq!(encoding, None, "{path}");
    }
}
