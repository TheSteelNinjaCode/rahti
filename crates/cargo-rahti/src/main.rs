//! `cargo rahti` — create and maintain Rahti projects.
//!
//! Cargo turns `cargo rahti <args>` into `cargo-rahti rahti <args>`, so the
//! first argument is the subcommand's own name and is skipped. Running the
//! binary directly works too, which is what the tests do.
//!
//! Each command reads its own arguments and reports unsupported options.

mod clean;
mod dev_server;
mod fmt;
mod generate;
mod native;
mod new;
mod prompt;
mod static_build;
mod templates;
mod upgrade;
mod wiring;

use std::process::ExitCode;

/// Written into `createdWith`, so a project records the version that made it.
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // `cargo rahti new app` arrives as `["rahti", "new", "app"]`; running the
    // binary directly gives `["new", "app"]`. Both are supported.
    let args: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .skip_while(|a| *a == "rahti")
        .collect();

    let result = match args.first().copied() {
        Some("new") => new::run(&args[1..]),
        Some("upgrade") => upgrade::run(&args[1..]),
        Some("build") => static_build::run(&args[1..]),
        Some("fmt") => fmt::run(&args[1..]),
        Some("generate") => generate::run(&args[1..]),
        Some("restart") => dev_server::run_restart(&args[1..]),
        Some("stop") => dev_server::run_stop(&args[1..]),
        Some("status") => dev_server::run_status(&args[1..]),
        Some("clean") => clean::run(&args[1..]),
        Some("__launch") => dev_server::run_launch(),
        // Handed to `cargo-rahti-native`, which is a separate install. Returns
        // rather than falling through to the `Result` below, because what the
        // helper exited with is what this should exit with.
        Some("native") => return native::run(&args[1..]),
        _ => return other(&args),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Everything that is not a command that does work.
fn other(args: &[&str]) -> ExitCode {
    match args.first().copied() {
        Some("--version" | "-V") => {
            println!("cargo-rahti {VERSION}");
            ExitCode::SUCCESS
        }
        Some("help" | "--help" | "-h") | None => {
            print!("{}", usage());
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("error: `{other}` is not a cargo-rahti command.\n");
            eprint!("{}", usage());
            ExitCode::FAILURE
        }
    }
}

fn usage() -> String {
    format!(
        "cargo-rahti {VERSION}
Create and maintain Rahti projects.

USAGE:
    cargo rahti new <name> [options]
    cargo rahti build --static [--out <directory>]
    cargo rahti upgrade [--dry-run] [--force [path...]] [--db [backend]] [--ws] [--mcp] [--a2a]
    cargo rahti native <command> [options]
    cargo rahti fmt [--check] [path...]
    cargo rahti restart [--timeout <seconds>]
    cargo rahti stop [--timeout <seconds>]
    cargo rahti status [--json]
    cargo rahti clean [--dry-run] [--older-than <days>] [--all]
    cargo rahti generate job <name> [--params name:Type,...]
    cargo rahti generate job-store
    cargo rahti generate session-store
    cargo rahti generate native-routes

NEW:
    A flag adds a feature. Leaving it out is how you say no.

    --tailwind         Add Tailwind CSS. Without it, plain CSS.
    --db [backend]     Add a database — sqlite, postgres or mysql. Bare
                       `--db` is sqlite, the one that needs no server.
                       Writes src/db.rs and adds SeaORM to Cargo.toml.
                       The database starts with no tables.
    --ws               Add WebSockets: the `ws` feature on the rahti
                       dependency, which compiles `rahti::ws` and the
                       `#[socket]` attribute.
    --mcp              Add Rahti's MCP developer tooling configuration.
                       Requires `cargo install rahti-mcp` once per machine.
    --a2a              Add an inbound Agent2Agent starter.
    --local <path>     Depend on a Rahti checkout by path rather than by
                       version. For working on the framework itself.

BUILD:
    --static           Render pages through the application router and copy
                       public assets. Dynamic pages need `static_paths()`.
    --out <directory>  Output directory. Defaults to dist/.

FMT:
    Formats authored html! markup under src/ and a configured external app
    directory, or the explicit Rust files/directories supplied. Preserves
    expressions, strings, comments and attribute order. Run cargo fmt for
    ordinary Rust; script/style bodies keep their authored formatting.
    --check           Report differences without writing; fail if any differ.

RESTART, STOP, STATUS:
    Apply an edit to the running development server. Restart builds while
    the old server stays up, so a compile error costs nothing, then stops it
    gracefully, starts a detached server with its output in
    .rahti/dev-server.log, and prints the URL once it answers, with how long
    the compile, link, stop and boot took.

    Status says whether the server is running the current source, which routes
    loaded under this boot with their browser errors, how jobs are doing, and
    the type errors `tsc -p jsconfig.json` finds in the templates' scripts and
    in public/js, each on the file, line and column it was written at. It exits
    non-zero unless the server is up and current and the scripts type-check.
    Restart runs the same script check once the server is up, and fails on a
    type error, listing every one. Without TypeScript installed the check
    fails and says how to install it.

    --timeout <seconds>  How long to wait at each step. Defaults to 60.
    --json               Print the status report as JSON.

CLEAN:
    Cargo keeps every configuration of every crate it has compiled and removes
    none, so target/ only grows. Restart ends by removing the build
    directories nothing has written for three days, never one its own build
    used; clean does that on request, in target/ and native/target/. Cargo
    rebuilds whatever a later build misses.

    --dry-run            Measure and report; remove nothing.
    --older-than <days>  Keep what was written in this many days. Defaults to 3.
    --all                Run `cargo clean`: remove target/ whole. The running
                         server keeps running, and the next build is a full one.

GENERATE:
    job <name>         Add a #[job] to src/jobs.rs, declare the module, and
                       start the workers. Types default to String.
    job-store          Keep jobs in the application's database: an adapter, a
                       table and a migration. Needs a project with a database.
    native-routes      Add a route tree for each native package beside the
                       website's: src/app/android/ and src/app/desktop/, each
                       with a root layout of its own. A tree that is already
                       there is left alone. `cargo rahti native init` then
                       opens each package on its tree.

UPGRADE:
    -n, --dry-run      Print what would change, and change nothing.
    -f, --force [path...]
                       Take back scaffolded files you have edited. Bare,
                       it takes the framework's own — src/main.rs,
                       src/lib.rs, build.rs, the docs, the PulsePoint
                       assets — and leaves everything else under src/,
                       which is your application. Name paths to take those too, including
                       an application file. Pair it with --dry-run first:
                       the replaced version is not kept anywhere.
    --db [backend]     Add a database to a project that has none — the same
                       flag `new` takes. Writes the files, records the
                       backend in rahti.config.json, and adds SeaORM to
                       Cargo.toml and DATABASE_URL to .env.
    --ws               Add WebSockets to a project without them, feature and
                       all.
    --mcp              Add MCP tooling to a project without it, including
                       the recorded .mcp.json client configuration.
    --a2a              Add an inbound Agent2Agent starter to the project.

    Rewrites the scaffolded files you have not edited, and leaves the ones
    you have. Which is which is decided by the hashes in rahti.config.json,
    not by guessing. A dry run never asks a question — name the feature to
    preview adding it.

    Cargo.toml and .env are never regenerated, because your dependencies and
    your credentials are yours — but they are amended when a feature needs
    it, by additions only, and never the same one twice.

NATIVE:
    Optional Windows and Android packaging, in a separate tool so that a web
    project never resolves a native dependency:

        cargo install cargo-rahti-native

    Once it is installed, `cargo rahti native init`, `doctor`, `dev`,
    `build` and `icon` are forwarded to it. Run `cargo rahti native --help` for those.

    -h, --help         Print this message.
    -V, --version      Print the version.

An interactive run asks about any feature you did not name. A run with
nowhere to ask — a pipe, a CI job — takes the flags at their word and adds
only what they list.
"
    )
}
