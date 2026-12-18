//! Wrapping a page in its layouts, and writing the document.

use super::*;
use axum::body::to_bytes;
use axum::http::header;

/// A root layout, in the shape `layout.rs` exports.
fn shell(children: Html) -> Html {
    Html::from_raw(format!(
        "<!DOCTYPE html><html lang=\"en\"><head><title>t</title></head><body class=\"app\"><header>top</header>{}</body></html>",
        children.as_str()
    ))
    .__route("src/app/layout.rs")
}

/// A nested layout.
fn inner(children: Html) -> Html {
    Html::from_raw(format!("<main>{}</main>", children.as_str()))
        .__route("src/app/(shop)/layout.rs")
}

fn page(markup: &str) -> Response {
    Html::from_raw(markup.to_string())
        .__route("src/app/page.rs")
        .into_response()
}

async fn body_of(res: Response) -> String {
    let bytes = to_bytes(res.into_body(), 16 << 20).await.expect("a body");
    String::from_utf8(bytes.into()).expect("utf-8")
}

/// The description a document carries, parsed.
fn description(document: &str) -> serde_json::Value {
    let open = r#"<script type="application/json" pp-app>"#;
    let start = document.find(open).expect("a description") + open.len();
    let end = start + document[start..].find("</script>").unwrap();
    serde_json::from_str(&document[start..end]).expect("JSON")
}

/// The document without its SSR block, its description and the dev client:
/// the shell the root layout's head and body tags are.
fn shell_of(document: &str) -> String {
    let mut out = document.to_string();
    if let Some(start) = out.find(crate::ssr::SSR_START) {
        let end =
            start + out[start..].find(crate::ssr::SSR_END).unwrap() + crate::ssr::SSR_END.len();
        out.replace_range(start..end, "");
    }
    for open in [
        r#"<script type="application/json" pp-app>"#,
        "<script id=\"rahti-dev\"",
    ] {
        if let Some(start) = out.find(open) {
            let end = start + out[start..].find("</script>").unwrap() + "</script>".len();
            out.replace_range(start..end, "");
        }
    }
    out
}

/// The server-rendered HTML range inside the document, if present.
fn ssr_of(document: &str) -> Option<&str> {
    let start = document.find(crate::ssr::SSR_START)? + crate::ssr::SSR_START.len();
    let end = start + document[start..].find(crate::ssr::SSR_END)?;
    Some(&document[start..end])
}

/// A nested layout is not given its page: it renders with `<slot />`, and
/// the page goes on beside it as an entry of the route.
#[tokio::test]
async fn a_nested_layout_renders_with_a_slot_and_stacks_its_page() {
    let once = apply_layout(inner, page("<p>hello</p>")).await;
    assert!(
        once.extensions().get::<PageBody>().is_some(),
        "still a page"
    );
    let route = once.extensions().get::<Route>().expect("the route so far");
    assert_eq!(route.0.len(), 1);
    assert_eq!(route.0[0].key, "src/app/page.rs");
    assert_eq!(route.0[0].html.as_str(), "<p>hello</p>");
    assert_eq!(body_of(once).await, "<main><slot /></main>");
}

/// The root layout writes the document: its head and the open and close of
/// its body served as written, and the body's content the first entry of
/// the route the description lists.
#[tokio::test]
async fn the_root_layout_writes_the_document_and_the_route() {
    let once = apply_layout(inner, page("<p>hello</p>")).await;
    let document = body_of(apply_root_layout(shell, once).await).await;

    assert_eq!(
        shell_of(&document),
        "<!DOCTYPE html><html lang=\"en\"><head><title>t</title></head><body class=\"app\"></body></html>",
    );
    let app = description(&document);
    assert_eq!(
        app["route"],
        serde_json::json!([
            { "component": "src/app/layout.rs" },
            { "component": "src/app/(shop)/layout.rs" },
            { "component": "src/app/page.rs" },
        ])
    );
    let components = &app["components"];
    assert_eq!(
        components["src/app/layout.rs"]["template"],
        "<header>top</header><slot />"
    );
    assert_eq!(
        components["src/app/(shop)/layout.rs"]["template"],
        "<main><slot /></main>"
    );
    assert_eq!(components["src/app/page.rs"]["template"], "<p>hello</p>");
    // Initial document loads also carry sanitized server-rendered HTML beside the description.
    assert_eq!(
        ssr_of(&document),
        Some("<header>top</header><main><p>hello</p></main>"),
    );
}

/// SPA navigation requests skip the SSR HTML layer and send only the description.
#[tokio::test]
async fn spa_navigation_omits_the_ssr_layer() {
    let once = apply_layout(inner, page("<p>hello</p>")).await;
    let document = crate::ssr::scope_navigation(None, async {
        body_of(apply_root_layout(shell, once).await).await
    })
    .await;

    assert!(ssr_of(&document).is_none(), "{document}");
    let app = description(&document);
    assert_eq!(
        app["components"]["src/app/page.rs"]["template"],
        "<p>hello</p>"
    );
}

/// The page's tags name client components, and the description lists them.
#[tokio::test]
async fn the_components_a_page_uses_are_described_with_it() {
    fn card() -> &'static crate::client::Definition {
        static CARD: crate::client::Definition = crate::client::Definition {
            key: "src/components/card.rs#Card",
            template: "<article>{pp.props.label}</article>",
            compose: None,
            imports: &[],
        };
        &CARD
    }
    let page = crate::client::render_tag(
        "x-card",
        card,
        &[("label", Some(crate::client::prop("Ada")))],
        Html::empty(),
    )
    .__route("src/app/page.rs");
    let document = body_of(apply_root_layout(shell, page.into_response()).await).await;
    let app = description(&document);
    assert_eq!(
        app["components"]["src/app/page.rs"]["imports"],
        serde_json::json!({ "x-card": "src/components/card.rs#Card" })
    );
    assert_eq!(
        app["components"]["src/components/card.rs#Card"]["template"],
        "<article>{pp.props.label}</article>"
    );
}

/// A root layout that renders no `<body>` is all template.
#[tokio::test]
async fn a_root_layout_without_a_body_is_its_template() {
    fn bare(_: Html) -> Html {
        Html::from_raw("<div><slot /></div>".to_string())
    }
    let document = body_of(apply_root_layout(bare, page("<p>x</p>")).await).await;
    assert_eq!(shell_of(&document), "");
    assert_eq!(
        description(&document)["components"]["route#0"]["template"],
        "<div><slot /></div>"
    );
}

/// The dev client goes in once, last before `</body>`.
#[tokio::test]
async fn the_document_carries_the_dev_client_in_development() {
    let document = body_of(apply_root_layout(shell, page("<p>x</p>")).await).await;
    if crate::dev::enabled() {
        assert_eq!(
            document.matches("<script id=\"rahti-dev\"").count(),
            1,
            "{document}"
        );
        assert!(
            document.contains("<script id=\"rahti-dev\" src=\"/__rahti/dev.js\"></script></body>"),
            "last, before </body>: {document}"
        );
    } else {
        assert!(!document.contains("rahti-dev"), "{document}");
    }
    let nested_only = body_of(apply_layout(inner, page("<p>x</p>")).await).await;
    assert!(!nested_only.contains("rahti-dev"), "{nested_only}");
}

/// The metadata a page and its layouts resolve to is written into the
/// head as plain tags, which the runtime syncs on a navigation.
#[tokio::test]
async fn the_resolved_metadata_is_written_into_the_head() {
    let res =
        crate::metadata::apply_metadata(Metadata::new().description("A page"), page("<p>x</p>"))
            .await;
    let document = body_of(apply_root_layout(shell, res).await).await;
    assert!(
        document
            .contains("<title>t</title><meta name=\"description\" content=\"A page\" /></head>"),
        "{document}"
    );
}

/// The generated 404 has no layers: it names its route files itself.
#[tokio::test]
async fn the_fallback_document_is_its_route() {
    let res = root_document(vec![
        shell(slot()),
        inner(slot()),
        Html::from_raw("<p>missing</p>".into()).__route("src/app/not-found.rs"),
    ]);
    // A page response: HTML, and marked as a page for the layers that act on
    // one, such as the one that hands out the CSRF token.
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/html; charset=utf-8"
    );
    assert!(res.extensions().get::<PageBody>().is_some());
    let document = body_of(res).await;
    assert_eq!(
        description(&document)["route"],
        serde_json::json!([
            { "component": "src/app/layout.rs" },
            { "component": "src/app/(shop)/layout.rs" },
            { "component": "src/app/not-found.rs" },
        ])
    );
    assert_eq!(
        document.contains("<script id=\"rahti-dev\""),
        crate::dev::enabled(),
        "{document}"
    );
}

/// Layout layers sit above every route in their subtree, including API
/// handlers and static files. Without the marker, `route.rs` returning JSON
/// would come back inside a document.
#[tokio::test]
async fn a_response_that_is_not_a_page_is_left_alone() {
    let json = (
        [(header::CONTENT_TYPE, "application/json")],
        "{\"ok\":true}",
    )
        .into_response();
    let out = apply_root_layout(shell, json).await;

    assert_eq!(body_of(out).await, "{\"ok\":true}");
}

/// The body changed, so a length measured before wrapping would be wrong.
#[tokio::test]
async fn the_stale_content_length_is_dropped() {
    let mut res = page("<p>hello</p>");
    res.headers_mut()
        .insert(header::CONTENT_LENGTH, "13".parse().unwrap());

    let out = apply_layout(inner, res).await;
    assert!(out.headers().get(header::CONTENT_LENGTH).is_none());
}

/// Everything else about the response is the page's: its status, and any
/// header it set.
#[tokio::test]
async fn the_pages_own_response_survives() {
    let mut res = page("<p>gone</p>");
    *res.status_mut() = StatusCode::NOT_FOUND;
    res.headers_mut()
        .insert("x-page", "customers".parse().unwrap());

    let out = apply_root_layout(shell, res).await;
    assert_eq!(out.status(), StatusCode::NOT_FOUND);
    assert_eq!(out.headers().get("x-page").unwrap(), "customers");
}

/// The cap guards against a handler streaming something huge into a route a
/// layout covers — the wrap has to read the whole body to do its job.
#[tokio::test]
async fn a_body_too_large_to_wrap_is_reported() {
    let huge = "x".repeat(9 * 1024 * 1024);
    let res = Html::from_raw(huge).into_response();

    let out = apply_layout(inner, res).await;
    assert_eq!(out.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body_of(out).await.contains("too large"));
}

/// Markup is text; a page body that is not UTF-8 cannot be a page.
#[tokio::test]
async fn a_body_that_is_not_text_is_reported() {
    let mut res = axum::body::Body::from(vec![0xff, 0xfe, 0xfd]).into_response();
    res.extensions_mut().insert(PageBody);

    let out = apply_layout(inner, res).await;
    assert_eq!(out.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body_of(out).await.contains("not valid UTF-8"));
}

/// An error page takes the place of the route files below its boundary.
#[tokio::test]
async fn an_error_page_replaces_the_route_below_its_boundary() {
    fn boundary(info: crate::ErrorInfo) -> Html {
        Html::from_raw(format!("<p>{}</p>", info.status().as_u16())).__route("src/app/error.rs")
    }
    let failed = crate::Error::new(StatusCode::NOT_FOUND, "gone").into_response();
    // A layout below the boundary rendered nothing: the handler failed
    // first. One that wrapped a page below it is dropped.
    let below = apply_layout(inner, page("<p>x</p>")).await;
    let mut failed = failed;
    failed
        .extensions_mut()
        .insert(below.extensions().get::<Route>().cloned().unwrap());
    let error = crate::apply_error(boundary, failed).await;
    let document = body_of(apply_root_layout(shell, error).await).await;
    assert_eq!(
        description(&document)["route"],
        serde_json::json!([
            { "component": "src/app/layout.rs" },
            { "component": "src/app/error.rs" },
        ])
    );
}

/// In development a server error's page is served plain: each route file's
/// template in the one above it, and no description, so it shows whether or
/// not the runtime mounts. Any other error page is described as usual.
#[tokio::test]
async fn a_development_server_error_is_served_as_a_plain_body() {
    fn boundary(info: crate::ErrorInfo) -> Html {
        Html::from_raw(format!("<p>{}</p>", info.status().as_u16())).__route("src/app/error.rs")
    }
    let error = crate::apply_error(boundary, crate::Error::internal("down").into_response()).await;
    let document = body_of(apply_root_layout(shell, error).await).await;
    if crate::dev::enabled() {
        assert!(!document.contains("pp-app"), "{document}");
        assert!(
            document.contains("<body class=\"app\"><header>top</header><p>500</p>"),
            "{document}"
        );
    } else {
        assert_eq!(
            description(&document)["route"][1]["component"],
            "src/app/error.rs"
        );
    }

    let missing = crate::Error::new(StatusCode::NOT_FOUND, "gone").into_response();
    let missing = crate::apply_error(boundary, missing).await;
    let document = body_of(apply_root_layout(shell, missing).await).await;
    assert_eq!(
        description(&document)["route"][1]["component"],
        "src/app/error.rs"
    );
}

#[test]
fn a_plain_body_places_each_template_in_the_slot_above_it() {
    let entry = |key, html: &str| Entry {
        key,
        html: Html::from_raw(html.to_string()),
    };
    assert_eq!(
        placed(&[
            entry("a", "<main><slot /></main>"),
            entry("b", "<section><slot /><slot /></section>"),
            entry("c", "<p>x</p>"),
        ]),
        "<main><section><p>x</p><slot /></section></main>"
    );
}

#[tokio::test]
async fn dynamic_page_params_are_decoded_once_and_safe_inside_the_description() {
    use axum::http::Request;
    use tower::ServiceExt;
    async fn show() -> Html {
        Html::from_raw("<p>ok</p>".to_owned())
    }
    let router = axum::Router::new()
        .route(
            "/files/{id}/{*parts}",
            crate::convention::page("src/app/files/[id]/[...parts]/page.rs", show),
        )
        .route(
            "/files",
            crate::convention::page("src/app/files/[[...parts]]/page.rs", show),
        )
        .layer(axum::middleware::map_response(|response| {
            apply_root_layout(shell, response)
        }));
    for (url, expected) in [
        (
            "/files/a%2Fb/%3C%2Fscript%3E/%252F/%C3%A9?q=ignored",
            serde_json::json!({"id":"a/b","parts":["</script>","%2F","é"]}),
        ),
        ("/files", serde_json::Value::Null),
    ] {
        let res = router
            .clone()
            .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(description(&body_of(res).await)["params"], expected);
    }
    let invalid = router
        .oneshot(
            Request::builder()
                .uri("/files/%ff/a")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn prepared_page_reuses_safe_projection_and_respects_body_replacement() {
    use crate::html::PreparedMarkup;
    use std::sync::OnceLock;
    static STORAGE: OnceLock<PreparedMarkup> = OnceLock::new();
    let markup = r#"<p pp-onclick="{go()}">Hello {name}</p>"#;
    let page = Html::__prepare(&STORAGE, || {
        Html::from_raw(markup.into()).__route("test/page.rs")
    });
    let repeated = Html::__prepare(&STORAGE, || panic!("rendered twice"));
    let value = page.prepared().unwrap();
    let doc = body_of(apply_root_layout(shell, page.into_response()).await).await;
    assert_eq!(
        description(&doc)["components"]["test/page.rs"]["template"],
        markup
    );
    assert!(ssr_of(&doc).unwrap().contains("<p>Hello </p>"));
    assert!(!ssr_of(&doc).unwrap().contains("onclick"));
    let nav = crate::ssr::scope_navigation(
        None,
        apply_root_layout(shell, repeated.clone().into_response()),
    )
    .await;
    let nav = body_of(nav).await;
    assert_eq!(description(&nav), description(&doc));
    assert!(ssr_of(&nav).is_none());
    assert!(std::ptr::eq(
        value.json(),
        repeated.prepared().unwrap().json()
    ));
    let changed = repeated
        .into_response()
        .map(|_| Body::from("<p>changed</p>"));
    let changed = body_of(apply_root_layout(shell, changed).await).await;
    assert!(ssr_of(&changed).unwrap().contains("<p>changed</p>"));
    assert_eq!(
        description(&changed)["components"]["test/page.rs"]["template"],
        "<p>changed</p>"
    );
}
