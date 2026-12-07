//! The wording of the compile errors a value of the wrong type gets.
//!
//! A value written into `html!`, a `<script>`, a spread, or an `#[rpc]`,
//! `#[job]` or `#[socket]` signature meets a trait of this crate, and each
//! trait says what to write instead. Only the compiler can show that, so this
//! test compiles a small crate that makes every mistake once and reads what
//! rustc printed.
//!
//! Where rustc printed it is held too: an error about a `@{…}` value is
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

const LIB: &str = r###"use rahti::ws::Socket;
use rahti::{Html, component, html, rpc, socket};

pub struct Row {
    pub name: String,
}

pub fn text(row: Row) -> Html {
    html! { <p>@{row}</p> }
}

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

pub fn prop(row: Row, label: String) -> Html {
    html! {
        <div>
            <Badge label=@{&label} count=@{row} />
        </div>
    }
}

#[component]
pub fn Frame(tone: Option<Row>, children: Html) -> Html {
    html! { <section class=@{tone}>@{children}</section> }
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
        "write `@{value.to_string()}`, or interpolate a field of it",
        "run: cargo rahti explain RAHTI_RENDER",
        // `@{row}` in a script.
        "`Row` cannot be written into a `<script>` with `@{…}`",
        "wrap it as `Json(&value)`",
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
    let at = LIB
        .lines()
        .position(|written| written.contains(line))
        .unwrap_or_else(|| panic!("the crate has no line `{line}`"));
    let written = LIB.lines().nth(at).unwrap();
    let column = written.find(value).expect("the value is on its line") + 1;
    let place = format!("--> src/lib.rs:{}:{column}\n", at + 1);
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

/// A value in markup, in an attribute, and spread: the underline is the
/// expression between the braces, all of it and nothing else.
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
        "<Badge label=@{&label} count=@{row} />",
        "{row}",
        5,
    );
    let errors = errors();
    assert!(errors.contains("expected `u32`, found `Row`"), "{errors}");
    assert!(
        !errors.contains("expected `&str`"),
        "`@{{&label}}` with `label: String` is a `&str`:\n{errors}"
    );
}
