//! `cargo rahti` — create and maintain Rahti projects.
//!
//! Cargo turns `cargo rahti <args>` into `cargo-rahti rahti <args>`, so the
//! first argument is the subcommand's own name and is skipped. Running the
//! binary directly works too, which is what the tests do.
//!
//! Each command reads its own arguments and reports unsupported options.

mod agent;
mod baseline;
mod changes;
mod check;
mod clean;
mod database;
mod dev_server;
mod fmt;
mod generate;
mod native;
mod new;
mod prompt;
mod shell;
mod static_build;
mod templates;
mod upgrade;
mod visit;
mod watch;
mod wiring;

use std::process::ExitCode;

/// Written into `createdWith` by `new` and into `upgradedWith` by `upgrade`, so
/// a project records the version that made it and the one it was brought to.
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // `cargo rahti new app` arrives as `["rahti", "new", "app"]`; running the
    // binary directly gives `["new", "app"]`. Both are supported.
    let args: Vec<String> = args.into_iter().skip_while(|a| a == "rahti").collect();
    let args = shell::as_typed(args, shell::git_bash_root().as_deref(), shell::has_drive);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    let command = args
        .split_first()
        .and_then(|(name, rest)| Some((command(name)?, rest)));
    match command {
        // One answer to `--help` for every command: its part of the usage
        // text. `native` forwards its own, and `generate` lists what it
        // writes.
        Some((_, rest))
            if matches!(rest.first(), Some(&("--help" | "-h")))
                && !matches!(args[0], "native" | "generate") =>
        {
            print!("{}", help_for(args[0]));
            ExitCode::SUCCESS
        }
        Some((run, rest)) => run(rest),
        None => other(&args),
    }
}

/// What the usage text says about one command: its lines under `USAGE:`,
/// then the section that describes it.
fn help_for(command: &str) -> String {
    let usage = usage();
    let mut out = String::new();
    let line = format!("    cargo rahti {command}");
    for written in usage.lines() {
        if written == line || written.starts_with(&format!("{line} ")) {
            out.push_str(written.trim_start());
            out.push('\n');
        }
    }
    // A section's title names the commands it describes: `RESTART, STOP,
    // STATUS:`.
    let titled = |title: &str| {
        title
            .trim_end_matches(':')
            .split(", ")
            .any(|name| name.eq_ignore_ascii_case(command))
    };
    let mut lines = usage.lines().skip_while(|written| {
        !(written.ends_with(':') && !written.starts_with(' ') && titled(written))
    });
    if lines.next().is_some() {
        out.push('\n');
        for written in lines.take_while(|written| written.starts_with(' ') || written.is_empty()) {
            out.push_str(written.strip_prefix("    ").unwrap_or(written));
            out.push('\n');
        }
    }
    format!("{}\n", out.trim_end())
}

/// A command: its arguments in, what the process exits with out.
type Command = fn(&[&str]) -> ExitCode;

/// Every command `cargo rahti` runs, by the name it is called with. `main`
/// runs a command from this table and from nowhere else, and a test holds
/// the usage text to it: a command added here is listed there. A name that
/// starts `__` is one the tool calls on itself, and is not listed.
const COMMANDS: &[(&str, Command)] = &[
    ("new", |args| finish(new::run(args))),
    ("build", |args| finish(static_build::run(args))),
    ("upgrade", |args| finish(upgrade::run(args))),
    // Handed to `cargo-rahti-native`, which is a separate install: what the
    // helper exited with is what this exits with.
    ("native", native::run),
    ("fmt", |args| finish(fmt::run(args))),
    ("dev", |args| finish(dev_server::run_dev(args))),
    ("restart", |args| finish(dev_server::run_restart(args))),
    ("stop", |args| finish(dev_server::run_stop(args))),
    ("status", |args| finish(dev_server::run_status(args))),
    ("check", |args| finish(check::run(args))),
    ("stress", |args| finish(visit::probe::run("stress", args))),
    ("profile", |args| finish(visit::probe::run("profile", args))),
    ("test", |args| finish(visit::probe::run("test", args))),
    ("context", |args| finish(agent::query("context", args))),
    ("inspect", |args| finish(agent::query("inspect", args))),
    ("db", |args| finish(database::run(args))),
    ("capabilities", |args| {
        finish(agent::query("capabilities", args))
    }),
    ("budget", |args| finish(agent::query("budget", args))),
    ("task", |args| finish(agent::query("task", args))),
    ("impact", |args| finish(agent::query("impact", args))),
    ("verification", |args| {
        finish(agent::query("verification", args))
    }),
    ("security", |args| finish(agent::query("security", args))),
    ("diagnose", |args| finish(agent::query("diagnose", args))),
    ("docs", |args| finish(docs(args))),
    ("explain", |args| finish(explain(args))),
    ("clean", |args| finish(clean::run(args))),
    ("generate", |args| finish(generate::run(args))),
    ("__launch", |_| finish(dev_server::run_launch())),
];

fn command(name: &str) -> Option<Command> {
    COMMANDS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, run)| *run)
}

fn finish(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// `cargo rahti docs [words...] [--in <document>] [--json]` — one section of
/// the convention documents, by heading or by search; with no words, every
/// document's headings.
fn docs(args: &[&str]) -> Result<(), String> {
    use rahti_build::conventions::{Request, describe, lookup, read};

    let mut words = Vec::new();
    let mut document = None;
    let mut json = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--json" => json = true,
            "--in" => {
                document = Some(*args.next().ok_or("`--in` takes a document name")?);
            }
            flag if flag.starts_with('-') => return Err(format!("unknown option `{flag}`")),
            word => words.push(word),
        }
    }
    let root = dev_server::project_root()?;
    let sections = read(&root)?;
    let asked = words.join(" ");
    // The words are tried as a heading first, then as a search.
    let by_topic = lookup(
        &sections,
        &Request {
            document,
            topic: Some(&asked),
            query: None,
        },
    );
    let answer = if by_topic["found"] == true || asked.is_empty() {
        by_topic
    } else {
        lookup(
            &sections,
            &Request {
                document,
                topic: None,
                query: Some(&asked),
            },
        )
    };
    if json {
        println!("{answer}");
    } else {
        print!("{}", describe(&answer));
    }
    // An answer that names where to look is an answer. Only a document that
    // does not exist is a mistake in the command.
    if answer["found"] == true || answer["documents"].is_null() {
        Ok(())
    } else {
        Err("there is no such document; `--in` takes one of those".to_string())
    }
}

/// `cargo rahti explain <CODE> [--json]` — what a `RAHTI_…` code means, a
/// wrong form beside the right one, and the section that teaches it; with no
/// code, every code there is.
fn explain(args: &[&str]) -> Result<(), String> {
    use rahti_build::explain::{describe, entry, list, lookup};

    let mut code = None;
    let mut json = false;
    for arg in args {
        match *arg {
            "--json" => json = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option `{flag}`")),
            word if code.is_none() => code = Some(word),
            word => {
                return Err(format!(
                    "`explain` takes one code, and `{word}` is a second"
                ));
            }
        }
    }
    let Some(code) = code else {
        if json {
            println!(
                "{}",
                serde_json::json!({ "codes": rahti_build::explain::codes() })
            );
        } else {
            print!("{}", list());
            println!("\nRun `cargo rahti explain <CODE>` for one of them.");
        }
        return Ok(());
    };
    if json {
        let answer = lookup(code);
        println!("{answer}");
        return if answer["found"] == true {
            Ok(())
        } else {
            Err(format!("`{code}` is not a code Rahti emits"))
        };
    }
    match entry(code) {
        Some(entry) => {
            print!("{}", describe(entry));
            Ok(())
        }
        None => Err(format!(
            "`{code}` is not a code Rahti emits. Run `cargo rahti explain` for the list; a \
             refusal names its code as `rahti[RAHTI_…]`."
        )),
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
            eprintln!("error: {}", unknown(other));
            ExitCode::FAILURE
        }
    }
}

/// One line for a command there is none of: what was probably meant. The
/// whole help would bury it.
fn unknown(asked: &str) -> String {
    let asked = asked.to_lowercase();
    let usage = usage();
    let commands = COMMANDS
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !name.starts_with("__"));
    let close = |name: &str| distance(&asked, name) <= 1 + name.len() / 4;
    let mut meant: Vec<String> = Vec::new();
    let mut alike: Vec<String> = Vec::new();
    // `history` is a word of `context` and of `db`, not a command of its own.
    for line in usage.lines() {
        let Some(line) = line.strip_prefix("    cargo rahti ") else {
            continue;
        };
        let mut words = line.split([' ', '|', '[', ']']);
        let Some(command) = words.next().filter(|name| *name != asked) else {
            continue;
        };
        if !COMMANDS.iter().any(|(name, _)| *name == command) {
            continue;
        }
        for word in words.filter(|word| word.len() > 3) {
            if word == asked {
                meant.push(format!("{command} {asked}"));
            } else if word.chars().all(|c| c.is_ascii_lowercase()) && close(word) {
                alike.push(format!("{command} {word}"));
            }
        }
    }
    if meant.is_empty() {
        let mut near: Vec<(usize, &str)> = commands
            .map(|name| (distance(&asked, name), name))
            .filter(|(_, name)| close(name) || (asked.len() > 2 && name.starts_with(&asked)))
            .collect();
        near.sort();
        meant.extend(near.into_iter().take(2).map(|(_, name)| name.to_string()));
    }
    if meant.is_empty() {
        alike.dedup();
        meant.extend(alike.into_iter().take(2));
    }
    meant.dedup();
    let help = "Run `cargo rahti --help` for every command";
    if meant.is_empty() {
        return format!("`{asked}` is not a cargo-rahti command. {help}.");
    }
    let meant: Vec<_> = meant.iter().map(|name| format!("`{name}`")).collect();
    format!(
        "`{asked}` is not a cargo-rahti command. Did you mean {}? {help}, or \
         `cargo rahti <command> --help` for one.",
        meant.join(" or ")
    )
}

/// How many letters have to change to turn one word into the other.
fn distance(from: &str, to: &str) -> usize {
    let to: Vec<char> = to.chars().collect();
    let mut row: Vec<usize> = (0..=to.len()).collect();
    for (i, a) in from.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, b) in to.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1)
                .min(row[j] + 1)
                .min(corner + usize::from(a != *b));
            corner = above;
        }
    }
    row[to.len()]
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
    cargo rahti dev [--timeout <seconds>]
    cargo rahti restart [--build] [--timeout <seconds>]
    cargo rahti stop [--timeout <seconds>]
    cargo rahti status [--json] [--revoke-session] [--visit [path...] [--screenshot [--full-page]] [--viewport <WxH>] [--browser-session [--wait <seconds>] | --sign-in <path> <rpc> <json>...]]
    cargo rahti check [--test <name-filter>] [--json]
    cargo rahti stress <rpc|socket> <name> [--share] [--repro] [--server] [--path /] [--args <json>] [--clients N] [--count N] [--frame <json>] [--replies N] [--expect <json>] [--trace] [--timeout-ms N]
    cargo rahti profile <path> [--db-delay <ms>] [--browser-session | --sign-in <path> <rpc> <json>...] [--share] [--repro] [--trace] [--server] [--steps <json>] [--cycles N] [--timeout-ms N]
    cargo rahti test --journeys <file.json> [--trace] [--share] [--repro] [--minimize]
    cargo rahti context <path> | exercise | history [--full] [--project <dir>] [--json]
    cargo rahti inspect <file|component|rpc|socket|job|table> <name> [--project <dir>] [--json]
    cargo rahti db verify | contention | snapshot | compare | history [--json]
    cargo rahti db verify postgres [--json]
    cargo rahti db compare-plans <postgres|mysql> <before.json> <after.json> [--json]
    cargo rahti db plan <postgres|mysql> [--json]
    cargo rahti db explain <table> <column>... [--json]
    cargo rahti capabilities [--project <dir>] [--json]
    cargo rahti task <keywords...> [--full] [--project <dir>] [--json]
    cargo rahti budget <pattern> <mode> <metric=maximum>... [--project <dir>] [--json]
    cargo rahti impact <project-relative-file> [--full] [--project <dir>] [--json]
    cargo rahti verification [--full] [--project <dir>] [--json]
    cargo rahti security [table] [--full] [--project <dir>] [--json]
    cargo rahti diagnose [--full] [--project <dir>] [--json]
    cargo rahti docs [words...] [--in <document>] [--json]
    cargo rahti explain [code] [--json]
    cargo rahti clean [--dry-run] [--older-than <days>] [--all]
    cargo rahti generate page <route> [--rpc <name>]
    cargo rahti generate component <Name> [--field]
    cargo rahti generate job <name> [--params name:Type,...]
    cargo rahti generate table <name> <field:type[:nullable][:unique]>...
    cargo rahti generate data <table> <file.json> --key <column> [--set <column>=<value>]... [--skip <name,...>] [--link <key>=<table>.<column>]... [--lines <key,...>] [--exact]
    cargo rahti generate db-probe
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
    The one formatting command: rustfmt for Rust, then authored html! markup,
    over the project or the explicit Rust files/directories supplied.
    Markup formatting preserves expressions, strings, comments and attribute
    order; script/style bodies keep their authored formatting.
    --check           Report differences without writing; fail if any differ.

DEV:
    Run the development server and apply every edit to it: what `cargo dev`
    runs. It watches the source of every package in the workspace, the
    configuration, `.env` and the translation catalogs. An edit inside a
    template is applied to the running server at once and compiled
    afterwards. Any other edit is built while the running server stays up,
    so the page keeps working through the build and through a compile error,
    which the page shows over itself; then the server is stopped gracefully,
    the new one started, and the page reloads. The server writes to this
    terminal, and Ctrl+C stops it.

    --timeout <seconds>  How long to wait at each step. Defaults to 60.

RESTART, STOP, STATUS:
    Apply an edit to the running development server. When every edit since
    that server was compiled is inside a template, restart applies them to
    it and compiles them, and the server is not replaced. Otherwise it
    builds while the old server stays up, so a compile error costs nothing,
    then stops it gracefully, starts a detached server with its output in
    .rahti/dev-server.log, and prints the URL once it answers, with how long
    the compile, link, stop and boot took. While `cargo rahti dev` is
    running, restart waits for it to apply the edit and reports the result.

    Status says whether the server is running the current source, which routes
    loaded under this boot with their browser errors, how jobs are doing, and
    the type errors `tsc -p jsconfig.json` finds in the templates' scripts and
    in public/js, each on the file, line and column it was written at. It
    exits 0 exactly when nothing failed, and 1 otherwise: a failure is no
    server, source that does not compile, a server running older source, a
    script type error, an error a loaded page reported under this boot, a
    route that reported one before the restart and has not been loaded
    since, a backend error the server recorded under this boot, or a failed
    job store. Its `Result:`
    line says which. A `note[…]` (a page that was hidden while it was tested,
    a large build output) is said with its next step and never changes the
    exit code.
    Restart runs the same script check once the server is up, and fails on a
    type error, listing every one. Without TypeScript installed the check
    fails and says how to install it.

    --build              Restart: build and replace the server whatever was
                         edited.
    --timeout <seconds>  How long to wait at each step. Defaults to 60.
    --json               Print the status report as JSON, with `ok`,
                         `failures` and `notes`.
    --visit [path...]    Status: first open pages in a headless Chrome or
                         Edge that is shown, then report. Without paths,
                         every page route nothing loaded (a route with a
                         parameter needs a path) and every route whose last
                         load had no animation frame. A named path that
                         redirects or answers with an error status fails.
    --sign-in <path> <rpc> <json>
                         Status --visit: sign in first by calling <rpc> on
                         the page at <path> with a seeded test account's
                         JSON values. Local servers only; the values are
                         never printed or stored.
    --browser-session    Status --visit: reuse an approved local dev browser
                         session, or prompt the user's open dev tab to share
                         their current signed-in session (15 min in-memory
                         grant, no credentials pasted or logged). Local only.
    --wait <seconds>     Status --visit --browser-session: how long to wait
                         for approval (0..=300, default 60; 0 requests and
                         returns the approval URL immediately).
    --revoke-session     Status: revoke any active or pending browser session
                         grant on the running development server.
    --screenshot         Status --visit: save a PNG screenshot under
                         .rahti/screenshots/ for each page that paints
                         (skipped for redirected or failed pages).
    --full-page          Status --visit --screenshot: capture the full
                         scrollable page height.
    --viewport <WxH>     Status --visit: set the headless browser viewport,
                         e.g. 1280x800 or 390x844.

CHECK:
    One verdict on the source as it stands. Runs, in order: the formatting
    check (`cargo rahti fmt --check`), `cargo check` over every target, where
    a warning fails, `cargo test`, the script type-check, the search for a
    script function written in more than one template, and what the pages
    of a running development server reported. Prints one line per check,
    then every problem as file:line:column with a code and the next step to
    take, and exits non-zero when anything failed. Tests are skipped when
    the build has errors; the server check is skipped when no server is
    running. A server that runs older source is a note, which fails
    nothing: run `cargo rahti restart` next, and `cargo rahti status` to
    judge the server.

    --test <name-filter> Run tests matching a Rust test name substring.
                         A focused pass requires at least one passing test.
    --json               Print the report as JSON: `ok`, `steps`, and
                         `problems`, each with `step`, `severity`, `file`,
                         `line`, `column`, `code`, `message` and `next`.

STRESS, PROFILE, TEST:
    Run against a current local dev server with disposable test data. Actions
    and calls have real side effects. A fresh browser runs each case.
    Stress defaults to one client, one call or frame and one reply per frame.
    Socket runs need --frame. --expect compares every reply to one JSON value.
    --trace reports per-client progress and timing without bodies.
    Profile samples heap and DOM after GC before and after each cycle and
    records PulsePoint render statistics. Steps are an array of click actions
    and selector/text assertions. Journeys are an array of path/steps objects.
    --db-delay makes each trip to the database take that much longer while
    the profile runs, up to 1000 ms, as one across a network does, and
    reports the trips each request made and how many waited in a row.
    --sign-in and --browser-session reach a private page, as they do for
    status --visit.
    Results are JSON. A failed assertion or timeout exits nonzero.

TASK:
    Rank up to eight route contexts by exact words in paths and symbols.
    Use route, table, component or RPC names. No application code runs.

BUDGET:
    Compare the latest measurements for document, navigation or rpc:<name>.
    Page metrics are lastMs, medianMs and lastBytes. Database sample metrics
    are queries, failures, duplicateReads, maxDistinctReads, sumMs, slowestMs,
    elapsedMs and returnedRows. Missing metrics and excesses fail the check.

CAPABILITIES:
    Report supported queries, tool version and manifest compatibility.
    Works before cargo check. Check the connected MCP server separately.

IMPACT:
    Give an indexed source file with forward slashes, relative to the project.
    Follow candidate dependencies to routes, jobs and test filters. Indirect
    calls may be missed. Run cargo check first to update the manifest.

SECURITY:
    Read static authentication declarations and database source locations.
    Supply an exact table name to narrow the report. Review the unknowns
    before making changes. This command does not verify access or run tests.

VERIFICATION:
    List route patterns, test references, callable guards, performance
    evidence and pages without a current observed paint. This only reads
    evidence. Choose safe concrete URLs before running status --visit.

CONTEXT, INSPECT, DIAGNOSE:
    Read the last cargo check manifest. Context joins one URL to its layouts,
    components, script bindings, contracts and browser evidence. Inspect
    returns every declaration matching the name. Diagnose reports contract
    gaps and runtime coverage. These and task, impact, verification and
    security start with the three findings most worth a look, each with its
    file, line and next step, then a summary.

    --full             The whole report as JSON: every call, contract, query
                       candidate and visit. inspect <kind> always prints it.
    --json             Print JSON on one line.
    --project <dir>    Query another project without changing directories.

DOCS:
    Prints one section of docs/conventions/ instead of a whole document. The
    search prefers exact headings, then known symptoms and codes such as
    page response time, pp-for and 429, then partial headings and text.
    Examples: `cargo rahti docs typed scripts`, `cargo rahti docs how do I
    wrap an input`. A word is found in its other forms (wrap, wrapping) and
    by words used for the same thing (props, bindings, attributes). With no
    words it lists every document's headings. The output starts with the
    file and line of the section, and ends with its subsections and the
    other headings that matched. When no section holds every word, the five
    nearest are listed with their file and line, and none is printed.

    --in <document>      Search one document: `--in pulsepoint`.
    --json               Print the answer as JSON.

EXPLAIN:
    A refusal from html!, #[rpc], #[component], #[job] or #[socket] names its
    code as `rahti[RAHTI_…]` and ends with `run: cargo rahti explain <CODE>`.
    This prints what the code means, a wrong form beside the right one, and
    the section of docs/conventions/ that teaches the rule. With no code it
    lists every code.

    --json               Print the entry as JSON: `code`, `meaning`, `wrong`,
                         `right`, `document`, `section` and `docs`.

CLEAN:
    Cargo keeps every configuration of every crate it has compiled and removes
    none, so target/ only grows. Restart ends by removing the build
    directories of dependency versions Cargo.lock no longer names, which an
    upgrade leaves behind, and those nothing has written for three days,
    never one its own build used; clean does that on request, in target/ and
    native/target/, and says what it removed and how much. Cargo rebuilds
    whatever a later build misses. Past `buildOutput.warnAtGiB` in
    rahti.config.json (5 by default) restart and status add a note.

    --dry-run            Say what would be removed and how much; remove
                         nothing.
    --older-than <days>  Keep what was written in this many days. Defaults to 3.
    --all                Run `cargo clean`: remove target/ whole. The running
                         server keeps running, and the next build is a full one.

DB:
    compare-plans compares two saved plans from the same engine.
    plan reads a JSON execution plan from standard input without connecting.
    verify and explain run the application migrations on a fresh SQLite test file.
    explain plans an equality lookup with bound placeholders. contention exercises
    a test pool and concurrent writers. snapshot saves current development
    measurements, compare checks the last snapshot, history reads saved reports.

GENERATE:
    page <route> [--rpc <name>]
                       Add src/app/<route>/page.rs. With --rpc, the page has
                       a form that calls that #[rpc], declared in the same
                       file. Writes src/tests/<route>.rs too: the page
                       renders, the rpc answers and refuses a bad payload.
                       What it writes compiles, type-checks and passes.
                       `(group)` and one `[name]` segment are accepted.
    component <Name> [--field]
                       Add src/components/<name>.rs: a #[component] with
                       typed props and children. With --field, one that
                       wraps a native input with its label and error, takes
                       the caller's value and error as {{…}} props, and hands
                       a change back through on_change. Write markup or a
                       script function once: the second place it is needed
                       is where it becomes a component.
    job <name>         Add a #[job] to src/jobs.rs, declare the module, and
                       start the workers. Types default to String.
    table <name> <field:type[:nullable][:unique]>...
                       Generate an entity, create migration and round-trip test.
                       Types: string, text, i32, i64, bool, f64. id is automatic.
    data <table> <file.json> --key <column> [--set <column>=<value>]...
         [--skip <name,...>] [--link <key>=<table>.<column>]... [--lines <key,...>] [--exact]
                       Load a JSON array of rows with a migration: checked
                       here, refused whole if a key is taken, reversible.
                       --link fills a linked table from the same file.
    db-probe           Install isolated SQLite verification and planning tests.
    job-store          Keep jobs in the application's database: an adapter, a
                       table and a migration. Needs a project with a database.
    session-store      Record each session as a row, so a session can be
                       revoked: an adapter, a table and a migration. Needs a
                       project with a database.
    native-routes      Add a route tree for each native package beside the
                       website's: src/native/android/ and src/native/desktop/,
                       mounted at /_native/android and /_native/desktop with a
                       root layout of its own. A tree that is already there is
                       left alone. `cargo rahti native init` then opens each
                       package on its tree.

UPGRADE:
    --dry-run          Print what would change, and change nothing.
    --force [path...]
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

    Ends with the changes to act on between the project's version and this
    one: each release that changed what a construct means, the file:line of
    every use in the project, what to write, and the section that teaches it.

NATIVE:
    Optional Windows and Android packaging, in a separate tool so that a web
    project never resolves a native dependency:

        cargo install cargo-rahti-native

    Once it is installed, every `cargo rahti native` command is forwarded to
    it. Run `cargo rahti native --help` for those. One of another release
    line than this tool is refused, with the command that replaces it.

    -h, --help         Print this message.
    -V, --version      Print the version.

An interactive run asks about any feature you did not name. A run with
nowhere to ask — a pipe, a CI job — takes the flags at their word and adds
only what they list.
"
    )
}

#[cfg(test)]
#[path = "tests/usage.rs"]
mod tests;
