use std::fs;

use axum::http::Request;
use tower::ServiceExt;

use super::*;

fn directory(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rahti-assets-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("css")).unwrap();
    fs::create_dir_all(dir.join("js")).unwrap();
    fs::write(dir.join("css/styles.css"), "body { margin: 0 }").unwrap();
    fs::write(dir.join("js/main.js"), "import './runtime.js';").unwrap();
    dir
}

async fn fetch(dir: &Path, url: &str) -> (StatusCode, Option<String>, String) {
    let response = routes_with(Served {
        public_dir: dir.to_path_buf(),
        version: Some("abc123".to_string()),
    })
    .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
    .await
    .unwrap();
    let status = response.status();
    let cache = response
        .headers()
        .get(header::CACHE_CONTROL)
        .map(|value| value.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, cache, String::from_utf8_lossy(&body).into_owned())
}

#[test]
fn a_root_path_is_moved_under_the_version_and_nothing_else_is() {
    let prefix = Some("/_rahti/v/abc123");

    assert_eq!(
        versioned(prefix, "/css/styles.css"),
        "/_rahti/v/abc123/css/styles.css"
    );
    assert_eq!(versioned(prefix, "img/logo.png"), "img/logo.png");
    assert_eq!(
        versioned(prefix, "//cdn.example/a.js"),
        "//cdn.example/a.js"
    );
    assert_eq!(
        versioned(prefix, "https://cdn.example/a.js"),
        "https://cdn.example/a.js"
    );
    // Development and a static export install no prefix.
    assert_eq!(versioned(None, "/css/styles.css"), "/css/styles.css");
}

#[test]
fn a_versioned_url_names_the_file_it_stands_for() {
    assert_eq!(
        unversioned("/_rahti/v/abc123/js/main.js"),
        Some("/js/main.js")
    );
    assert_eq!(unversioned("/js/main.js"), None);
    assert_eq!(unversioned("/_rahti/v/abc123"), None);
    assert!(is_client_registry("/_rahti/v/abc123/_rahti/client.js"));
    assert!(!is_client_registry("/_rahti/client.js"));
}

#[test]
fn the_version_follows_content_and_not_directory_order() {
    let dir = directory("version");
    let first = version_of(&dir, "\"registry\"");

    assert_eq!(first.len(), 12);
    assert_eq!(first, version_of(&dir, "\"registry\""));
    assert_ne!(first, version_of(&dir, "\"another registry\""));

    fs::write(dir.join("css/styles.css"), "body { margin: 1px }").unwrap();
    let edited = version_of(&dir, "\"registry\"");
    assert_ne!(first, edited);

    fs::write(dir.join("js/added.js"), "").unwrap();
    assert_ne!(edited, version_of(&dir, "\"registry\""));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_current_version_is_immutable_and_any_other_is_revalidated() {
    let dir = directory("serve");

    let (status, cache, body) = fetch(&dir, "/_rahti/v/abc123/css/styles.css").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some(IMMUTABLE));
    assert_eq!(body, "body { margin: 0 }");

    // A document from another deploy still gets the file, but not for keeps.
    let (status, cache, body) = fetch(&dir, "/_rahti/v/000000/css/styles.css").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some("no-cache"));
    assert_eq!(body, "body { margin: 0 }");

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_missing_file_and_a_path_outside_the_directory_are_not_found() {
    let dir = directory("missing");

    let (status, cache, _) = fetch(&dir, "/_rahti/v/abc123/css/absent.css").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(cache, None);

    let (status, _, _) = fetch(&dir, "/_rahti/v/abc123/../Cargo.toml").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = fetch(&dir, "/_rahti/v/abc123/%2e%2e/Cargo.toml").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_client_registry_is_served_under_the_version() {
    let dir = directory("registry");

    let (status, cache, body) = fetch(&dir, "/_rahti/v/abc123/_rahti/client.js").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.as_deref(), Some(IMMUTABLE));
    assert!(body.contains("registerClient"), "{body}");

    let _ = fs::remove_dir_all(&dir);
}
