//! A request in, a page out.
//!
//! The unit tests either side of this one cover the pieces; this covers them
//! wired together the way `src/routes.rs` wires them. The handlers below are
//! written the way a `page.rs` is written, the layers are the ones codegen
//! emits, and the markup goes through the real `html!` macro — so a change
//! that breaks the contract between the macro, the runtime and the generated
//! router fails here.
//!
//! `html!` names a route file's template by its file. These templates are
//! written in a test file, so each names the route file it stands for with
//! `__route`, as `html!` does in `src/app/`.

// `html!` expands to `crate::rahti::` paths, so an app has to make the
// runtime reachable there. `src/main.rs` says exactly this line, and a test
// crate is an app like any other.
pub use rahti;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use http_body_util::BodyExt;
use rahti::{Error, ErrorInfo, Html, component, html};
use serde_json::{Value, json};
use tower::ServiceExt;

// ------------------------------------------------------------ the app

/// The document shell, as `app/layout.rs` writes it.
fn layout(children: Html) -> Html {
    html! {
        <html lang="en">
            <body class="app">
                <header>"Top"</header>
                @{children}
            </body>
        </html>
    }
    .__route("src/app/layout.rs")
}

/// A section wrapper, as a nested `layout.rs` writes it.
fn section_layout(children: Html) -> Html {
    html! {
        <main class="section">
            @{children}
        </main>
    }
    .__route("src/app/(shop)/layout.rs")
}

/// The nearest boundary, as `error.rs` writes it.
fn boundary(error: ErrorInfo) -> Html {
    html! {
        <section class="error">
            <h1>@{error.reason()}</h1>
            <p>@{error.message()}</p>
        </section>
    }
    .__route("src/app/error.rs")
}

/// A client component: sent to the browser once, as written, and placed by
/// its tag with the props it is given.
#[component]
fn Counter(label: &str, start: i32) -> Html {
    html! {
        <div class="counter">
            <b>{pp.props.label}</b>
            <button onclick={setCount(count + 1)}>{count}</button>
            <script>r##"
                const [count, setCount] = pp.state(pp.props.start);
            "##</script>
        </div>
    }
}

/// A client component placing what its tag holds, and telling its writer
/// through the callback prop its tag is given.
#[component]
fn Button(on_click: rahti::client::Callback, children: Html) -> Html {
    html! {
        <button class="btn" onclick={pp.props.onClick?.(event)}>
            @{children}
        </button>
    }
}

/// A server component: it renders where it is written, as markup of the
/// file that writes it.
#[component]
fn Sizes() -> Html {
    html! {
        <>
            <option value="s">"Small"</option>
            <option value="l">"Large"</option>
        </>
    }
}

async fn users() -> Html {
    let name = "Ada & <Lovelace>";
    let note = "{steal()}";
    html! {
        <section class="users">
            <h1>"Users"</h1>
            <p title=@{name}>@{name}</p>
            <p>"Seen "{count}" times"</p>
            <p class="note" data-note=@{note}>@{note}</p>
            <select><Sizes /></select>
            <Counter label=@{name} start={3} />
            <Counter label="Second" start={7} />
            <Button on_click={() => save()}>"Save"</Button>
        </section>
    }
    .__route("src/app/users/page.rs")
}

/// A page that adds a header of its own to what it renders.
async fn article() -> rahti::Result<Response> {
    let mut response = users().await.into_response();
    response.headers_mut().insert(
        header::LINK,
        "</es/users>; rel=\"alternate\"".parse().unwrap(),
    );
    Ok(response)
}

async fn missing() -> rahti::Result {
    Err(Error::new(StatusCode::NOT_FOUND, "no such customer"))
}

async fn boom() -> Html {
    panic!("the database went away")
}

/// A `route.rs` handler: JSON, and no page shell around it.
async fn health() -> impl axum::response::IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/json")],
        "{\"ok\":true}",
    )
}

/// The router codegen would write for the app above.
fn app() -> Router {
    // Pages under the root layout.
    let pages = Router::new()
        .route("/users", get(users))
        .route("/article", get(article))
        .layer(map_response(|res| rahti::apply_root_layout(layout, res)));

    // Pages under a nested layout and an error boundary at the root. The
    // panic layer sits closest to the handler; the nested layout belongs to
    // the subtree that failed, so it goes below the boundary.
    let guarded = Router::new()
        .route("/customers", get(missing))
        .route("/boom", get(boom))
        .layer(tower_http::catch_panic::CatchPanicLayer::custom(
            rahti::panic_response,
        ))
        .layer(map_response(|res| rahti::apply_layout(section_layout, res)))
        .layer(map_response(|res| rahti::apply_error(boundary, res)))
        .layer(map_response(|res| rahti::apply_root_layout(layout, res)));

    // A route handler inherits neither.
    let api = Router::new().route("/api/health", get(health));

    Router::new()
        .merge(pages)
        .merge(guarded)
        .merge(api)
        .layer(rahti::compression())
}

// ------------------------------------------------------------ driving it

async fn get_url(url: &str) -> (StatusCode, String, Response<Body>) {
    let res = app()
        .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
        .await
        .expect("the router answered");

    let status = res.status();
    let (parts, body) = res.into_parts();
    let bytes = body.collect().await.expect("a body").to_bytes();
    let text = String::from_utf8(bytes.to_vec()).expect("utf-8");

    (status, text, Response::from_parts(parts, Body::empty()))
}

/// The description a document carries, parsed.
fn description(document: &str) -> Value {
    let open = r#"<script type="application/json" pp-app>"#;
    let start = document.find(open).expect("a description") + open.len();
    let end = start + document[start..].find("</script>").unwrap();
    let json = &document[start..end];
    let lower = json.to_ascii_lowercase();
    assert!(
        !lower.contains("</script") && !lower.contains("<!"),
        "nothing in it can end its script: {json}"
    );
    serde_json::from_str(json).expect("JSON")
}

/// The template the description gives the component `key`.
fn template<'a>(app: &'a Value, key: &str) -> &'a str {
    app["components"][key]["template"]
        .as_str()
        .unwrap_or_else(|| panic!("no component {key}: {app}"))
}

// ---------------------------------------------------------------- pages

#[tokio::test]
async fn a_page_travels_compressed_when_the_browser_accepts_it() {
    let res = app()
        .oneshot(
            Request::builder()
                .uri("/users")
                .header(header::ACCEPT_ENCODING, "gzip, br")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("the router answered");

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CONTENT_ENCODING], "br");
    assert_eq!(res.headers()[header::VARY], "accept-encoding");
}

/// A page returned as a response is a page all the same: it gets its layout,
/// and keeps the headers it set.
#[tokio::test]
async fn a_page_returned_as_a_response_gets_its_layout_and_keeps_its_headers() {
    let (status, body, res) = get_url("/article").await;

    assert_eq!(status, StatusCode::OK);
    assert!(body.starts_with("<html lang=\"en\">"), "{body}");
    assert!(body.contains("<h1>Users</h1>"), "{body}");
    assert_eq!(
        res.headers()[header::LINK],
        "</es/users>; rel=\"alternate\""
    );
}

/// The document is the root layout's `<html>` and `<body>`, and inside the
/// body the route's description: the root layout's body, the page, and
/// every client component the page's tags name.
#[tokio::test]
async fn a_page_is_served_as_the_description_of_its_route() {
    let (status, body, res) = get_url("/users").await;

    assert_eq!(status, StatusCode::OK);
    assert!(body.starts_with("<html lang=\"en\">"), "{body}");
    assert!(
        body.contains("<body class=\"app\"><!--pp-ssr-->")
            && body.contains("<!--/pp-ssr--><script type=\"application/json\" pp-app>"),
        "{body}"
    );
    assert!(body.contains("<h1>Users</h1>"), "{body}");
    assert!(body.trim_end().ends_with("</body></html>"), "{body}");
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/html; charset=utf-8"
    );

    let app = description(&body);
    assert_eq!(
        app["route"],
        json!([
            { "component": "src/app/layout.rs" },
            { "component": "src/app/users/page.rs" },
        ])
    );
    assert_eq!(
        template(&app, "src/app/layout.rs"),
        "<header>Top</header><slot />"
    );
    assert!(
        template(&app, "src/app/users/page.rs")
            .starts_with("<section class=\"users\"><h1>Users</h1>"),
        "{app}"
    );
    // The served body carries sanitized SSR HTML beside the description:
    // server markup and escaped values are visible, while client bindings
    // and handlers stay inside `pp-app`.
    let open = body
        .find("<script type=\"application/json\" pp-app>")
        .unwrap();
    let close = open + body[open..].find("</script>").unwrap();
    let served = format!("{}{}", &body[..open], &body[close..]);
    assert!(
        served.contains("<section class=\"users\"><h1>Users</h1>"),
        "{served}"
    );
    assert!(!served.contains("{count}"), "{served}");
    assert!(!served.contains("pp-onclick"), "{served}");
    assert!(!served.contains("start=\"{3}\""), "{served}");
}

/// Rust values are escaped on the way in, in both positions.
#[tokio::test]
async fn interpolated_values_are_escaped() {
    let (_, body, _) = get_url("/users").await;
    let app = description(&body);
    let page = template(&app, "src/app/users/page.rs");

    assert!(
        page.contains("<p title=\"Ada &amp; &lt;Lovelace&gt;\">Ada &amp; &lt;Lovelace&gt;</p>"),
        "{page}"
    );
    assert!(!page.contains("<Lovelace>"), "{page}");
}

/// A value's braces are references, never a client expression.
#[tokio::test]
async fn a_value_cannot_open_a_client_expression() {
    let (_, body, _) = get_url("/users").await;
    let app = description(&body);
    let page = template(&app, "src/app/users/page.rs");
    assert!(
        page.contains(
            "<p class=\"note\" data-note=\"&#123;steal()&#125;\">&#123;steal()&#125;</p>"
        ),
        "{page}"
    );
    assert!(!page.contains("{steal()}"), "{page}");
}

/// A `{…}` binding belongs to the client runtime: it is in the template as
/// written, for the runtime to compile into nothing and look up.
#[tokio::test]
async fn a_client_binding_reaches_the_browser_intact() {
    let (_, body, _) = get_url("/users").await;
    let app = description(&body);
    assert!(
        template(&app, "src/app/users/page.rs").contains("<p>Seen {count} times</p>"),
        "{app}"
    );
}

/// A server component is markup of the file that writes it: its options are
/// the page's, with nothing around them, even under a `<select>`.
#[tokio::test]
async fn a_server_component_renders_where_it_is_written() {
    let (_, body, _) = get_url("/users").await;
    let app = description(&body);
    assert!(
        template(&app, "src/app/users/page.rs").contains(
            "<select><option value=\"s\">Small</option><option value=\"l\">Large</option></select>"
        ),
        "{app}"
    );
}

/// A client component's tag carries its props: a string as the attribute's
/// text, anything else as JSON the runtime reads as that value. Its
/// definition is described once, however many tags name it, under its
/// `file#Function` key.
#[tokio::test]
async fn a_client_component_is_its_tag_and_one_definition() {
    let (_, body, _) = get_url("/users").await;
    let app = description(&body);
    let page = template(&app, "src/app/users/page.rs");
    assert!(
        page.contains("<x-counter label=\"Ada &amp; &lt;Lovelace&gt;\" start=\"{3}\"></x-counter>"),
        "{page}"
    );
    assert!(
        page.contains("<x-counter label=\"Second\" start=\"{7}\"></x-counter>"),
        "{page}"
    );

    let key = "crates/rahti/tests/router.rs#Counter";
    assert_eq!(
        app["components"]["src/app/users/page.rs"]["imports"]["x-counter"],
        key
    );
    let counter = template(&app, key);
    assert!(counter.starts_with("<div class=\"counter\">"), "{counter}");
    assert!(counter.contains("<b>{pp.props.label}</b>"), "{counter}");
    // The page and two components: the two counters share one definition.
    assert_eq!(app["components"].as_object().unwrap().len(), 4, "{app}");
}

/// A callback on a component's tag is the caller's code, written on the tag
/// for the runtime to hand the component; what the tag holds is placed
/// where the component writes `@{children}`.
#[tokio::test]
async fn a_tags_client_prop_and_children_are_the_callers() {
    let (_, body, _) = get_url("/users").await;
    let app = description(&body);
    assert!(
        template(&app, "src/app/users/page.rs")
            .contains("<x-button on-click=\"{() =&gt; save()}\">Save</x-button>"),
        "{app}"
    );
    assert!(
        template(&app, "crates/rahti/tests/router.rs#Button").contains("<slot></slot>"),
        "{app}"
    );
}

/// A `macro_rules!` variable is substituted wherever markup is tokens, a
/// `{…}` binding included: the page gets what the macro was called with, never
/// the variable's name, and the rest of the binding as it was written.
#[test]
fn a_macro_variable_substitutes_inside_a_binding() {
    macro_rules! dot {
        ($i:literal, $field:ident, $label:literal) => {
            html! {
                <circle cx={points[$i]?.$field} title={$label + " " + points[$i]?.name}>
                    {points[$i]?.name}
                </circle>
            }
        };
    }
    assert_eq!(
        dot!(3, x, "Point").as_str(),
        concat!(
            "<circle cx=\"{points[3]?.x}\" ",
            "title=\"{&quot;Point&quot; + &quot; &quot; + points[3]?.name}\">",
            "{points[3]?.name}</circle>"
        )
    );

    // A whole binding passed as one variable is the caller's, as written.
    macro_rules! mark {
        ($cx:tt) => {
            html! { <circle cx=$cx></circle> }
        };
    }
    assert_eq!(
        mark!({ points[0]?.x }).as_str(),
        "<circle cx=\"{ points[0]?.x }\"></circle>"
    );

    // A `$` JavaScript name in a template is no variable, and stays.
    macro_rules! named {
        ($i:literal) => {
            html! { <p title={$el.at($i)}></p> }
        };
    }
    assert_eq!(named!(4).as_str(), "<p title=\"{$el.at(4)}\"></p>");
}

/// Outside a binding a variable is a tag name, an attribute value, text, or
/// part of a server value.
#[test]
fn a_macro_variable_substitutes_into_markup() {
    macro_rules! panel {
        ($tag:ident, $label:literal, $text:literal, $value:expr, $i:literal) => {
            html! {
                <$tag title=$label data-total=@{$value}>
                    $text
                    <b hidden={count > $i}>"more"</b>
                </$tag>
            }
        };
    }
    let body = panel!(section, "Totals", "Sum", 1 + 1, 7);
    assert_eq!(
        body.as_str(),
        "<section title=\"Totals\" data-total=\"2\">Sum<b hidden=\"{count &gt; 7}\">more</b></section>"
    );
}

/// PulsePoint reads `${` as a literal template placeholder, so a dollar sign
/// never reaches the page directly before a binding, however it was written.
#[test]
fn a_dollar_sign_never_touches_the_binding_after_it() {
    let value = "$";
    assert_eq!(
        html! { <p>"$"{price}</p> }.as_str(),
        "<p>{\"$\"}{price}</p>"
    );
    assert_eq!(
        html! { <p>@{value}{price}</p> }.as_str(),
        "<p>{\"$\"}{price}</p>"
    );
    assert_eq!(
        html! { <p>"&#36;"{price}</p> }.as_str(),
        "<p>{\"$\"}{price}</p>"
    );
    assert_eq!(
        html! { <p>"US$$"{price}</p> }.as_str(),
        "<p>US{\"$\"}{\"$\"}{price}</p>"
    );
    // A dollar with anything after it is ordinary text.
    assert_eq!(html! { <p>"$ "{price}</p> }.as_str(), "<p>$ {price}</p>");
    // A literal `${…}` is still written as text, braces and all.
    assert_eq!(
        html! { <p>"$&#123;price&#125;"</p> }.as_str(),
        "<p>$&#123;price&#125;</p>"
    );
}

// --------------------------------------------------------------- layers

/// Without the page marker, an API handler would come back wrapped in a
/// document.
#[tokio::test]
async fn an_api_route_is_not_wrapped() {
    let (status, body, res) = get_url("/api/health").await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "{\"ok\":true}");
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/json"
    );
}

#[tokio::test]
async fn an_unrouted_url_is_not_answered() {
    let (status, _, _) = get_url("/nothing-here").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ------------------------------------------------------------- failures

/// A page returning `Err` is replaced by its boundary, keeping the status:
/// the boundary is the route's entry below the layouts above it.
#[tokio::test]
async fn a_failed_page_is_replaced_by_its_boundary() {
    let (status, body, _) = get_url("/customers").await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.starts_with("<html lang=\"en\">"), "{body}");
    let app = description(&body);
    assert_eq!(
        app["route"],
        json!([
            { "component": "src/app/layout.rs" },
            { "component": "src/app/error.rs" },
        ])
    );
    let error = template(&app, "src/app/error.rs");
    assert!(
        error.starts_with("<section class=\"error\"><h1>Not Found</h1>"),
        "{error}"
    );
    assert!(error.contains("<p>no such customer</p>"), "{error}");
}

/// The layout below the boundary belongs to the subtree that failed, so the
/// error UI replaces it rather than sitting inside it.
#[tokio::test]
async fn the_layouts_below_the_boundary_are_skipped() {
    let (_, body, _) = get_url("/customers").await;
    let app = description(&body);
    assert!(
        app["components"].get("src/app/(shop)/layout.rs").is_none(),
        "{app}"
    );
}

/// A panicking handler becomes a rendered page rather than a dropped
/// connection. In development a server error's page is served as plain
/// markup, with no description, so it shows even when the runtime does not
/// mount; anywhere else it is described like every page.
#[tokio::test]
async fn a_panicking_page_is_caught_and_rendered() {
    let (status, body, _) = get_url("/boom").await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        body.starts_with("<html lang=\"en\">"),
        "the boundary is still wrapped: {body}"
    );
    if cfg!(debug_assertions) {
        assert!(!body.contains("pp-app"), "{body}");
        assert!(
            body.contains(
                "<body class=\"app\"><header>Top</header><section class=\"error\"><h1>Internal Server Error</h1>"
            ),
            "{body}"
        );
        assert!(body.contains("the database went away"), "{body}");
    } else {
        let app = description(&body);
        let error = template(&app, "src/app/error.rs");
        assert!(error.contains("<h1>Internal Server Error</h1>"), "{error}");
    }
}

// ----------------------------------------------------------- live reload

/// The root layout injects the client, once, where it closes `</body>`.
#[tokio::test]
async fn the_dev_client_is_injected_once() {
    let (_, body, _) = get_url("/customers").await;

    let copies = body.matches("/__rahti/dev.js").count();
    if cfg!(debug_assertions) {
        assert_eq!(copies, 1, "one client, however many layouts: {body}");
        assert!(
            body.contains("</script></body></html>"),
            "it goes last: {body}"
        );
    } else {
        assert_eq!(copies, 0, "nothing is injected in a release build");
    }
}

// ------------------------------------------------- mounting in a browser

/// A root layout that loads the runtime, as the scaffold's does.
#[cfg(feature = "browser-test")]
fn mounting_layout(children: Html) -> Html {
    html! {
        <html lang="en">
            <head><script type="module" src="/main.js"></script></head>
            <body>@{children}</body>
        </html>
    }
    .__route("src/app/layout.rs")
}

#[cfg(feature = "browser-test")]
async fn counters() -> Html {
    html! {
        <main>
            <Counter label="First" start={3} />
            <Counter label="Second" start={7} />
        </main>
    }
    .__route("src/app/page.rs")
}

/// A description document mounts under the security headers every
/// response carries: `script-src 'self'`, and Trusted Types required for
/// the runtime's own policy. The description is data, which no policy
/// runs; the runtime renders it, a client component reads the props its
/// tag was given, and a click changes its state, with no violation.
#[cfg(feature = "browser-test")]
#[tokio::test(flavor = "multi_thread")]
async fn a_description_mounts_under_the_content_security_policy() {
    use rahti::browser::{Browser, serve};
    let bundle = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../public/js/pp-reactive-v2.min.js");
    let Ok(bundle) = std::fs::read_to_string(&bundle) else {
        eprintln!("skipped: no bundle at {}", bundle.display());
        return;
    };
    let script = |body: String| {
        (
            [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
            body,
        )
    };
    let main = "import \"/js/pp-reactive-v2.min.js\";\n\
                import \"/_rahti/client.js\";\n\
                globalThis.pp.mount();\n";
    let app = Router::new()
        .route("/", get(counters))
        .layer(map_response(|res| {
            rahti::apply_root_layout(mounting_layout, res)
        }))
        .route(
            "/js/pp-reactive-v2.min.js",
            get(move || {
                let bundle = bundle.clone();
                async move { script(bundle) }
            }),
        )
        .route(
            "/main.js",
            get(move || async move { script(main.to_string()) }),
        )
        .merge(rahti::client::routes())
        .layer(rahti::security_headers());
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.expect("the browser starts") else {
        return;
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();
    browser
        .wait_for("document.querySelectorAll('x-counter button')[1]?.textContent === '7'")
        .await
        .unwrap();
    assert_eq!(browser.text("x-counter b").await.unwrap(), "First");
    browser.click("x-counter button").await.unwrap();
    browser
        .wait_for("document.querySelector('x-counter button')?.textContent === '4'")
        .await
        .unwrap();

    // This router serves no dev client and no icon: only what it serves
    // is held to the policy.
    let violations: Vec<_> = browser
        .errors()
        .into_iter()
        .filter(|error| !error.text.contains("/__rahti/dev.js") && !error.text.contains("favicon"))
        .collect();
    assert!(violations.is_empty(), "{violations:?}");
}

#[component]
fn PrintedLabel(value: &str) -> Html {
    html! { <strong>@{value}</strong> }
}

#[component]
fn LiveChild(title: &str) -> Html {
    html! { <em>{pp.props.title}</em> }
}

#[component]
fn PrintedFrame(children: Html) -> Html {
    html! { <section>@{children}<LiveChild /></section> }
}

#[component]
fn MixedPanel(name: &str) -> Html {
    html! {
        <article>
            <PrintedFrame><button onclick={increase()}>{count}</button></PrintedFrame>
            <PrintedLabel value=@{name.trim()} />
            <script>r##"
                const [count, setCount] = pp.state(0);
                function increase() { setCount(count + 1); }
            "##</script>
        </article>
    }
}

#[tokio::test]
async fn composed_definitions_carry_imports_and_escape_each_instances_markup() {
    for name in ["<Ada>{count}", "Bert"] {
        let page = html! { <main><MixedPanel name=@{name} /></main> }.__route("src/app/page.rs");
        let response = rahti::root_document(vec![layout(rahti::slot()), page]);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let app = description(std::str::from_utf8(&body).unwrap());
        let panel = "crates/rahti/tests/router.rs#MixedPanel";
        let markup = template(&app, panel);
        assert!(markup.contains("<section><button"), "{markup}");
        assert!(markup.contains("{count}</button>"), "{markup}");
        assert_eq!(
            app["components"][panel]["imports"]["x-live-child"],
            "crates/rahti/tests/router.rs#LiveChild"
        );
        let page = template(&app, "src/app/page.rs");
        assert!(!page.contains("rahti-value0"), "{page}");
        assert!(!page.contains("<Ada>"), "{page}");
        if name == "Bert" {
            assert!(
                page.contains("<strong>Bert</strong>") && !page.contains("Ada"),
                "{page}"
            );
        } else {
            assert!(
                page.contains("<strong>&lt;Ada&gt;&#123;count&#125;</strong>"),
                "{page}"
            );
        }
    }
}
