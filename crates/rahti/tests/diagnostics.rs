//! The wording of the compile errors a value of the wrong type gets.
//!
//! A value written into `html!`, a `<script>`, a spread, or an `#[rpc]`,
//! `#[job]` or `#[socket]` signature meets a trait of this crate, and each
//! trait says what to write instead. Only the compiler can show that, so this
//! test compiles a small crate that makes every mistake once and reads what
//! rustc printed.
//!
//! The crate is written under `target/`, builds into a target directory of
//! its own, and resolves from the workspace's lock file without the network.

use std::path::{Path, PathBuf};
use std::process::Command;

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
use rahti::{Html, html, rpc, socket};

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

/// What `cargo check` prints for the crate above.
fn errors() -> String {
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
