//! Wrapping a page in its layouts.

use super::*;
use axum::body::to_bytes;
use axum::http::header;

/// A layout, in the shape `layout.rs` exports.
fn shell(children: Html) -> Html {
    Html::from_raw(format!("<html><body>{}</body></html>", children.as_str()))
}

fn page(markup: &str) -> Response {
    Html::from_raw(markup.to_string()).into_response()
}

async fn body_of(res: Response) -> String {
    let bytes = to_bytes(res.into_body(), 16 << 20).await.expect("a body");
    String::from_utf8(bytes.into()).expect("utf-8")
}

/// The body, with the dev client taken back out.
///
/// Every page passes through injection on its way out of a layout — that is
/// the one place it can be added without an app opting in — so what a layout
/// produced is what is left once the tag is removed. In a release build there
/// is nothing to remove.
async fn wrapped(res: Response) -> String {
    let body = body_of(res).await;
    match (
        body.find("<script id=\"rahti-dev\""),
        body.find("</script>"),
    ) {
        (Some(start), Some(end)) => {
            format!("{}{}", &body[..start], &body[end + "</script>".len()..])
        }
        _ => body,
    }
}

#[tokio::test]
async fn a_page_is_wrapped() {
    let out = apply_layout(shell, page("<p>hello</p>")).await;
    assert_eq!(wrapped(out).await, "<html><body><p>hello</p></body></html>");
}

/// The marker stays, so the next layout in the chain still recognises this as
/// a page — that is what makes `app/layout.rs` wrap `(marketing)/layout.rs`.
#[tokio::test]
async fn layouts_nest() {
    fn inner(children: Html) -> Html {
        Html::from_raw(format!("<main>{}</main>", children.as_str()))
    }

    let once = apply_layout(inner, page("<p>hello</p>")).await;
    assert!(
        once.extensions().get::<PageBody>().is_some(),
        "still a page"
    );

    let twice = apply_layout(shell, once).await;
    assert_eq!(
        wrapped(twice).await,
        "<html><body><main><p>hello</p></main></body></html>"
    );
}

/// The dev client goes in once, where the root layout closes `</body>`: a
/// nested layout's output is the root's deferred children, where a script
/// would never run and would make a static page look reactive.
#[tokio::test]
async fn only_the_root_layout_carries_the_dev_client() {
    fn inner(children: Html) -> Html {
        Html::from_raw(format!("<main>{}</main>", children.as_str()))
    }

    let once = apply_layout(inner, page("<p>hello</p>")).await;
    let twice = apply_root_layout(shell, "layout_root", once).await;
    let body = body_of(twice).await;
    if crate::dev::enabled() {
        assert_eq!(
            body.matches("<script id=\"rahti-dev\"").count(),
            1,
            "{body}"
        );
        assert!(
            body.contains("<script id=\"rahti-dev\" src=\"/__rahti/dev.js\"></script></body>"),
            "last, before </body>: {body}"
        );
    } else {
        assert!(!body.contains("rahti-dev"), "{body}");
    }

    let nested_only = body_of(apply_layout(inner, page("<p>x</p>")).await).await;
    assert!(!nested_only.contains("rahti-dev"), "{nested_only}");
}

/// The generated 404 is a document too: its browser errors reach the dev log.
#[tokio::test]
async fn the_fallback_document_carries_the_dev_client() {
    let res = root_document(
        "layout_root",
        shell(Html::from_raw("<p>missing</p>".into())),
    );
    let body = body_of(res).await;
    assert_eq!(
        body.contains("<script id=\"rahti-dev\""),
        crate::dev::enabled(),
        "{body}"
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
    let out = apply_layout(shell, json).await;

    assert_eq!(body_of(out).await, "{\"ok\":true}");
}

/// The body grew, so a length measured before wrapping would be wrong.
#[tokio::test]
async fn the_stale_content_length_is_dropped() {
    let mut res = page("<p>hello</p>");
    res.headers_mut()
        .insert(header::CONTENT_LENGTH, "13".parse().unwrap());

    let out = apply_layout(shell, res).await;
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

    let out = apply_layout(shell, res).await;
    assert_eq!(out.status(), StatusCode::NOT_FOUND);
    assert_eq!(out.headers().get("x-page").unwrap(), "customers");
}

#[tokio::test]
async fn an_empty_page_is_still_wrapped() {
    let out = apply_layout(shell, page("")).await;
    assert_eq!(wrapped(out).await, "<html><body></body></html>");
}

/// The cap guards against a handler streaming something huge into a route a
/// layout covers — the wrap has to read the whole body to do its job.
#[tokio::test]
async fn a_body_too_large_to_wrap_is_reported() {
    let huge = "x".repeat(9 * 1024 * 1024);
    let mut res = Html::from_raw(huge).into_response();
    res.extensions_mut().insert(PageBody);

    let out = apply_layout(shell, res).await;
    assert_eq!(out.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body_of(out).await.contains("too large"));
}

/// Markup is text; a page body that is not UTF-8 cannot be a page.
#[tokio::test]
async fn a_body_that_is_not_text_is_reported() {
    let mut res = axum::body::Body::from(vec![0xff, 0xfe, 0xfd]).into_response();
    res.extensions_mut().insert(PageBody);

    let out = apply_layout(shell, res).await;
    assert_eq!(out.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body_of(out).await.contains("not valid UTF-8"));
}

// ------------------------------------------------------ multiple root layouts

/// A document with a head, in the shape a root layout renders one.
fn document(children: Html) -> Html {
    Html::from_raw(format!(
        "<!DOCTYPE html><html><head><title>x</title></head><body>{}</body></html>",
        children.as_str()
    ))
}

/// The pair the client compares: the header off the navigation `fetch`, and
/// the meta of the document already on screen.
#[tokio::test]
async fn a_root_layout_names_the_document_it_rendered() {
    let out = apply_root_layout(document, "layout_portal", page("<p>hello</p>")).await;

    assert_eq!(
        out.headers().get(ROOT_LAYOUT_HEADER).unwrap(),
        "layout_portal"
    );
    assert!(
        wrapped(out)
            .await
            .contains("<meta name=\"pp-root-layout\" content=\"layout_portal\" />"),
        "the document names its root layout"
    );
}

/// Ahead of the stylesheet and the runtime entry, which is where a document
/// reads best — and inside the head, where a `<meta>` belongs.
#[tokio::test]
async fn the_marker_goes_at_the_top_of_the_head() {
    let out = apply_root_layout(document, "layout_portal", page("")).await;
    let body = wrapped(out).await;

    let head = body.find("<head>").expect("a head");
    let meta = body.find("pp-root-layout").expect("the marker");
    let title = body.find("<title>").expect("a title");
    assert!(head < meta && meta < title, "{body}");
}

/// A root layout cloaks its body until the runtime mounts it; a browser that
/// runs no script is given a style that lifts the cloak, so a page served
/// live is readable there.
#[tokio::test]
async fn the_hydration_cloak_lifts_without_script() {
    let body = wrapped(apply_root_layout(document, "layout_portal", page("")).await).await;
    let head_end = body.find("</head>").expect("a head");
    let reveal = body
        .find("<noscript><style>body{opacity:1!important;")
        .expect("the reveal style");
    assert!(reveal < head_end, "{body}");
    assert_eq!(body.matches("<noscript>").count(), 1, "{body}");
}

/// `<header>` starts with `<head`. Skipping that check would put the marker
/// inside an element the layout wrote.
#[tokio::test]
async fn a_document_without_a_head_is_marked_in_its_body() {
    fn headless(children: Html) -> Html {
        Html::from_raw(format!(
            "<html><body><header>{}</header></body></html>",
            children.as_str()
        ))
    }

    let body = wrapped(apply_root_layout(headless, "layout_bare", page("x")).await).await;
    assert!(
        body.starts_with("<html><body><meta name=\"pp-root-layout\" content=\"layout_bare\" />"),
        "{body}"
    );
}

/// An author who writes the marker by hand keeps it: two would leave the
/// client to pick, and the one in the source is the deliberate one.
#[tokio::test]
async fn a_hand_written_marker_is_left_alone() {
    fn pinned(children: Html) -> Html {
        Html::from_raw(format!(
            "<html><head><meta name=\"pp-root-layout\" content=\"mine\" /></head><body>{}</body></html>",
            children.as_str()
        ))
    }

    let out = apply_root_layout(pinned, "layout_generated", page("")).await;
    // The header still reports what the build derived. An author who pins the
    // markup is taking on keeping the two the same.
    assert_eq!(
        out.headers().get(ROOT_LAYOUT_HEADER).unwrap(),
        "layout_generated"
    );

    let body = wrapped(out).await;
    assert_eq!(body.matches("pp-root-layout").count(), 1, "{body}");
    assert!(body.contains("content=\"mine\""), "{body}");
}

/// The layout layer sits above every route in its subtree. A `route.rs`
/// answering JSON is not a document, and naming one would be a lie.
#[tokio::test]
async fn a_response_that_is_not_a_page_is_never_marked() {
    let json = (
        [(header::CONTENT_TYPE, "application/json")],
        "{\"ok\":true}",
    )
        .into_response();
    let out = apply_root_layout(document, "layout_portal", json).await;

    assert!(out.headers().get(ROOT_LAYOUT_HEADER).is_none());
    assert_eq!(body_of(out).await, "{\"ok\":true}");
}

/// The 404 has no layer to be marked by: it is rendered below the static-file
/// fallback, with its layouts called directly.
#[tokio::test]
async fn a_document_assembled_by_hand_can_be_marked() {
    let out = root_document(
        "layout_root",
        document(Html::from_raw("<p>gone</p>".into())),
    );

    assert_eq!(
        out.headers().get(ROOT_LAYOUT_HEADER).unwrap(),
        "layout_root"
    );
    assert!(body_of(out).await.contains("content=\"layout_root\""));
}

// ------------------------------------------------- one pass, same document
//
// The pieces are decided against the layout's own output and written in one
// pass. This is the plain procedure that pass must agree with: each piece
// written after the last, into a fresh copy of the document, each searching
// the copy the one before left. It exists only as this test's reference.

fn sequential_insert(html: String, at: usize, text: &str) -> String {
    let mut out = String::with_capacity(html.len() + text.len());
    out.push_str(&html[..at]);
    out.push_str(text);
    out.push_str(&html[at..]);
    out
}

fn sequential(
    html: &str,
    client: Option<&str>,
    head: &str,
    tags: &str,
    regions: &'static str,
) -> String {
    use crate::document::open_tag_end;
    let mut html = html.to_string();

    if let Some(client) = client {
        html = match html.rfind("</body>").or_else(|| html.rfind("</html>")) {
            Some(at) => sequential_insert(html, at, client),
            None => html + client,
        };
    }

    if !head.is_empty() {
        html = if let Some(at) = open_tag_end(&html, "<head") {
            sequential_insert(html, at, head)
        } else if let Some(at) = open_tag_end(&html, "<body") {
            sequential_insert(html, at, head)
        } else {
            format!("{head}{html}")
        };
    }

    if !tags.is_empty() {
        html = if let Some(at) = html.find("</head>") {
            sequential_insert(html, at, tags)
        } else if let Some(at) = open_tag_end(&html, "<html") {
            sequential_insert(html, at, &format!("<head>{tags}</head>"))
        } else {
            format!("<head>{tags}</head>{html}")
        };
    }
    let template = format!("<template id=\"rahti-metadata\">{tags}</template>");
    html = match html.find("</body>") {
        Some(at) => sequential_insert(html, at, &template),
        None => format!("{html}{template}"),
    };

    match html.rfind("</body>") {
        Some(at) => sequential_insert(html, at, regions),
        None => format!("{html}{regions}"),
    }
}

fn one_pass(
    html: &str,
    client: Option<&str>,
    head: &str,
    tags: &str,
    regions: &'static str,
) -> String {
    let mut plan = Vec::new();
    if let Some(client) = client {
        let at = html
            .rfind("</body>")
            .or_else(|| html.rfind("</html>"))
            .unwrap_or(html.len());
        plan.push(Insertion::before(at, client.to_string()));
    }
    if !head.is_empty() {
        plan.push(head_placement(html, head.to_string()));
    }
    crate::metadata::plan(html, tags.to_string(), &mut plan);
    plan.push(crate::loading::placement(html, regions));
    assemble(html.to_string(), plan)
}

#[test]
fn one_pass_writes_the_document_the_separate_passes_wrote() {
    let documents = [
        "<!DOCTYPE html><html lang=\"en\"><head><title>t</title></head><body><p>x</p></body></html>",
        "<html><head></head><body></body></html>",
        "<html><head></head><body><pre>&lt;/body&gt;</pre><script>const s = \"</body>\";</script></body></html>",
        "<html><body><header>h</header><p>x</p></body></html>",
        "<html><p>no body tags</p></html>",
        "<body><p>no html tag</p></body>",
        "<p>a fragment</p>",
        "",
        "<html><head><meta charset=\"UTF-8\" /></head></html>",
        "<html lang=\"en\"><header></header><body class=\"app\">x</body></html>",
        "<html><head></head><body>one</body><body>two</body></html>",
        "<html><head></head><head></head><body>x</body></html>",
    ];
    let client = "<script data-client src=\"/c.js\"></script>";
    let head = "<meta name=\"id\" content=\"x\" /><link rel=\"modulepreload\" href=\"/a.js\" />";
    let tags = "<title data-rahti-metadata=\"\">T</title>";
    let regions = "<div id=\"regions\" hidden></div>";

    for document in documents {
        for client in [None, Some(client)] {
            for head in ["", head] {
                for tags in ["", tags] {
                    assert_eq!(
                        one_pass(document, client, head, tags, regions),
                        sequential(document, client, head, tags, regions),
                        "document {document:?}, client {client:?}, head {head:?}, tags {tags:?}"
                    );
                }
            }
        }
    }
}
