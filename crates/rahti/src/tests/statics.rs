//! Where static files are read from.

use super::*;

/// `rahti.config.json` decides, and the generated router passes it in.
#[test]
fn the_configured_directory_is_used() {
    // The override is a process-wide environment variable, so this asserts
    // the path every test run takes: nothing set, the default honoured.
    assert!(
        std::env::var_os(PUBLIC_DIR_ENV).is_none(),
        "{PUBLIC_DIR_ENV} is set in this shell"
    );
    assert_eq!(public_dir("public"), PathBuf::from("public"));
    assert_eq!(public_dir("assets/static"), PathBuf::from("assets/static"));
}

/// A path nothing answers: the 404 page for a browser, Problem Details for a
/// client that asked for JSON, whatever the method. Another answer of the
/// service behind it, such as the auth guard's redirect, is left alone.
#[tokio::test]
async fn an_unclaimed_path_is_a_problem_for_an_api_client() {
    let app = |status: StatusCode| {
        let page = move || async move { (status, "the page") };
        public_files(
            tower_http::services::ServeDir::new("no-such-directory")
                .not_found_service(axum::routing::any(page)),
            axum::routing::any(page),
        )
    };
    let ask = |method: Method, accept: &'static str, known: bool, status: StatusCode| async move {
        let mut request = Request::builder()
            .method(method)
            .uri("/api/nothing")
            .header(axum::http::header::ACCEPT, accept)
            .body(axum::body::Body::empty())
            .unwrap();
        if known {
            request.extensions_mut().insert(PublicPath::Missing);
        }
        let response = app(status).oneshot(request).await.unwrap();
        let problem = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .is_some_and(|kind| kind == "application/problem+json");
        (response.status(), problem)
    };
    let missing = StatusCode::NOT_FOUND;
    for known in [true, false] {
        assert_eq!(
            ask(Method::GET, "application/json", known, missing).await,
            (missing, true)
        );
        assert_eq!(
            ask(Method::GET, "text/html", known, missing).await,
            (missing, false)
        );
    }
    assert_eq!(
        ask(Method::POST, "application/json", false, missing).await,
        (missing, true)
    );
    assert_eq!(
        ask(Method::GET, "application/json", true, StatusCode::SEE_OTHER).await,
        (StatusCode::SEE_OTHER, false)
    );
}
