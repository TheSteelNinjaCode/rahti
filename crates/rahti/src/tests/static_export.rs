use super::*;
use axum::response::{Html as AxumHtml, Redirect};
use axum::routing::get;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

struct Tree(PathBuf);

impl Tree {
    fn new(label: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rahti-static-{label}-{}-{now}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn fixed_and_declared_dynamic_pages_are_exported_with_assets() {
    let tree = Tree::new("pages");
    let public = tree.0.join("public");
    let output = tree.0.join("dist");
    fs::create_dir_all(public.join("css")).unwrap();
    fs::write(public.join("css/app.css"), "body{}").unwrap();
    let router = Router::new()
        .route("/", get(|| async { AxumHtml("home") }))
        .route("/posts/{id}", get(|| async { AxumHtml("post") }));

    let report = export_static(
        router,
        vec![
            StaticRoute::fixed("/"),
            StaticRoute::dynamic(&["/posts/{id}"], ["/posts/1", "/posts/2"]),
        ],
        &public,
        &output,
    )
    .await
    .unwrap();

    assert_eq!(report.exported, ["/", "/posts/1", "/posts/2"]);
    assert_eq!(
        fs::read_to_string(output.join("index.html")).unwrap(),
        "home"
    );
    assert_eq!(
        fs::read_to_string(output.join("posts/1/index.html")).unwrap(),
        "post"
    );
    assert!(output.join("css/app.css").is_file());
    assert!(output.join(OUTPUT_MARKER).is_file());
}

#[tokio::test]
async fn unsafe_or_unavailable_routes_are_reported() {
    let tree = Tree::new("skips");
    let router = Router::new()
        .route("/private", get(|| async { Redirect::to("/signin") }))
        .route("/api", get(|| async { "plain" }));
    let report = export_static(
        router,
        vec![
            StaticRoute::fixed("/private"),
            StaticRoute::fixed("/api"),
            StaticRoute::undeclared(&["/posts/{id}"]),
            StaticRoute::dynamic(&["/users/{id}"], ["/elsewhere"]),
            StaticRoute::dynamic(&["/files/{id}"], ["/files/a:b"]),
        ],
        tree.0.join("public"),
        tree.0.join("dist"),
    )
    .await
    .unwrap();

    assert_eq!(report.exported.len(), 0);
    assert_eq!(report.skipped.len(), 5);
    assert!(
        report.skipped.iter().any(|skip| skip.reason
            == "redirects (HTTP 303) to /signin, a page this export does not write")
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|skip| skip.reason.contains("non-HTML"))
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|skip| skip.reason.contains("static_paths"))
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|skip| skip.reason.contains("does not match"))
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|skip| skip.reason.contains("safely"))
    );
}

/// An optional catch-all with no `static_paths()` is still written at its URL
/// without a parameter; only the open-ended pattern is skipped.
#[tokio::test]
async fn an_undeclared_route_is_written_where_it_has_no_parameter() {
    let tree = Tree::new("optional-catch-all");
    let router = Router::new()
        .route("/replay", get(|| async { AxumHtml("replay") }))
        .route("/replay/{*moves}", get(|| async { AxumHtml("moves") }));
    let report = export_static(
        router,
        vec![StaticRoute::undeclared(&["/replay", "/replay/{*moves}"])],
        tree.0.join("public"),
        tree.0.join("dist"),
    )
    .await
    .unwrap();
    assert_eq!(report.exported, ["/replay"]);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.skipped[0].path, "/replay/{*moves}");
    assert!(report.skipped[0].reason.contains("static_paths"));
}

/// A page that redirects to a page the export writes is a document that
/// sends the browser there; `/` negotiating a locale is the usual one.
#[tokio::test]
async fn a_redirect_to_an_exported_page_is_written_as_a_redirect_document() {
    let tree = Tree::new("redirects");
    let output = tree.0.join("dist");
    let router = Router::new()
        .route("/", get(|| async { Redirect::temporary("/en") }))
        .route("/en", get(|| async { AxumHtml("english") }))
        // A redirect to a redirect, listed before the one it names.
        .route(
            "/start",
            get(|| async { Redirect::permanent("/old?from=start#top") }),
        )
        .route("/old", get(|| async { Redirect::permanent("/en") }));

    let report = export_static(
        router,
        vec![
            StaticRoute::fixed("/"),
            StaticRoute::fixed("/start"),
            StaticRoute::fixed("/old"),
            StaticRoute::fixed("/en"),
        ],
        tree.0.join("public"),
        &output,
    )
    .await
    .unwrap();

    assert_eq!(report.exported, ["/en"]);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(
        report.redirects,
        [
            StaticExportRedirect {
                path: "/".to_string(),
                status: 307,
                target: "/en".to_string(),
            },
            StaticExportRedirect {
                path: "/old".to_string(),
                status: 308,
                target: "/en".to_string(),
            },
            StaticExportRedirect {
                path: "/start".to_string(),
                status: 308,
                target: "/old?from=start#top".to_string(),
            },
        ]
    );
    let home = fs::read_to_string(output.join("index.html")).unwrap();
    assert!(
        home.contains(r#"<meta http-equiv="refresh" content="0; url=/en">"#),
        "{home}"
    );
    assert!(
        home.contains(r#"<link rel="canonical" href="/en">"#),
        "{home}"
    );
    assert!(home.contains(r#"<a href="/en">/en</a>"#), "{home}");
    assert!(!home.contains("<script"), "{home}");
    let start = fs::read_to_string(output.join("start/index.html")).unwrap();
    assert!(start.contains(r#"href="/old?from=start#top""#), "{start}");
    assert_eq!(
        fs::read_to_string(output.join("en/index.html")).unwrap(),
        "english"
    );
}

/// Every redirect the export does not write says where it went and why that
/// is not a page: none of them is called a session.
#[tokio::test]
async fn a_redirect_that_is_not_written_says_where_it_went() {
    let tree = Tree::new("redirect-reasons");
    let output = tree.0.join("dist");
    let router = Router::new()
        .route(
            "/away",
            get(|| async { Redirect::temporary("https://example.com/") }),
        )
        .route(
            "/slashes",
            get(|| async { Redirect::temporary("//example.com/") }),
        )
        .route(
            "/missing",
            get(|| async { Redirect::permanent("/nowhere") }),
        )
        .route("/loop", get(|| async { Redirect::temporary("/loop") }))
        .route(
            "/quoted",
            get(|| async { Redirect::temporary("/en?a=\"><b>&c") }),
        )
        .route("/en", get(|| async { AxumHtml("english") }))
        .route("/bare", get(|| async { StatusCode::MOVED_PERMANENTLY }));

    let report = export_static(
        router,
        [
            "/away", "/slashes", "/missing", "/loop", "/bare", "/quoted", "/en",
        ]
        .into_iter()
        .map(StaticRoute::fixed)
        .collect(),
        tree.0.join("public"),
        &output,
    )
    .await
    .unwrap();

    let reason = |path: &str| {
        report
            .skipped
            .iter()
            .find(|skip| skip.path == path)
            .map(|skip| skip.reason.as_str())
            .unwrap_or_else(|| panic!("{path} was not skipped: {report:?}"))
    };
    assert_eq!(
        reason("/away"),
        "redirects (HTTP 307) to https://example.com/, which is not a path on this site"
    );
    assert_eq!(
        reason("/slashes"),
        "redirects (HTTP 307) to //example.com/, which is not a path on this site"
    );
    assert_eq!(
        reason("/missing"),
        "redirects (HTTP 308) to /nowhere, a page this export does not write"
    );
    assert_eq!(
        reason("/loop"),
        "redirects (HTTP 307) to /loop, a page this export does not write"
    );
    assert_eq!(
        reason("/bare"),
        "returned HTTP 301 with no readable Location header"
    );
    assert!(
        report
            .skipped
            .iter()
            .all(|skip| !skip.reason.contains("session"))
    );
    for path in ["away", "slashes", "missing", "loop", "bare"] {
        assert!(!output.join(path).exists(), "{path}");
    }
    // What the application wrote in `Location` is data in the document.
    let quoted = fs::read_to_string(output.join("quoted/index.html")).unwrap();
    assert!(!quoted.contains("<b>"), "{quoted}");
    assert!(
        quoted.contains("url=/en?a=&quot;&gt;&lt;b&gt;&amp;c\""),
        "{quoted}"
    );
}

/// The session guard's redirect is a private page, whatever it redirects to:
/// the sign-in page being exported does not make the private page one.
#[tokio::test]
async fn a_private_route_says_it_is_private() {
    let tree = Tree::new("private");
    let output = tree.0.join("dist");
    let router = Router::new()
        .route(
            "/account",
            get(|| async { Redirect::to("/signin?next=/account") }),
        )
        .route("/signin", get(|| async { AxumHtml("sign in") }));
    let mut auth = (*crate::auth::settings()).clone();
    auth.private_routes = vec!["/account".to_string()];

    let report = export(
        router,
        vec![
            StaticRoute::fixed("/account"),
            StaticRoute::fixed("/signin"),
        ],
        &tree.0.join("public"),
        &output,
        &auth,
    )
    .await
    .unwrap();

    assert_eq!(report.exported, ["/signin"]);
    assert!(report.redirects.is_empty());
    assert_eq!(
        report.skipped,
        [StaticExportSkip {
            path: "/account".to_string(),
            reason: "is a private route: without a session it redirects (HTTP 303) to \
                     /signin?next=/account, and a static export has no session"
                .to_string(),
        }]
    );
    assert!(!output.join("account").exists());
}

#[tokio::test]
async fn a_non_rahti_directory_is_never_cleared() {
    let tree = Tree::new("ownership");
    let output = tree.0.join("dist");
    fs::create_dir_all(&output).unwrap();
    fs::write(output.join("mine.txt"), "keep").unwrap();

    let error = export_static(Router::new(), Vec::new(), tree.0.join("public"), &output)
        .await
        .unwrap_err();

    assert!(error.to_string().contains("refusing to clear"));
    assert_eq!(fs::read_to_string(output.join("mine.txt")).unwrap(), "keep");
}

#[test]
fn route_matching_understands_single_and_catch_all_segments() {
    assert!(matches_route("/posts/{id}", "/posts/42"));
    assert!(!matches_route("/posts/{id}", "/posts/42/edit"));
    assert!(matches_route("/docs/{*slug}", "/docs/one/two"));
    assert!(!matches_route("/docs/{*slug}", "/docs"));
}

/// A large site's summary counts its pages and lists the first of them; a
/// skipped route is always listed with its reason.
#[test]
fn the_summary_lists_the_first_pages_and_every_skip() {
    let report = StaticExportReport {
        output: "dist".into(),
        exported: (0..1601).map(|n| format!("/page/{n}")).collect(),
        runtime_dependencies: (0..30).map(|n| format!("/rpc/{n}")).collect(),
        skipped: (0..25)
            .map(|n| StaticExportSkip {
                path: format!("/private/{n}"),
                reason: "is a private route".to_string(),
            })
            .collect(),
        ..Default::default()
    };
    let said = report.describe();
    assert!(
        said.contains("  exported 1601 page(s)\n    /page/0\n"),
        "{said}"
    );
    assert!(
        said.contains("    /page/19\n    … and 1581 more\n"),
        "{said}"
    );
    assert!(!said.contains("/page/20\n"), "{said}");
    assert!(said.contains("    /rpc/19\n    … and 10 more\n"), "{said}");
    assert!(
        said.contains("    /private/24 — is a private route\n"),
        "{said}"
    );
    assert!(said.lines().count() < 80, "{}", said.lines().count());
}

/// A description holds each template as a JSON string, so a script's key
/// is between escaped quotes there, and between plain ones in markup.
#[test]
fn a_script_key_is_read_from_a_description_and_from_markup() {
    let description = r#"<script type="application/json" pp-app>{"components":{"src/app/page.rs":{"template":"<div><script pp-script=\"s1a\"></script></div>"}}}</script>"#;
    assert_eq!(script_keys(description).collect::<Vec<_>>(), ["s1a"]);
    assert_eq!(
        script_keys(r#"<script pp-script="s2b"></script>"#).collect::<Vec<_>>(),
        ["s2b"]
    );
    assert!(uses_runtime_backend(
        r#"{"template":"<button pp-onclick=\"{pp.rpc(\"save\")}\"></button>"}"#
    ));
    assert!(!uses_runtime_backend(description));
}
