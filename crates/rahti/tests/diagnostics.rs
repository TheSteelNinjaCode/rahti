//! The wording of the compile errors a value of the wrong type gets.
//!
//! A value written into `html!`, a `<script>`, a spread, or an `#[rpc]`,
//! `#[job]` or `#[socket]` signature meets a trait of this crate, and each
//! trait says what to write instead. Only the compiler can show that, so this
//! test compiles a small crate that makes every mistake once and reads what
//! rustc printed.
//!
//! Where rustc printed it is held too: an error about an `@{…}` value is
//! underlined at that value, never across the `html!` that contains it.
//!
//! The crate is written under `target/`, builds into a target directory of
//! its own, and resolves from the workspace's lock file without the network.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const MANIFEST: &str = r#"[package]
name = "rahti-ui-diagnostics"
version = "0.0.0"
edition = "2024"
publish = false

[workspace]

[dependencies]
rahti = { path = "RAHTI", features = ["ws"] }
serde = { version = "1", features = ["derive"] }
"#;

const LIB: &str = r###"use rahti::client::{Callback, Prop};
use rahti::ws::Socket;
use rahti::{Attrs, Html, component, html, rpc, socket};

pub struct Row {
    pub name: String,
}

pub fn text(row: Row) -> Html {
    html! { <p>@{row}</p> }
}

pub fn spread(count: u32) -> Html {
    html! { <div @{..count}></div> }
}

pub fn attribute(row: Row) -> Html {
    html! {
        <a
            class="link"
            href=@{row.name.as_bytes()}
        >
            "Open"
        </a>
    }
}

#[component]
pub fn Badge(label: &str, count: u32) -> Html {
    html! { <span title=@{label}>@{count}</span> }
}

pub fn prop(row: Row, owned: String) -> Html {
    html! {
        <div>
            <Badge label=@{&owned} count=@{row} />
        </div>
    }
}

#[component]
pub fn Frame(tone: Option<Row>, children: Html) -> Html {
    html! { <section class=@{tone}>@{children}</section> }
}

#[component]
pub fn Counted(value: Prop<String>, on_input: Callback<String>) -> Html {
    html! { <input value={pp.props.value} oninput={pp.props.onInput(event.currentTarget.value)} /> }
}

#[component]
pub fn Loose(label: &str) -> Html {
    html! { <b title=@{label}>{pp.props.title}</b> }
}

#[component]
pub fn Chip(attrs: Attrs) -> Html {
    html! { <b @{..attrs}>"chip"<script> r##"const on = 1;"##</script></b> }
}

#[component]
pub fn Shown(label: Prop<String>) -> Html {
    html! { <b>"shown"</b> }
}

#[rpc]
async fn save(row: Row) -> String {
    row.name
}

#[rpc]
async fn load() -> Row {
    Row { name: String::new() }
}

#[socket]
async fn chat(row: Row, socket: Socket) {
    let _ = (socket, row);
}

pub mod jobs;

#[path = "app/page.rs"]
pub mod page;

#[path = "app/layout.rs"]
pub mod layout;

#[component]
pub fn ServerWrap(name: &str, children: Html) -> Html {
    html! { <span title=@{name}>@{children}</span> }
}

#[component]
pub fn InstanceWrap(name: &str) -> Html {
    html! { <div><ServerWrap name=@{name}>{pp.props.name}</ServerWrap></div> }
}

#[component]
pub fn InstanceLabel(label: &str) -> Html {
    html! { <div><Badge label=@{label} count={1} />{pp.props.label}</div> }
}

#[component]
pub fn BrowserParent(label: &str) -> Html {
    html! { <div><InstanceLabel label="Rust" />{pp.props.label}</div> }
}

#[component]
pub fn Scripted(label: &str) -> Html {
    html! {
        <b>@{label}
            // A space before the literal keeps this script apart from the
            // route file's, which a test finds by its text.
            <script> r##"
                const shown = pp.props.labl;
            "##</script>
        </b>
    }
}
"###;

/// A route file: where a `<script>` and the server values it reads are
/// written.
const PAGE: &str = r###"use crate::{Badge, Counted, Row};
use rahti::{Html, html};


pub fn script(row: Row) -> Html {
    html! {
        <div>
            <script>r##"
                const row = @{row};
                console.log(row);
            "##</script>
        </div>
    }
}

pub fn conflicting_values() -> Html {
    html! { <div><form><textarea value={other}>{draft}</textarea></form></div> }
}

pub fn tags() -> Html {
    html! {
        <div>
            <Counted on_input={setWord} />
            <Counted value={word} on_input={setWord} titel={word} />
            <Badge label={word} count={1} />
            <Badge label="spread" count={2} {...word} />
            <script>r##"
                const [word, setWord] = pp.state("");
            "##</script>
        </div>
    }
}
"###;

/// A layout reading props, which no tag gives it.
const LAYOUT: &str = r###"use rahti::{Html, html};

pub fn layout(children: Html) -> Html {
    html! {
        <div title={pp.props.brand}>
            @{children}
            <script>r##"
                const rows = pp.props.items;
            "##</script>
        </div>
    }
}
"###;

const JOBS: &str = r#"use rahti::job;

#[job]
async fn sync(row: crate::Row) {
    let _ = row;
}
"#;

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the workspace root")
}

/// What `cargo check` prints for the crate above, compiled once for every
/// test of this file.
fn errors() -> &'static str {
    static ERRORS: OnceLock<String> = OnceLock::new();
    ERRORS.get_or_init(compile)
}

fn compile() -> String {
    let workspace = workspace();
    let root = workspace.join("target").join("ui-diagnostics");
    let src = root.join("crate").join("src");
    std::fs::create_dir_all(&src).unwrap();
    let rahti = Path::new(env!("CARGO_MANIFEST_DIR"))
        .display()
        .to_string()
        .replace('\\', "/");
    std::fs::write(
        root.join("crate/Cargo.toml"),
        MANIFEST.replace("RAHTI", &rahti),
    )
    .unwrap();
    std::fs::write(src.join("lib.rs"), LIB).unwrap();
    std::fs::write(src.join("jobs.rs"), JOBS).unwrap();
    std::fs::create_dir_all(src.join("app")).unwrap();
    std::fs::write(src.join("app/page.rs"), PAGE).unwrap();
    std::fs::write(src.join("app/layout.rs"), LAYOUT).unwrap();
    std::fs::copy(workspace.join("Cargo.lock"), root.join("crate/Cargo.lock")).unwrap();

    let output = Command::new(env!("CARGO"))
        .args(["check", "--offline", "--color", "never"])
        .current_dir(root.join("crate"))
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .expect("cargo runs");
    assert!(
        !output.status.success(),
        "the crate of mistakes compiled; every case in it has to be refused"
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_value_of_the_wrong_type_is_told_what_to_write() {
    let errors = errors();
    let expected = [
        // `@{row}` in markup.
        "`Row` cannot be written into `html!` with `@{…}`",
        "call `.to_string()`, or interpolate a field of it",
        "run: cargo rahti explain RAHTI_RENDER",
        // `@{row}` in a script.
        "`Row` cannot be written into a `<script>` with `@{…}`",
        "add `#[derive(serde::Serialize)]` to `Row`",
        "run: cargo rahti explain RAHTI_RENDER_JS",
        // `@{..count}`.
        "`u32` cannot be spread onto an element with `@{..…}`",
        "run: cargo rahti explain RAHTI_SPREAD",
        // An rpc parameter and an rpc's answer.
        "`Row` cannot be an `#[rpc]` parameter",
        "add `#[derive(serde::Deserialize)]` to `Row`",
        "run: cargo rahti explain RAHTI_RPC_PARAM",
        "`Row` cannot be returned from an `#[rpc]`",
        "add `#[derive(serde::Serialize)]` to `Row`",
        "run: cargo rahti explain RAHTI_RPC_RETURN",
        // A socket and a job argument.
        "`Row` cannot be a `#[socket]` parameter",
        "run: cargo rahti explain RAHTI_SOCKET_ARGUMENT",
        "`Row` cannot be a `#[job]` argument",
        "run: cargo rahti explain RAHTI_JOB_ARGUMENT",
    ];
    let missing: Vec<&str> = expected
        .into_iter()
        .filter(|line| !errors.contains(line))
        .collect();
    assert!(
        missing.is_empty(),
        "rustc did not print {missing:#?}\n\nIt printed:\n{errors}"
    );
}

/// The error whose first line contains `message`, reported at `value` —
/// the part of `line` rustc is to underline, where `line` is a line of the
/// crate above written once.
#[track_caller]
fn lands_on(message: &str, line: &str, value: &str, width: usize) {
    let errors = errors();
    let (file, source) = [
        ("src/lib.rs", LIB),
        ("src/app/page.rs", PAGE),
        ("src/app/layout.rs", LAYOUT),
    ]
    .into_iter()
    .find(|(_, source)| source.contains(line))
    .unwrap_or_else(|| panic!("the crate has no line `{line}`"));
    let at = source
        .lines()
        .position(|written| written.contains(line))
        .expect("the line is in its file");
    let written = source.lines().nth(at).unwrap();
    let column = written.find(value).expect("the value is on its line") + 1;
    let place = format!("--> {file}:{}:{column}\n", at + 1);
    let underline = "^".repeat(width);
    let found = errors.replace('\\', "/").split("\nerror").any(|error| {
        let mut lines = error.lines();
        lines.next().is_some_and(|first| first.contains(message))
                && error.contains(&place)
                && error.lines().any(|drawn| {
                    drawn.matches('^').count() == width && drawn.contains(&underline)
                })
                // One line of source and no more: an underline that runs
                // over several lines is drawn with a `|_` under them.
                && !error.contains("|_")
    });
    assert!(
        found,
        "no `{message}` at `{value}` ({place:?}, {width} wide).\n\nrustc printed:\n{errors}"
    );
}

#[test]
fn a_conflicting_textarea_points_to_its_text_binding() {
    lands_on(
        "RAHTI_UNRENDERABLE",
        "<textarea value={other}>",
        "{draft}",
        7,
    );
    assert!(errors().contains("<textarea value={draft}></textarea>"));
}

/// A value in markup, in an attribute, and spread: the underline is the
/// expression inside `@{…}`, and nothing else.
#[test]
fn a_markup_value_is_underlined_where_it_is_written() {
    lands_on(
        "`Row` cannot be written into `html!`",
        "html! { <p>@{row}</p> }",
        "row}",
        3,
    );
    lands_on(
        "`[u8]` cannot be written into `html!`",
        "href=@{row.name.as_bytes()}",
        "row.name.as_bytes()",
        "row.name.as_bytes()".len(),
    );
    lands_on(
        "`u32` cannot be spread onto an element",
        "html! { <div @{..count}></div> }",
        "count}",
        5,
    );
    // A block that asks whether it was handed markup asks the same value.
    lands_on(
        "`Row` cannot be written into `html!`",
        "<section class=@{tone}>",
        "tone}",
        4,
    );
}

/// A value in a `<script>` is inside one string, which a macro cannot point
/// into: the error is at the line that string opens on, the script the
/// value is written in.
#[test]
fn a_script_value_is_reported_at_its_script() {
    lands_on(
        "`Row` cannot be written into a `<script>`",
        "<script>r##\"",
        "r##\"",
        1,
    );
}

/// A component's prop is held to its parameter's type at the value: the
/// function is known before the props are read, so `&String` passes as the
/// `&str` asked for and a value of another type is the one underlined.
#[test]
fn a_component_prop_is_underlined_where_it_is_written() {
    lands_on(
        "mismatched types",
        "<Badge label=@{&owned} count=@{row} />",
        "{row}",
        "{row}".len(),
    );
    let errors = errors();
    assert!(errors.contains("expected `u32`, found `Row`"), "{errors}");
    assert!(
        !errors.contains("expected `&str`"),
        "`&owned` coerces to `&str`:\n{errors}"
    );
}

/// A client component's tag is held to its signature: a prop it leaves out
/// is refused at the tag's name, with the refusal for that prop, a prop no
/// parameter declares is not a field, and a binding for a value the server
/// knows is told what to write.
#[test]
fn a_component_tag_is_held_to_the_props_its_signature_declares() {
    lands_on(
        "rahti[RAHTI_PROP_MISSING]: `<Counted>` is not passed `value`, which `Counted` declares as `value: Prop<String>`",
        "<Counted on_input={setWord} />",
        "Counted",
        "Counted".len(),
    );
    // rustc underlines the value of a prop the struct has no field for.
    lands_on(
        "has no field named `titel`",
        "titel={word}",
        "{word} />",
        "{word}".len(),
    );
    lands_on(
        "`&str` takes a value the server knows, and this tag hands it a `{…}` binding",
        "<Badge label={word} count={1} />",
        "{word}",
        "{word}".len(),
    );
    let errors = errors();
    for expected in [
        "Pass it on the tag: `<Counted value={…} />`. A spread, `{...rest}`, fills only a prop a tag may leave out.",
        "A prop a tag may leave out is declared `value: Option<Prop<String>>`.",
        "run: cargo rahti explain RAHTI_PROP_MISSING",
        "a value the server knows is written `name=\"…\"` or `name=@{…}`",
    ] {
        assert!(errors.contains(expected), "no `{expected}` in:\n{errors}");
    }
    // A spread is client code, which a server component's tag takes none of.
    lands_on(
        "`Badge` is a server component, and this tag hands it client code",
        "<Badge label=\"spread\" count={2} {...word} />",
        "Badge label=\"spread\"",
        "Badge".len(),
    );
    assert!(
        errors.contains("`{…}`, `{...object}`, `key` and `pp-ref` go on a client component's tag"),
        "{errors}"
    );
    // The tag that passes both is not refused for either.
    assert_eq!(
        errors.matches("`<Counted>` is not passed").count(),
        1,
        "{errors}"
    );
}

/// A route file has no props: the read is refused on the prop it names.
#[test]
fn props_read_in_a_route_file_land_on_the_prop() {
    lands_on(
        "rahti[RAHTI_PROPS_IN_ROUTE_FILE]: `pp.props.brand` is read in a route file",
        "<div title={pp.props.brand}>",
        "brand}",
        "brand".len(),
    );
}

/// The refusals `#[component]` makes about its props are reported where the
/// prop is named, and nothing else about the component is.
#[test]
fn a_components_own_prop_refusals_land_on_the_prop() {
    lands_on(
        "rahti[RAHTI_PROP_UNDECLARED]: `Loose` reads `pp.props.title`",
        "<b title=@{label}>{pp.props.title}</b>",
        "title}",
        "title".len(),
    );
    lands_on(
        "rahti[RAHTI_BINDING_ON_SERVER_COMPONENT]: `Shown` declares `label: Prop<String>`",
        "pub fn Shown(label: Prop<String>)",
        "label",
        "label".len(),
    );
    // Inside a script the span is the whole literal, so the words say the
    // exact file, line and column of the read.
    let line = LIB
        .lines()
        .position(|line| line.contains("pp.props.labl"))
        .unwrap()
        + 1;
    let column = LIB.lines().nth(line - 1).unwrap().find("labl").unwrap() + 1;
    let errors = errors();
    assert!(
        errors.contains(&format!(
            "rahti[RAHTI_PROP_UNDECLARED]: `Scripted` reads `pp.props.labl` (at src/lib.rs:{line}:{column})"
        )),
        "{errors}"
    );
    assert!(
        !errors.contains("RAHTI_SCRIPT_IN_SERVER_MARKUP"),
        "a refused component is still expanded as itself:\n{errors}"
    );
}

/// A set of attributes on a client component is reported once, at the
/// parameter's type, and the error says what a client component takes.
#[test]
fn attrs_on_a_client_component_is_reported_once_with_what_to_take() {
    lands_on(
        "`Attrs` cannot be a client component's prop",
        "pub fn Chip(attrs: Attrs)",
        "Attrs)",
        "Attrs".len(),
    );
    let errors = errors();
    assert_eq!(
        errors
            .matches("`Attrs` cannot be a client component's prop")
            .count(),
        1,
        "{errors}"
    );
    assert!(
        errors.contains(
            "a client component's writer spreads a JavaScript object on its tag, `{...rest}`"
        ),
        "{errors}"
    );
}

#[test]
fn instance_parts_need_a_rust_call_and_a_self_closing_tag() {
    let errors = errors();
    for message in [
        "a server component with instance props must be self-closing here",
        "this component renders a server child per instance",
    ] {
        assert!(errors.contains(message), "missing {message}: {errors}");
    }
}
