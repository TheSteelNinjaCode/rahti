//! A request in, a page out.
//!
//! The unit tests either side of this one cover the pieces; this covers them
//! wired together the way `src/routes.rs` wires them. The handlers below are
//! written the way a `page.rs` is written, the layers are the ones codegen
//! emits, and the markup goes through the real `html!` macro — so a change
//! that breaks the contract between the macro, the runtime and the generated
//! router fails here.

// `html!` expands to `crate::rahti::` paths, so an app has to make the
// runtime reachable there. `src/main.rs` says exactly this line, and a test
// crate is an app like any other.
pub use rahti;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::middleware::map_response;
use axum::response::Response;
use axum::routing::get;
use http_body_util::BodyExt;
use rahti::{Bindings, Error, ErrorInfo, Html, component, html};
use tower::ServiceExt;

// ------------------------------------------------------------ the app

/// The document shell, as `app/layout.rs` writes it.
fn layout(children: Html) -> Html {
    html! {
        <html lang="en">
            <body class="app">
                @{children}
            </body>
        </html>
    }
}

/// A section wrapper, as a nested `layout.rs` writes it.
fn section_layout(children: Html) -> Html {
    html! {
        <main class="section">
            @{children}
        </main>
    }
}

/// The nearest boundary, as `error.rs` writes it.
fn boundary(error: ErrorInfo) -> Html {
    html! {
        <section class="error">
            <h1>@{error.reason()}</h1>
            <p>@{error.message()}</p>
        </section>
    }
}

/// A component taking its tag's `{…}` props, as `Bindings`.
#[component]
fn Button(bindings: Bindings, children: Html) -> Html {
    html! { <button class="btn" @{..bindings}>@{children}</button> }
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
            <Button onclick={save()}>"Save"</Button>
        </section>
    }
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
        .layer(map_response(|res| {
            rahti::apply_root_layout(layout, "layout_root", res)
        }));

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
        .layer(map_response(|res| {
            rahti::apply_root_layout(layout, "layout_root", res)
        }));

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

#[tokio::test]
async fn a_page_is_rendered_inside_its_layout() {
    let (status, body, res) = get_url("/users").await;

    assert_eq!(status, StatusCode::OK);
    assert!(
        body.starts_with("<html lang=\"en\"><body class=\"app\">"),
        "{body}"
    );
    assert!(
        body.contains("<section class=\"users\"><h1>Users</h1>"),
        "{body}"
    );
    assert!(body.trim_end().ends_with("</body></html>"), "{body}");
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/html; charset=utf-8"
    );
}

/// Rust values are escaped on the way in, in both positions.
#[tokio::test]
async fn interpolated_values_are_escaped() {
    let (_, body, _) = get_url("/users").await;

    assert!(
        body.contains("<p title=\"Ada &amp; &lt;Lovelace&gt;\">"),
        "{body}"
    );
    assert!(body.contains(">Ada &amp; &lt;Lovelace&gt;</p>"), "{body}");
    assert!(!body.contains("<Lovelace>"), "{body}");
}

/// A value's braces are references, never a client expression, and inside
/// the root layout's `@{children}` they ride one encoding layer up so the browser's
/// parse of the deferred template leaves the reference for the runtime.
#[tokio::test]
async fn a_value_cannot_open_a_client_expression() {
    let (_, body, _) = get_url("/users").await;
    assert!(
        body.contains(
            "<p class=\"note\" data-note=\"&amp;#123;steal()&amp;#125;\">&amp;#123;steal()&amp;#125;</p>"
        ),
        "{body}"
    );
    assert!(!body.contains("{steal()}"), "{body}");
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
/// part of a server value. A string is never substituted into, so a script
/// takes the value as a server value bound above the template.
#[test]
fn a_macro_variable_substitutes_into_markup() {
    macro_rules! panel {
        ($tag:ident, $label:literal, $text:literal, $value:expr, $i:literal) => {{
            let index = $i;
            html! {
                <$tag title=$label data-total=@{$value}>
                    $text
                    <b hidden={count > index}>"more"</b>
                    <script>r##"
                        const index = @{index};
                        const count = 1;
                    "##</script>
                </$tag>
            }
        }};
    }
    let body = panel!(section, "Totals", "Sum", 1 + 1, 7);
    let body = body.as_str();
    assert!(
        body.starts_with("<section title=\"Totals\" data-total=\"2\">Sum<b hidden="),
        "{body}"
    );
    assert!(body.contains("pp-data=\"[7]\""), "{body}");
    assert!(body.ends_with("</section>"), "{body}");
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
        "<p>$&amp;#123;price&amp;#125;</p>"
    );
}

/// Static options, as a component returns them for a `<select>`.
#[component]
fn Sizes() -> Html {
    html! {
        <>
            <option value="s">"Small"</option>
            <option value="l">"Large"</option>
        </>
    }
}

/// Cells with state of their own, as a component returns them for a `<tr>`.
#[component]
fn Cells() -> Html {
    html! {
        <>
            <td>{count}</td>
            <script>r##"const [count] = pp.state(0);"##</script>
        </>
    }
}

/// Through the real macro: a fragment with client code is named, so the
/// runtime mounts it as a component; one with none ships unnamed, so it is
/// plain grouping even under a `<select>`, where the runtime refuses a named
/// fragment because no wrapper element can live there.
#[test]
fn only_a_fragment_with_client_code_is_named() {
    let select = html! { <select><Sizes /></select> };
    assert_eq!(
        select.as_str(),
        "<select><!--pp:--><option value=\"s\">Small</option><option value=\"l\">Large</option><!--/pp--></select>"
    );
    let row = html! { <tr><Cells /></tr> };
    assert!(
        row.as_str().starts_with("<tr><!--pp:cells_"),
        "{}",
        row.as_str()
    );
}

/// A component tag's `{…}` props reach the element the component renders,
/// as live source.
#[tokio::test]
async fn bindings_put_a_callers_handler_on_the_element() {
    let (_, body, _) = get_url("/users").await;
    assert!(body.contains("onclick=\"{save()}\""), "{body}");
}

/// A `{…}` binding belongs to the client runtime: it is still in the HTML,
/// as written, for the runtime to read back off the page.
#[tokio::test]
async fn a_client_binding_reaches_the_browser_intact() {
    let (_, body, _) = get_url("/users").await;
    assert!(body.contains("Seen {count} times"), "{body}");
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

/// A page returning `Err` is replaced by its boundary, keeping the status,
/// and the layouts above the boundary still wrap the result.
#[tokio::test]
async fn a_failed_page_is_replaced_by_its_boundary() {
    let (status, body, _) = get_url("/customers").await;

    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        body.starts_with("<html lang=\"en\"><body class=\"app\">"),
        "{body}"
    );
    assert!(
        body.contains("<section class=\"error\"><h1>Not Found</h1>"),
        "{body}"
    );
    assert!(body.contains("<p>no such customer</p>"), "{body}");
}

/// The layout below the boundary belongs to the subtree that failed, so the
/// error UI replaces it rather than sitting inside it.
#[tokio::test]
async fn the_layouts_below_the_boundary_are_skipped() {
    let (_, body, _) = get_url("/customers").await;
    assert!(!body.contains("<main class=\"section\">"), "{body}");
}

/// A panicking handler becomes a rendered page rather than a dropped
/// connection.
#[tokio::test]
async fn a_panicking_page_is_caught_and_rendered() {
    let (status, body, _) = get_url("/boom").await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body.contains("<h1>Internal Server Error</h1>"), "{body}");
    assert!(body.contains("the database went away"), "{body}");
    assert!(
        body.starts_with("<html lang=\"en\">"),
        "the boundary is still wrapped: {body}"
    );
}

// ----------------------------------------------------------- live reload

/// The root layout injects the client, once, where it closes `</body>`; a
/// nested layout's output is the root's children and gets none.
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

// ----------------------------------------------------- unscoped bindings

/// A component with a scope of its own, which places what it is handed.
#[component]
fn Frame(children: Html) -> Html {
    html! {
        <div class="frame">
            <b>{inner}</b>
            @{children}
            <script>r##"const [inner] = pp.state(1);"##</script>
        </div>
    }
}

/// The same, handed its markup as a prop.
#[component]
fn Slot(body: Html) -> Html {
    html! {
        <div class="slot">
            <b>{inner}</b>
            @{body}
            <script>r##"const [inner] = pp.state(1);"##</script>
        </div>
    }
}

/// A component with a scope and a loop, which places a cell in each row.
#[component]
fn Rows(cell: Html) -> Html {
    html! {
        <table>
            <template pp-for="row in rows">
                <tr key={row.id}>@{cell}</tr>
            </template>
            <script>r##"const rows = [{ id: 1, name: "a" }];"##</script>
        </table>
    }
}

/// A script-less component: what it places renders in its caller's block.
#[component]
fn Plain(children: Html) -> Html {
    html! {
        <section class="plain">@{children}</section>
    }
}

/// Templates built on their own and rendered in a block whose script does
/// not declare what they read: each binding throws on the page.
async fn handed() -> Html {
    let children = html! { <p>{handedChildren}</p> };
    let through = html! { <p>{throughPlain}</p> };
    let under = html! { <p>{underPlain}</p> };
    let prop = html! { <p>{asProp}</p> };
    let call = html! { <p>{called}</p> };
    let list = Html::concat([
        html! { <p>{first}</p> },
        html! { <button onclick={second()}>"Second"</button> },
    ]);
    let stray = html! { <p>{nowhere}</p> };
    html! {
        <main>
            <Frame>@{children}</Frame>
            <Frame>
                <Plain>@{through}</Plain>
            </Frame>
            <Plain>
                <Frame>@{under}</Frame>
            </Plain>
            <Slot body=@{prop} />
            @{Frame(call)}
            <Frame>@{list}</Frame>
            @{stray}
            <script>r##"
                const [handedChildren, throughPlain, underPlain, asProp, called, first] = [1, 2, 3, 4, 5, 6];
                function second() {}
            "##</script>
        </main>
    }
}

/// The same templates where the block that renders them declares what they
/// read, and the code that is the same in every scope.
async fn kept() -> Html {
    let direct = html! { <p>{tick}</p> };
    let plain = html! { <p>{tick}</p> };
    let list = Html::concat([html! { <p>{tick}</p> }, html! { <i>{tick}</i> }]);
    // Never placed: compiled, and read for what it compiled to.
    let unplaced = html! { <p>{ghost}</p> };
    let everywhere = html! {
        <button onclick={event.preventDefault()}>{pp.props.label}{window.name}</button>
    };
    // Markup written for the component that renders it.
    let theirs = html! { <p>{inner}</p> };
    let cell = html! { <td>{row.name}</td> };
    html! {
        <main data-unplaced=@{unplaced.as_str().len()}>
            @{direct}
            <Plain>@{plain}</Plain>
            @{list}
            <Frame>@{everywhere}</Frame>
            <Frame>@{theirs}</Frame>
            <Frame>
                <>
                    <p>{inner}</p>
                </>
            </Frame>
            <Rows cell=@{cell} />
            <script>r##"const [tick] = pp.state(0);"##</script>
        </main>
    }
}

/// A component with a scope of its own that builds part of its markup on
/// its own, around a script-less component: what it writes between that
/// component's tags is its own to read.
#[component]
fn Holder() -> Html {
    let nested = html! {
        <Plain>
            <i>{held}</i>
        </Plain>
    };
    html! {
        <div class="holder">
            @{nested}
            @{if true {
                html! {
                    <Plain>
                        <b>{held}</b>
                    </Plain>
                }
            } else {
                Html::empty()
            }}
            <script>r##"const [held] = pp.state(1);"##</script>
        </div>
    }
}

/// Fragment-rooted children read the component that places them: a name of
/// the writer's is not declared there, through a script-less component too,
/// while the placing component's own names and loop rows are.
async fn fragments() -> Html {
    html! {
        <main>
            <Frame>
                <>
                    <i>{fragmentTick}</i>
                    <button onclick={fragmentSave()}>"Save"</button>
                </>
            </Frame>
            <Frame>
                <Plain>
                    <>
                        <i>{throughFragment}</i>
                    </>
                </Plain>
            </Frame>
            <Plain>
                <>
                    <i>{ownTick}{pp.props.label}</i>
                </>
            </Plain>
            <Frame>
                <>
                    <b>{inner}</b>
                    <Plain>
                        <i>{ownTick}</i>
                    </Plain>
                </>
            </Frame>
            <Holder />
            <script>r##"
                const [fragmentTick, throughFragment, ownTick] = [1, 2, 3];
                function fragmentSave() {}
            "##</script>
        </main>
    }
}

/// The two pages behind the session guard, as the generated router has
/// every page: it is what knows which request a page renders for.
fn scoped() -> Router {
    Router::new()
        .route("/handed", get(handed))
        .route("/kept", get(kept))
        .route("/fragments", get(fragments))
        .layer(rahti::auth_guard())
}

async fn render(url: &str) -> String {
    let res = scoped()
        .oneshot(Request::builder().uri(url).body(Body::empty()).unwrap())
        .await
        .expect("the router answered");
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.expect("a body").to_bytes();
    String::from_utf8(bytes.to_vec()).expect("utf-8")
}

/// The name each render error of `route` reports, sorted.
fn reported(route: &str) -> Vec<String> {
    let mut names: Vec<String> = rahti::testing::render_errors()
        .into_iter()
        .filter(|error| error.route == route)
        .map(|error| {
            let (_, rest) = error.message.split_once('`').expect("a name");
            rest.split('`').next().expect("a name").to_string()
        })
        .collect();
    names.sort();
    names
}

/// Fragment-rooted children between a component's tags read the component
/// that places them, so a name of the writer's is reported there as the page
/// renders, with the form that fixes it. Element-rooted children a component
/// builds in a `let`, or writes inline, are owned by that component and not
/// by the file it is declared in.
#[cfg(debug_assertions)]
#[tokio::test]
async fn fragment_children_that_read_the_writer_are_reported() {
    let body = render("/fragments").await;
    assert_eq!(
        reported("/fragments"),
        ["fragmentSave", "fragmentTick", "throughFragment"]
    );
    let errors = rahti::testing::render_errors();
    let error = errors
        .iter()
        .find(|error| error.route == "/fragments" && error.message.contains("`fragmentTick`"))
        .expect("the report");
    assert!(error.at.contains("tests/router.rs:"), "{error:?}");
    assert!(
        error
            .message
            .contains("Fragment-rooted (`<>…</>`) children"),
        "{error:?}"
    );

    // What `Holder` writes between `Plain`'s tags reads `Holder`: both the
    // template in its `let` and the one written inline name it as owner.
    let owner = body
        .split("pp-component=\"holder_")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .map(|hash| format!("holder_{hash}"))
        .expect("the holder");
    assert_eq!(
        body.matches(&format!("<template pp-owner=\"{owner}\">"))
            .count(),
        2,
        "{body}"
    );
}

/// A template with no `<script>` reads the scope of the block that renders
/// it. Handed to a component with a scope of its own — between its tags, as
/// a prop, through a script-less component, in a list — its binding reads a
/// name that component does not declare, and the page that rendered it is
/// told so as it renders, once.
#[cfg(debug_assertions)]
#[tokio::test]
async fn a_binding_rendered_in_a_block_that_does_not_declare_it_is_reported() {
    let body = render("/handed").await;
    // The page renders all the same: the binding fails in the browser.
    assert!(body.contains("<p>{handedChildren}</p>"), "{body}");
    render("/handed").await;

    assert_eq!(
        reported("/handed"),
        [
            "asProp",
            "called",
            "first",
            "handedChildren",
            "nowhere",
            "second",
            "throughPlain",
            "underPlain"
        ]
    );

    let errors = rahti::testing::render_errors();
    let error = errors
        .iter()
        .find(|error| error.route == "/handed" && error.message.contains("`handedChildren`"))
        .expect("the report");
    // Where the binding is written, and the block that rendered it.
    assert!(error.at.contains("tests/router.rs:"), "{error:?}");
    assert!(
        error.message.starts_with(&format!(
            "rahti[RAHTI_UNSCOPED_BINDING]: `handedChildren`, read at {}, is not declared by \
             the block that renders it: `frame_",
            error.at
        )),
        "{error:?}"
    );
    for form in [
        "tests/router.rs:",
        "<Card><p>{handedChildren}</p></Card>",
        "<Card handedChildren={handedChildren} />",
        "`pp.props.handedChildren`",
        "run: cargo rahti explain RAHTI_UNSCOPED_BINDING",
    ] {
        assert!(error.message.contains(form), "{form}: {error:?}");
    }
    // The page's own block answers for what it places itself.
    let stray = errors
        .iter()
        .find(|error| error.route == "/handed" && error.message.contains("`nowhere`"))
        .expect("the report");
    assert!(
        stray
            .message
            .contains("the block that renders it: the block written at "),
        "{stray:?}"
    );
}

/// Nothing is reported where the binding has its name: placed by the block
/// that wrote it, through a script-less component, in a list, in the rows
/// of the component's loop, or never placed at all; and nothing for `pp`,
/// an event or the window.
#[cfg(debug_assertions)]
#[tokio::test]
async fn a_binding_rendered_where_its_name_is_declared_is_not_reported() {
    let body = render("/kept").await;
    assert!(body.contains("<td>{row.name}</td>"), "{body}");
    assert_eq!(reported("/kept"), Vec::<String>::new());
}
