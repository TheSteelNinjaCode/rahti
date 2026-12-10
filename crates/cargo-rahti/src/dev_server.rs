//! `cargo rahti restart`, `stop` and `status`.
//!
//! The apply step of working on a Rahti project. A coding agent cannot press
//! Ctrl+C and cannot see a terminal it did not open, and nothing it edits is
//! real until the running server is replaced, so this does the whole of that
//! and answers with one line it can act on.
//!
//! Order is what makes a failed edit safe: the project is built while the old
//! server still runs, so a compile error costs nothing and is reported as
//! "still running old code", and the server is down only for as long as one
//! process takes to stop and the next to boot.
//!
//! Windows refuses to overwrite a running executable, so the server never
//! runs the file cargo writes. Each start copies the built binary to
//! `.rahti/dev-server/` and runs the copy, which leaves `target/` free for
//! the next build — this command's, or a plain `cargo build` beside it. A
//! server started some other way still holds cargo's file, and for that one
//! start the library is built first and the server stopped before the
//! executable is linked.
//!
//! One build answers every question. Whether the source compiles is read from
//! the build's own diagnostics, never from a second `cargo check`: a check
//! keeps artifacts of its own, and filling them costs a full pass over every
//! dependency.
//!
//! Another program can hold a file the linker writes: an editor's language
//! server loads the compiled macro library, and Windows will not replace a
//! loaded file. Stopping the server releases nothing then, so that failure is
//! reported as what it is — the file, the process holding it, and the fix —
//! and a running server is left running.
//!
//! The new server has to outlive this command, and the shell that ran it.
//! On Windows an agent's tool runs each command inside a job object that kills
//! everything in it when the tool's process tree ends, so the server is
//! created through WMI, which puts it in no job.

use rahti_build::build_output;
use rahti_build::dev_server::{self, SERVER_LOG_PATH, ServerInfo};
use rahti_build::script_check;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const DEFAULT_TIMEOUT_SECS: u64 = 60;
const LAUNCH_SPEC: &str = ".rahti/dev-launch.json";
const LAUNCHED_PID: &str = ".rahti/dev-launch.pid";
/// Where the running server's own copy of the binary lives.
const STAGED_DIR: &str = ".rahti/dev-server";
/// The pid of the server started from that copy.
const STAGED_PID: &str = ".rahti/dev-server/pid";
const POLL: Duration = Duration::from_millis(100);

/// How often a restart looks at what the server itself wrote: its
/// announcement appearing when it is ready, and going when it has stopped.
/// Reading a small file costs nothing, so this is short.
const SERVER_POLL: Duration = Duration::from_millis(25);

/// How often a restart asks the operating system whether a process is still
/// there. On Windows that is a `tasklist` run of a third of a second, so it is
/// the fallback for a server that died without saying so, not the signal.
const PROCESS_POLL: Duration = Duration::from_millis(500);

pub(crate) fn say(message: &str) {
    println!("[rahti] {message}");
}

pub(crate) fn project_root() -> Result<PathBuf, String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    if root.join("rahti.config.json").is_file() {
        return Ok(root);
    }
    Err(format!(
        "{} is not a Rahti project: rahti.config.json is missing. Run this from the \
         project root.",
        root.display()
    ))
}

fn timeout_from(args: &[&str]) -> Result<Duration, String> {
    let mut seconds = DEFAULT_TIMEOUT_SECS;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--timeout" => {
                seconds = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .ok_or("`--timeout` takes a number of seconds")?;
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    Ok(Duration::from_secs(seconds))
}

pub fn run_restart(args: &[&str]) -> Result<(), String> {
    let timeout = timeout_from(args)?;
    let root = project_root()?;
    let running = running_server(&root);
    let began = Instant::now();
    let mut phases = Phases::default();
    // The build variants cargo reports using, which the sweep below keeps.
    let mut live = HashSet::new();
    let old_code = |info: &ServerInfo| {
        format!(
            "the source does not compile. {} is still running the old code.",
            info.url
        )
    };

    let project = Project::read(&root);
    let built = match &running {
        Some(info) => {
            // The server holds cargo's executable, which the linker could not
            // replace. The library is everything an edit changes, so building
            // that proves the source compiles and leaves only the link.
            let target = if holds_cargo_binary(&root, info.pid) && project.library {
                Target::Library
            } else {
                Target::Server
            };
            say("Building while the running server stays up.");
            match build(&root, &project, target, &mut phases, &mut live)? {
                Built::Executable(executable) => Some(executable),
                Built::Library => None,
                // Held by something other than the server: stopping the
                // server would release nothing and leave nothing running.
                Built::Locked(file) if !held_by(&file, info.pid) => {
                    return Err(format!(
                        "{} {} is still running the old code.",
                        locked_advice(&file),
                        info.url
                    ));
                }
                // The source compiled and the link did not: the server holds
                // a file the linker writes, which only stopping it releases.
                Built::Locked(_) | Built::LinkFailed => None,
                Built::Failed => return Err(old_code(info)),
            }
        }
        None => None,
    };

    if let Some(info) = &running {
        let stop = Instant::now();
        stop_server(&root, info, timeout)?;
        phases.stop = Some(stop.elapsed());
    }
    let built = match built {
        Some(executable) => executable,
        None => {
            say("Building.");
            match build(&root, &project, Target::Server, &mut phases, &mut live)? {
                Built::Executable(executable) => executable,
                Built::Locked(file) => {
                    return Err(format!(
                        "{} No server is running now.",
                        locked_advice(&file)
                    ));
                }
                Built::Failed | Built::LinkFailed | Built::Library => {
                    return Err("the build failed, and no server is running now.".to_string());
                }
            }
        }
    };

    let boot = Instant::now();
    let executable = stage(&root, &built)?;
    let previous = dev_server::read_info(&root).map(|info| info.boot);
    let info = start(&root, &executable, previous.as_deref(), timeout)?;
    let _ = fs::write(root.join(STAGED_PID), info.pid.to_string());
    phases.boot = Some(boot.elapsed());

    say(&format!(
        "Ready at {} (pid {}, boot {}, output in {SERVER_LOG_PATH})",
        info.url, info.pid, info.boot
    ));
    say(&format!("Took {}", phases.describe(began.elapsed())));
    // Stale means untouched for days, so measuring a build directory of many
    // gigabytes on every restart buys nothing: once an hour finds the same.
    // A lock file written since is an upgrade: the versions it replaced are
    // swept now, not an hour from now.
    let last = build_output::report(&root);
    let swept = if swept_recently(&last, now_ms()) && !lock_written_since(&root, &last) {
        print!("[rahti] {}", describe_build_output(&last));
        last
    } else {
        let swept = build_output::sweep(&root, build_output::KEEP, &live, true);
        say(&describe_sweep(&swept));
        swept
    };
    if let Some(note) = build_output::note(&swept, build_output::warn_bytes(&root)) {
        print!("{}", describe_note(&note));
    }

    // The Rust side is applied whatever this finds: a type error in a script
    // does not stop the server serving it, in `public/js` or in a template.
    // It still fails the command, because an agent reads the exit code.
    let scripts = script_check::run(&root);
    print!("{}", describe_scripts(&scripts));
    if scripts["status"] == "failed" {
        return Err(format!(
            "{} is running the current source, but its scripts have {} type error(s), \
             listed above. Fix them: one in a `.rs` file is in that template's `<script>` \
             and needs `cargo rahti restart`; one in public/js is served live, so \
             `cargo rahti status` checks again without a restart.",
            info.url, scripts["errorCount"]
        ));
    }
    say(&format!(
        "Next: load {}<route> for each affected route, exercise the change, then run \
         `cargo rahti status`.",
        info.url
    ));
    Ok(())
}

pub fn run_stop(args: &[&str]) -> Result<(), String> {
    let timeout = timeout_from(args)?;
    let root = project_root()?;
    match running_server(&root) {
        Some(info) => stop_server(&root, &info, timeout),
        None => {
            say("No development server is running.");
            Ok(())
        }
    }
}

/// Exits `0` exactly when nothing failed, so a script can branch on it
/// without reading the words: the report's `ok`, which
/// `rahti_build::dev_server::judge` decides. A failure is no server, a server
/// running older source, a script type error, an error a loaded page
/// reported, a route that reported one before the last restart and has not
/// been loaded since, or a failed job store, and exits `1`. A note — a large
/// build output, a page that was not painted, the pages nothing loaded —
/// never changes the code.
pub fn run_status(args: &[&str]) -> Result<(), String> {
    let root = project_root()?;
    let json_output = match args {
        [] => false,
        ["--json"] => true,
        [other, ..] => return Err(format!("unknown option `{other}`")),
    };

    let report = status_report(&root);
    if json_output {
        println!("{report}");
    } else {
        print!("{}", describe(&report));
    }
    match exit_code(&report) {
        0 => Ok(()),
        code => {
            // The report is the message; `finish` would add an `error:` line.
            use std::io::Write;
            let _ = std::io::stdout().flush();
            std::process::exit(code)
        }
    }
}

/// Everything `status` prints, as the one report its text, its JSON and its
/// exit code are all read from.
pub(crate) fn status_report(root: &Path) -> Value {
    // Always checked, never read back from the last record: what the check
    // writes for a template depends on this tool as well as on the source,
    // so a record no file is newer than can still be wrong. A check whose
    // inputs match the last pass does not run the compiler again.
    script_check::run(root);
    let mut report = dev_server::status(root);
    report["mcpMissing"] = json!(missing_mcp_commands(root));
    report
}

/// What `status` exits with: `0` when the report is `ok`, `1` otherwise, and
/// nothing else.
pub(crate) fn exit_code(report: &Value) -> i32 {
    if report["ok"] == true { 0 } else { 1 }
}

/// Whether `Cargo.lock` was written after `report`, the last recorded sweep,
/// was measured.
pub(crate) fn lock_written_since(root: &Path, report: &Value) -> bool {
    let measured = report["measuredAtMs"].as_u64().unwrap_or(0);
    fs::metadata(root.join("Cargo.lock"))
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .is_some_and(|modified| modified.as_millis() as u64 > measured)
}

/// How long a sweep's measurement stands before a restart takes another.
const SWEEP_EVERY_MS: u64 = 60 * 60 * 1000;

/// Whether `report`, the last recorded sweep, is recent enough to stand.
pub(crate) fn swept_recently(report: &Value, now_ms: u64) -> bool {
    report["status"] == "measured"
        && report["measuredAtMs"]
            .as_u64()
            .is_some_and(|at| now_ms.saturating_sub(at) < SWEEP_EVERY_MS)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

/// The report as an agent or a person reads it in a terminal.
pub(crate) fn describe(report: &Value) -> String {
    let mut out = String::new();
    let line = |out: &mut String, text: String| {
        out.push_str(&text);
        out.push('\n');
    };

    if report["running"] != true {
        line(&mut out, "Server: not running".to_string());
        out.push_str(&describe_scripts(&report["scripts"]));
        out.push_str(&describe_build_output(&report["buildOutput"]));
        mcp_line(&mut out, report);
        out.push_str(&describe_verdict(report));
        line(&mut out, format!("Next: {}", text(report, "next")));
        return out;
    }

    line(
        &mut out,
        format!(
            "Server: running at {} (pid {}, boot {})",
            text(report, "url"),
            report["pid"],
            text(report, "boot")
        ),
    );
    let changed = list(&report["changedFiles"]);
    if changed.is_empty() {
        line(&mut out, "Source: current".to_string());
    } else {
        line(
            &mut out,
            format!("Source: STALE, changed since boot: {}", changed.join(", ")),
        );
    }

    let browser = &report["browser"];
    let routes = browser["routes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if routes.is_empty() {
        line(
            &mut out,
            "Browser: no page loaded under this boot, so nothing is verified".to_string(),
        );
    } else {
        line(
            &mut out,
            format!(
                "Browser: {} route(s) loaded, {} error(s), {} warning(s)",
                routes
                    .iter()
                    .filter(|route| route["loads"].as_u64().unwrap_or(0) > 0)
                    .count(),
                browser["errors"],
                browser["warnings"]
            ),
        );
        for route in routes {
            line(
                &mut out,
                format!(
                    "  {} loads={} errors={} warnings={}",
                    text(route, "route"),
                    route["loads"],
                    route["errors"],
                    route["warnings"]
                ),
            );
        }
        for problem in browser["problems"].as_array().into_iter().flatten() {
            out.push_str(&describe_problem(problem));
        }
        let omitted = &browser["omitted"];
        if omitted["errors"].as_u64().unwrap_or(0) + omitted["warnings"].as_u64().unwrap_or(0) > 0 {
            line(
                &mut out,
                format!(
                    "  not listed: {} older error(s), {} older warning(s); see .rahti/dev.log",
                    omitted["errors"], omitted["warnings"]
                ),
            );
        }
    }
    for route in browser["unresolved"].as_array().into_iter().flatten() {
        line(
            &mut out,
            format!(
                "  unresolved {}: reported before the last restart, not loaded since",
                text(route, "route")
            ),
        );
        for problem in route["problems"].as_array().into_iter().flatten() {
            line(
                &mut out,
                format!(
                    "      {}{}: {}{}",
                    text(problem, "level"),
                    times(problem),
                    text(problem, "message"),
                    written_at(problem)
                ),
            );
        }
    }
    for call in browser["native"].as_array().into_iter().flatten() {
        line(
            &mut out,
            format!(
                "  native (simulated){} on {}: {}",
                times(call),
                list(&call["routes"]).join(", "),
                text(call, "message")
            ),
        );
    }

    let jobs = &report["jobs"];
    if jobs.is_object() {
        let store = if jobs["durable"] == true {
            "stored"
        } else {
            "in memory"
        };
        let mut summary = format!(
            "Jobs: {} handler(s), {store}, {} succeeded, {} failed",
            jobs["handlers"].as_array().map_or(0, Vec::len),
            jobs["metrics"]["succeeded"],
            jobs["metrics"]["failed"],
        );
        if jobs["stored"].is_object() {
            summary.push_str(&format!(
                ", {} pending, {} running",
                jobs["stored"]["pending"], jobs["stored"]["running"]
            ));
        }
        line(&mut out, summary);
        if !jobs["storeError"].is_null() {
            line(
                &mut out,
                format!("  store error: {}", text(jobs, "storeError")),
            );
        }
        for failure in jobs["recentFailures"].as_array().into_iter().flatten() {
            line(
                &mut out,
                format!(
                    "  {} {} after {} attempt(s): {}",
                    text(failure, "name"),
                    text(failure, "outcome"),
                    failure["attempt"],
                    text(failure, "error")
                ),
            );
        }
    }

    out.push_str(&describe_scripts(&report["scripts"]));
    out.push_str(&describe_build_output(&report["buildOutput"]));
    mcp_line(&mut out, report);
    out.push_str(&describe_verdict(report));
    line(&mut out, format!("Next: {}", text(report, "next")));
    out
}

/// The notes, then the verdict the command exits with: `Result: ok`, or
/// `Result: FAILED` with each failure. A report that carries no verdict
/// gets no line.
pub(crate) fn describe_verdict(report: &Value) -> String {
    let mut out = String::new();
    for note in report["notes"].as_array().into_iter().flatten() {
        out.push_str(&describe_note(note));
    }
    match report["ok"].as_bool() {
        // An `ok` says what it is about: the pages loaded under this boot.
        Some(true) => match &report["browser"]["coverage"] {
            // No load is no evidence, and the verdict must not read as any.
            coverage if coverage.is_object() && coverage["loaded"] == 0 => out.push_str(&format!(
                "Result: ok for the server; none of the {} page route(s) was loaded under \
                     this boot, so no page is verified\n",
                coverage["pages"]
            )),
            coverage if coverage.is_object() => out.push_str(&format!(
                "Result: ok, for the {} of {} page route(s) loaded under this boot\n",
                coverage["loaded"], coverage["pages"]
            )),
            _ => out.push_str("Result: ok\n"),
        },
        Some(false) => {
            let failures: Vec<&str> = report["failures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|failure| failure["message"].as_str())
                .collect();
            out.push_str(&format!("Result: FAILED: {}\n", failures.join("; ")));
        }
        None => {}
    }
    out
}

/// One note: its code, what was seen, and the next step. A note is said and
/// fails nothing.
pub(crate) fn describe_note(note: &Value) -> String {
    format!(
        "note[{}] {}\n    next: {}\n",
        text(note, "code"),
        text(note, "message"),
        text(note, "next")
    )
}

/// One distinct problem pages reported: how often and on which routes, what
/// it said, the Rust line its code was written on, and the frames of its
/// stack that are the application's.
fn describe_problem(problem: &Value) -> String {
    let count = times(problem);
    let mut out = format!(
        "  {}{count} on {}: {}\n",
        text(problem, "level"),
        list(&problem["routes"]).join(", "),
        text(problem, "message")
    );
    let at = written_at(problem);
    if !at.is_empty() {
        out.push_str(&format!("     {at}\n"));
    }
    let callers = list(&problem["calledFrom"]);
    if !callers.is_empty() {
        out.push_str(&format!("     called from {}\n", callers.join(", ")));
    }
    for frame in list(&problem["frames"]) {
        out.push_str(&format!("      {frame}\n"));
    }
    out
}

/// ` ×3` for what was reported more than once.
fn times(counted: &Value) -> String {
    match counted["count"].as_u64() {
        Some(count) if count > 1 => format!(" ×{count}"),
        _ => String::new(),
    }
}

/// ` at src/app/page.rs:12`; empty when the record names no place. Code
/// written in several places, of which nothing says which ran, is
/// ` at one of: a.rs:1, b.rs:2`, and places left out are counted. A report
/// that names a block and no code is ` in the block at src/app/page.rs:9`.
pub(crate) fn written_at(problem: &Value) -> String {
    let places = list(&problem["at"]);
    if places.is_empty() {
        return match problem["blockAt"].as_str() {
            Some(start) => format!(" in the block at {start}"),
            None => String::new(),
        };
    }
    let lead = if problem["atAmbiguous"] == true {
        " at one of: "
    } else {
        " at "
    };
    let more = match problem["atOthers"].as_u64() {
        Some(others) if others > 0 => format!(" and {others} more"),
        _ => String::new(),
    };
    format!("{lead}{}{more}", places.join(", "))
}

/// The `Scripts:` line and one line per type error, each written the way an
/// editor links it: `file:line:column`.
pub(crate) fn describe_scripts(scripts: &Value) -> String {
    let mut out = String::new();
    match scripts["status"].as_str() {
        Some("passed") => {
            out.push_str("Scripts: type-check clean\n");
            out.push_str(&describe_open_values(scripts));
        }
        Some("failed") => {
            out.push_str(&format!(
                "Scripts: {} type error(s)\n",
                scripts["errorCount"]
            ));
            for error in scripts["errors"].as_array().into_iter().flatten() {
                let message = text(error, "message").replace('\n', "\n      ");
                let code = text(error, "code");
                out.push_str(&format!(
                    "  {}:{}:{} {}{}{}\n",
                    text(error, "file"),
                    error["line"],
                    error["column"],
                    code,
                    if code.is_empty() { "" } else { " " },
                    message
                ));
            }
            let listed = scripts["errors"].as_array().map_or(0, Vec::len);
            let total = scripts["errorCount"].as_u64().unwrap_or(0) as usize;
            if total > listed {
                out.push_str(&format!("  … and {} more\n", total - listed));
            }
            out.push_str(&describe_open_values(scripts));
        }
        Some("skipped") => out.push_str(&format!(
            "Scripts: not checked. {}\n",
            text(scripts, "reason")
        )),
        Some("unchecked") => out.push_str("Scripts: not checked yet\n"),
        _ => {}
    }
    if scripts["stale"] == true && scripts["status"] != "unchecked" {
        out.push_str("  (a script changed after this check)\n");
    }
    out
}

/// How much of the scripts' input the check could follow, and each server
/// value it could not: an open one is `any`, and nothing made from it was
/// checked. One line per value, `file:line:column` first as an editor links
/// it, then the `@{…}` and why it is open, which names the `let` to type.
fn describe_open_values(scripts: &Value) -> String {
    let values = &scripts["serverValues"];
    let open = values["open"].as_u64().unwrap_or(0);
    if open == 0 {
        return String::new();
    }
    let mut out = format!(
        "  {} template script(s); server values: {} typed, {open} open (unchecked):\n",
        scripts["templateScripts"], values["typed"]
    );
    for value in values["openValues"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "    {}:{}:{} @{{{}}} is open: {}\n",
            text(value, "file"),
            value["line"],
            value["column"],
            text(value, "expression"),
            text(value, "reason")
        ));
    }
    out
}

/// What a sweep did, in the one line `restart` and `clean` end with: the
/// size now, what was removed and why, and what a sweep that removes would
/// still take.
pub(crate) fn describe_sweep(swept: &Value) -> String {
    if let Some(none) = describe_no_build_dir(swept) {
        return none;
    }
    let bytes = |key: &str| swept[key].as_u64().unwrap_or(0);
    let size = |bytes: u64| build_output::human(bytes);
    let versions = replaced_versions(swept);
    let mut out = format!("Build output: {}", size(bytes("bytes")));

    let replaced = (
        bytes("removedReplacedBytes"),
        bytes("removedReplacedDirectories"),
    );
    let aged = (
        bytes("removedBytes").saturating_sub(replaced.0),
        bytes("removedDirectories").saturating_sub(replaced.1),
    );
    let of_replaced = |(bytes, count): (u64, u64), of: &str| {
        format!(
            "{}{of} in {count} build directories of {versions}",
            size(bytes)
        )
    };
    let of_aged = |(bytes, count): (u64, u64), of: &str, had: &str| {
        format!(
            "{}{of} in {count} build directories nothing {had} written for {} days",
            size(bytes),
            swept["keepDays"]
        )
    };
    match (replaced.1 > 0, aged.1 > 0) {
        (true, true) => out.push_str(&format!(
            " after removing {}: {} and {}",
            size(bytes("removedBytes")),
            of_replaced(replaced, ""),
            of_aged(aged, "", "had")
        )),
        (true, false) => out.push_str(&format!(" after removing {}", of_replaced(replaced, ""))),
        (false, true) => out.push_str(&format!(" after removing {}", of_aged(aged, "", "had"))),
        (false, false) => {}
    }
    if bytes("replacedBytes") > 0 {
        out.push_str(", ");
        out.push_str(&of_replaced(
            (bytes("replacedBytes"), bytes("replacedDirectories")),
            " of it",
        ));
    }
    if bytes("staleBytes") > 0 {
        out.push_str(", ");
        out.push_str(&of_aged(
            (bytes("staleBytes"), bytes("staleDirectories")),
            " of it",
            "has",
        ));
    }
    out.push('.');
    out
}

/// `replaced versions (rahti 0.0.106, serde 1.0.200, and 4 more)`.
fn replaced_versions(swept: &Value) -> String {
    let named = list(&swept["replacedVersions"]);
    if named.is_empty() {
        return "replaced versions".to_string();
    }
    let more =
        (swept["replacedVersionCount"].as_u64().unwrap_or(0) as usize).saturating_sub(named.len());
    let more = if more > 0 {
        format!(", and {more} more")
    } else {
        String::new()
    };
    format!("replaced versions ({}{more})", named.join(", "))
}

/// What a sweep that found no build directory of cargo's says instead of a
/// size: an unmarked `target/` is named, never measured as `0 B`.
pub(crate) fn describe_no_build_dir(swept: &Value) -> Option<String> {
    if !swept["directories"].as_array().is_some_and(Vec::is_empty) {
        return None;
    }
    let unrecognized: Vec<&str> = swept["unrecognized"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Some(if unrecognized.is_empty() {
        "Build output: no cargo build directory here yet.".to_string()
    } else {
        format!(
            "Build output: not measured. {} carries neither CACHEDIR.TAG nor .rustc_info.json, \
             so it is not taken for cargo's and nothing in it is swept. The next `cargo build` \
             writes .rustc_info.json.",
            unrecognized.join(" and ")
        )
    })
}

/// The `Build output:` line of a status report: what the last sweep measured.
pub(crate) fn describe_build_output(output: &Value) -> String {
    match output["status"].as_str() {
        Some("measured") => {
            if let Some(none) = describe_no_build_dir(output) {
                return none + "\n";
            }
            let size = |key: &str| build_output::human(output[key].as_u64().unwrap_or(0));
            let mut out = format!("Build output: {} at the last sweep", size("bytes"));
            if output["removedBytes"].as_u64().unwrap_or(0) > 0 {
                out.push_str(&format!(", which removed {}", size("removedBytes")));
            }
            out.push_str(".\n");
            out
        }
        Some("unmeasured") => "Build output: not measured yet. `cargo rahti restart` measures it \
                               and removes stale build directories.\n"
            .to_string(),
        _ => String::new(),
    }
}

/// An MCP server `.mcp.json` starts but this machine cannot: the client runs
/// the command, it is not found, and the agent sees only a closed connection.
fn mcp_line(out: &mut String, report: &Value) {
    for command in list(&report["mcpMissing"]) {
        let install = if command == "rahti-mcp" {
            format!(
                " Install it with `cargo install rahti-mcp --version {}`.",
                env!("CARGO_PKG_VERSION")
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "MCP: .mcp.json starts `{command}`, which is not installed, so MCP clients \
             cannot connect.{install}\n"
        ));
    }
}

/// The commands `.mcp.json` names that are not on `PATH`.
pub(crate) fn missing_mcp_commands(root: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(root.join(".mcp.json")) else {
        return Vec::new();
    };
    let Ok(config) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut missing = Vec::new();
    for server in config["mcpServers"].as_object().into_iter().flatten() {
        let Some(command) = server.1["command"].as_str() else {
            continue;
        };
        if !installed(command, &path) && !missing.iter().any(|known| known == command) {
            missing.push(command.to_string());
        }
    }
    missing
}

/// Whether `command` resolves the way a client starting it would resolve it:
/// a path as written, otherwise a `PATH` entry, with Windows' executable
/// extensions.
pub(crate) fn installed(command: &str, path: &std::ffi::OsStr) -> bool {
    let named = Path::new(command);
    if named.components().count() > 1 {
        return named.is_file();
    }
    let extensions: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    std::env::split_paths(path).any(|dir| {
        extensions
            .iter()
            .any(|extension| dir.join(format!("{command}{extension}")).is_file())
    })
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn list(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn running_server(root: &Path) -> Option<ServerInfo> {
    let info = dev_server::read_info(root)?;
    dev_server::live_status(&info).map(|_| info)
}

/// Ask for the graceful stop and wait until the address stops answering.
fn stop_server(root: &Path, info: &ServerInfo, timeout: Duration) -> Result<(), String> {
    match dev_server::request_shutdown(info) {
        Ok(202) => {}
        Ok(status) => {
            return Err(format!(
                "the server at {} refused the graceful stop (HTTP {status}). Stop it once \
                 with Ctrl+C in its terminal.",
                info.url
            ));
        }
        Err(error) => return Err(format!("cannot reach {}: {error}", info.url)),
    }

    let deadline = Instant::now() + timeout;
    let mut process_asked = Instant::now();
    while Instant::now() < deadline {
        // A server that shut down cleanly takes its announcement back as the
        // last thing it does, after its listener is closed and its jobs have
        // drained, so the file going is the stop.
        let retired = dev_server::read_info(root).is_none_or(|current| current.boot != info.boot);
        // The process, not the address: a connection to a port nobody
        // listens on takes Windows two seconds to refuse. Asked only now and
        // then, for a server that ended without retiring.
        let gone = retired || {
            let due = process_asked.elapsed() >= PROCESS_POLL;
            if due {
                process_asked = Instant::now();
            }
            due && process_gone(info.pid)
        };
        if gone {
            // A crash leaves this file behind, and the next start reads it
            // to tell its own boot from the last one.
            let _ = fs::remove_file(root.join(dev_server::INFO_PATH));
            say(&format!("Stopped the server at {}.", info.url));
            return Ok(());
        }
        std::thread::sleep(SERVER_POLL);
    }
    Err(format!(
        "the server at {} did not finish shutting down within {}s. Jobs may still be \
         draining: run `cargo rahti status`, and do not force-kill it.",
        info.url,
        timeout.as_secs()
    ))
}

/// How long each part of a restart took, for the line that says so.
#[derive(Default)]
pub(crate) struct Phases {
    /// Up to the application's library: the code an edit changes.
    pub compile: Option<Duration>,
    /// From the library to the executable.
    pub link: Option<Duration>,
    pub stop: Option<Duration>,
    /// Copying the binary and waiting for the new server to answer.
    pub boot: Option<Duration>,
}

impl Phases {
    pub(crate) fn describe(&self, total: Duration) -> String {
        let seconds = |duration: Duration| format!("{:.1}s", duration.as_secs_f64());
        let parts = [
            ("compile", self.compile),
            ("link", self.link),
            ("stop", self.stop),
            ("boot", self.boot),
        ]
        .into_iter()
        .filter_map(|(name, duration)| Some(format!("{name} {}", seconds(duration?))))
        .collect::<Vec<_>>();
        format!("{}: {}.", seconds(total), parts.join(", "))
    }
}

/// Whether a running server is the file cargo writes, which Windows then
/// refuses to replace. Only a server this command started from its own copy
/// is known not to be.
fn holds_cargo_binary(root: &Path, pid: u64) -> bool {
    let staged = fs::read_to_string(root.join(STAGED_PID))
        .ok()
        .and_then(|pid| pid.trim().parse::<u64>().ok());
    cfg!(windows) && staged != Some(pid)
}

/// Copy the built binary to where the server runs it from.
///
/// Each start gets a directory of its own. Windows keeps a stopped process's
/// executable locked for a moment after the process is gone, so a copy over
/// the last server's file can be refused; a new path is never held. The
/// copies of earlier starts are removed once nothing holds them.
fn stage(root: &Path, built: &Path) -> Result<PathBuf, String> {
    let name = built.file_name().ok_or("the built binary has no name")?;
    let home = root.join(STAGED_DIR);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let directory = home.join(format!("{stamp:x}-{:x}", std::process::id()));
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let staged = directory.join(name);

    // A virus scanner can hold the file cargo just wrote for a moment too.
    let mut copied = fs::copy(built, &staged);
    for _ in 0..30 {
        if copied.is_ok() {
            break;
        }
        std::thread::sleep(POLL);
        copied = fs::copy(built, &staged);
    }
    copied.map_err(|error| {
        format!(
            "cannot copy {} to {}: {error}",
            built.display(),
            staged.display()
        )
    })?;

    for entry in fs::read_dir(&home).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() && path != directory {
            // Refused while the last server is still letting go of its file;
            // the start after this one removes it.
            let _ = fs::remove_dir_all(path);
        }
    }
    Ok(staged)
}

pub(crate) fn cargo_program() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

/// How a build ended.
enum Built {
    /// The path cargo reports for the project's binary.
    Executable(PathBuf),
    /// The project's library, which is all that was asked for.
    Library,
    /// The source did not compile, or its build script refused it.
    Failed,
    /// The source compiled and the linker failed.
    LinkFailed,
    /// The linker could not replace this file because a process has it open.
    Locked(PathBuf),
}

/// Build the project's binary.
///
/// Rendered diagnostics go to standard error as usual, and standard output
/// carries the JSON that names the artifact, so a compile error reads the same
/// as `cargo build` while the path is never guessed. Standard error passes
/// through this process on the way, which is where a file the linker could
/// not replace is noticed.
fn build(
    root: &Path,
    project: &Project,
    target: Target,
    phases: &mut Phases,
    live: &mut HashSet<String>,
) -> Result<Built, String> {
    let began = Instant::now();
    let color = if std::io::stderr().is_terminal() {
        "--color=always"
    } else {
        "--color=never"
    };
    let mut command = Command::new(cargo_program());
    command.args(["build", "--message-format=json-render-diagnostics", color]);
    match (target, &project.server) {
        (Target::Library, _) => {
            command.arg("--lib");
        }
        // A project with tools beside its server (a migrate or import binary)
        // builds them all, in an order cargo does not promise; the server is
        // the one `cargo run` would start, so that is the one built and
        // started.
        (Target::Server, Some(name)) => {
            command.args(["--bin", name]);
        }
        (Target::Server, None) => {}
    }
    let mut child = command
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run cargo: {error}"))?;

    let stderr = child.stderr.take().ok_or("cargo gave no error stream")?;
    let diagnostics = std::thread::spawn(move || {
        let mut locked = None;
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(file) = locked_file(&line) {
                locked = Some(file);
            }
            eprintln!("{}", readable(&line));
        }
        locked
    });

    let stdout = child.stdout.take().ok_or("cargo gave no output stream")?;
    let mut executable = None;
    // When the artifact before the executable was reported: everything up to
    // it is compiling, and what follows is the executable being linked.
    let mut compiled = began.elapsed();
    let mut linked = compiled;
    let mut source_errors = false;
    let mut link_errors = false;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        build_output::note_live(&line, live);
        if let Some(path) = artifact_executable(&line) {
            executable = Some(path);
            linked = began.elapsed();
        } else if line.contains("\"compiler-artifact\"") {
            compiled = began.elapsed();
        } else {
            match build_error(&line) {
                Some(BuildError::Source) => source_errors = true,
                Some(BuildError::Link) => link_errors = true,
                None => {}
            }
        }
    }

    let status = child.wait().map_err(|error| error.to_string())?;
    let locked = diagnostics.join().ok().flatten();
    if !status.success() {
        return Ok(match locked {
            Some(file) => Built::Locked(file),
            None if link_errors && !source_errors => Built::LinkFailed,
            None => Built::Failed,
        });
    }
    // A restart that builds twice says what both cost.
    let spent = |before: Option<Duration>, now: Duration| Some(before.unwrap_or_default() + now);
    if target == Target::Library {
        phases.compile = spent(phases.compile, began.elapsed());
        return Ok(Built::Library);
    }
    let executable = executable.ok_or("cargo built no executable: is this a binary project?")?;
    phases.compile = spent(phases.compile, compiled);
    phases.link = spent(phases.link, linked.saturating_sub(compiled));
    Ok(Built::Executable(executable))
}

/// What a build is asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    /// The executable the server runs.
    Server,
    /// The application's library alone: everything but the link.
    Library,
}

/// Why a build stopped, as one of rustc's own messages says it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum BuildError {
    /// The source did not compile.
    Source,
    /// The linker failed, which no edit to the source causes.
    Link,
}

/// The error in one line of cargo's JSON output, if it is one. rustc ends
/// every failure with a summary line, which says nothing about which kind.
pub(crate) fn build_error(line: &str) -> Option<BuildError> {
    if !line.contains("\"compiler-message\"") {
        return None;
    }
    let message: Value = serde_json::from_str(line).ok()?;
    let diagnostic = &message["message"];
    if message["reason"] != "compiler-message" || diagnostic["level"] != "error" {
        return None;
    }
    let text = diagnostic["message"].as_str()?;
    if text.starts_with("aborting due to") {
        None
    } else if text.starts_with("linking with") {
        Some(BuildError::Link)
    } else {
        Some(BuildError::Source)
    }
}

/// The longest diagnostic line passed on whole.
const READABLE_LINE: usize = 2_000;

/// A diagnostic line as it is passed on. A failed link prints the linker's
/// whole command line as one note, tens of thousands of characters that bury
/// the one line saying what went wrong, so a line that long is cut short.
pub(crate) fn readable(line: &str) -> std::borrow::Cow<'_, str> {
    if line.len() <= READABLE_LINE {
        return line.into();
    }
    let kept: String = line.chars().take(200).collect();
    format!(
        "{kept} … ({} more characters omitted)",
        line.len() - kept.len()
    )
    .into()
}

/// The file a linker diagnostic says it could not open for writing: the
/// MSVC linker's `LNK1104`, which is what a file held open by another process
/// produces.
pub(crate) fn locked_file(line: &str) -> Option<PathBuf> {
    let (_, rest) = line.split_once("LNK1104")?;
    let (_, rest) = rest.split_once('\'')?;
    let (path, _) = rest.split_once('\'')?;
    Some(PathBuf::from(path))
}

/// What to do about a file the linker could not replace.
fn locked_advice(file: &Path) -> String {
    locked_message(file, &holders(file))
}

pub(crate) fn locked_message(file: &Path, holders: &[(u64, String)]) -> String {
    let held = if holders.is_empty() {
        "another process has it open".to_string()
    } else {
        let names: Vec<String> = holders
            .iter()
            .map(|(pid, name)| format!("{name} (pid {pid})"))
            .collect();
        format!("it is open in {}", names.join(", "))
    };
    let language_server = holders
        .iter()
        .any(|(_, name)| name.contains("rust-analyzer"));
    let fix = if language_server || holders.is_empty() {
        "An editor's rust-analyzer loads the compiled macro library from `target/`. Give it a \
         build directory of its own with `\"rust-analyzer.cargo.targetDir\": true` in the \
         editor's settings (`.vscode/settings.json` for VS Code), restart the language server \
         once so it lets go of this file, then run `cargo rahti restart` again."
    } else {
        "Close that program, then run `cargo rahti restart` again."
    };
    format!(
        "the build stopped because the linker cannot replace {}: {held}. {fix}",
        file.display()
    )
}

/// Whether `pid` is among the processes holding `file`.
fn held_by(file: &Path, pid: u64) -> bool {
    holders(file).iter().any(|(holder, _)| *holder == pid)
}

/// The processes that have `file` open, as Windows' Restart Manager reports
/// them. Empty when none are found or the question cannot be asked.
#[cfg(windows)]
fn holders(file: &Path) -> Vec<(u64, String)> {
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class RahtiLock {
  [StructLayout(LayoutKind.Sequential)] public struct Proc { public int Pid; public System.Runtime.InteropServices.ComTypes.FILETIME Start; }
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] public struct Info {
    public Proc Process;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] public string App;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] public string Service;
    public int Type; public uint Status; public uint Session; [MarshalAs(UnmanagedType.Bool)] public bool Restartable;
  }
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmStartSession(out uint handle, int flags, string key);
  [DllImport("rstrtmgr.dll")] static extern int RmEndSession(uint handle);
  [DllImport("rstrtmgr.dll", CharSet = CharSet.Unicode)] static extern int RmRegisterResources(uint handle, uint files, string[] names, uint apps, [In] Proc[] procs, uint services, string[] serviceNames);
  [DllImport("rstrtmgr.dll")] static extern int RmGetList(uint handle, out uint needed, ref uint count, [In, Out] Info[] info, ref uint reasons);
  public static int[] Holders(string path) {
    uint handle; if (RmStartSession(out handle, 0, Guid.NewGuid().ToString()) != 0) return new int[0];
    try {
      RmRegisterResources(handle, 1, new[] { path }, 0, null, 0, null);
      uint needed = 0, count = 0, reasons = 0;
      RmGetList(handle, out needed, ref count, null, ref reasons);
      if (needed == 0) return new int[0];
      var info = new Info[needed]; count = needed;
      if (RmGetList(handle, out needed, ref count, info, ref reasons) != 0) return new int[0];
      var pids = new int[count]; for (int i = 0; i < count; i++) pids[i] = info[i].Process.Pid; return pids;
    } finally { RmEndSession(handle); }
  }
}
'@
foreach ($id in [RahtiLock]::Holders($env:RAHTI_LOCKED_FILE)) {
  $p = Get-Process -Id $id -ErrorAction SilentlyContinue
  if ($p) { "$id`t$($p.ProcessName)" }
}
"#;
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("RAHTI_LOCKED_FILE", file)
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, name) = line.trim().split_once('\t')?;
            Some((pid.parse().ok()?, name.to_string()))
        })
        .collect()
}

#[cfg(not(windows))]
fn holders(_file: &Path) -> Vec<(u64, String)> {
    Vec::new()
}

/// What cargo's metadata says a restart builds in the project.
#[derive(Default)]
struct Project {
    /// The binary `cargo run` starts, when the metadata names one; `None`
    /// leaves the choice to the build's own report.
    server: Option<String>,
    /// Whether the package has a library target to build on its own.
    library: bool,
}

impl Project {
    fn read(root: &Path) -> Self {
        let read = || {
            let output = Command::new(cargo_program())
                .args(["metadata", "--no-deps", "--format-version", "1"])
                .current_dir(root)
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|output| output.status.success())?;
            let metadata: Value = serde_json::from_slice(&output.stdout).ok()?;
            let manifest = fs::canonicalize(root.join("Cargo.toml")).ok()?;
            Some(Self {
                server: server_binary_in(&metadata, &manifest),
                library: has_library_in(&metadata, &manifest),
            })
        };
        read().unwrap_or_default()
    }
}

/// The package whose manifest is `manifest`.
fn package_in<'a>(metadata: &'a Value, manifest: &Path) -> Option<&'a Value> {
    metadata["packages"].as_array()?.iter().find(|package| {
        package["manifest_path"]
            .as_str()
            .and_then(|path| fs::canonicalize(path).ok())
            .is_some_and(|path| path == manifest)
    })
}

/// Whether that package has a library target.
fn has_library_in(metadata: &Value, manifest: &Path) -> bool {
    package_in(metadata, manifest)
        .and_then(|package| package["targets"].as_array())
        .is_some_and(|targets| {
            targets.iter().any(|target| {
                target["kind"]
                    .as_array()
                    .is_some_and(|kinds| kinds.iter().any(|kind| kind == "lib"))
            })
        })
}

/// The binary `cargo run` starts in that package: its `default-run`, its only
/// binary, or the binary named after it — the order `cargo run` decides in.
fn server_binary_in(metadata: &Value, manifest: &Path) -> Option<String> {
    let package = package_in(metadata, manifest)?;
    if let Some(name) = package["default_run"].as_str() {
        return Some(name.to_string());
    }
    let bins: Vec<&str> = package["targets"]
        .as_array()?
        .iter()
        .filter(|target| {
            target["kind"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
        })
        .filter_map(|target| target["name"].as_str())
        .collect();
    let own = package["name"].as_str()?;
    match bins.as_slice() {
        [only] => Some((*only).to_string()),
        _ => bins.contains(&own).then(|| own.to_string()),
    }
}

fn artifact_executable(line: &str) -> Option<PathBuf> {
    let message: Value = serde_json::from_str(line).ok()?;
    if message["reason"] != "compiler-artifact" {
        return None;
    }
    let kinds = message["target"]["kind"].as_array()?;
    if !kinds.iter().any(|kind| kind == "bin") {
        return None;
    }
    message["executable"].as_str().map(PathBuf::from)
}

/// Start `executable` detached and wait for a boot that is not `previous`.
fn start(
    root: &Path,
    executable: &Path,
    previous: Option<&str>,
    timeout: Duration,
) -> Result<ServerInfo, String> {
    let log = root.join(SERVER_LOG_PATH);
    if let Some(parent) = log.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }

    let mut direct = None;
    let _ = fs::remove_file(root.join(LAUNCHED_PID));
    if !launch_outside_job(root, executable, &log) {
        direct = Some(spawn_detached(root, executable, &log, &environment())?);
    }

    let deadline = Instant::now() + timeout;
    let mut process_asked = Instant::now();
    while Instant::now() < deadline {
        // Readiness first: it is a file the server writes and one request to
        // the address in it, and it is the answer nearly every time.
        if let Some(info) = dev_server::read_info(root)
            && Some(info.boot.as_str()) != previous
            && dev_server::live_status(&info).is_some()
        {
            return Ok(info);
        }
        // A child this process spawned is asked directly, which is free. A
        // server launched outside it is found through the process list, so
        // that question is asked only now and then.
        if (direct.is_some() || process_asked.elapsed() >= PROCESS_POLL) && {
            process_asked = Instant::now();
            server_exited(root, &mut direct)
        } {
            return Err(format!(
                "the server exited during startup. Its output:\n{}",
                tail(&log)
            ));
        }
        std::thread::sleep(SERVER_POLL);
    }
    Err(format!(
        "the server did not become ready within {}s. Is RAHTI_DEV turned off? Output so \
         far:\n{}",
        timeout.as_secs(),
        tail(&log)
    ))
}

fn server_exited(root: &Path, direct: &mut Option<Child>) -> bool {
    if let Some(child) = direct {
        return matches!(child.try_wait(), Ok(Some(_)));
    }
    fs::read_to_string(root.join(LAUNCHED_PID))
        .ok()
        .and_then(|pid| pid.trim().parse().ok())
        .is_some_and(process_gone)
}

fn tail(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines = text.lines().collect::<Vec<_>>();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

fn environment() -> Vec<(String, String)> {
    std::env::vars()
        // The dev server's own build-tool variables mean nothing to it, and a
        // fresh process must not inherit `cargo run`'s view of the world.
        .filter(|(name, _)| !name.starts_with("CARGO"))
        .collect()
}

fn spawn_detached(
    root: &Path,
    executable: &Path,
    log: &Path,
    environment: &[(String, String)],
) -> Result<Child, String> {
    let output = fs::File::create(log).map_err(|error| error.to_string())?;
    let errors = output.try_clone().map_err(|error| error.to_string())?;
    let mut command = Command::new(executable);
    command
        .current_dir(root)
        .env_clear()
        .envs(environment.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors);
    detach(&mut command);
    command
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", executable.display()))
}

#[cfg(windows)]
fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS | CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

/// Start this tool again through WMI, which then starts the server: a process
/// WMI creates belongs to no job object, and so does what it starts. The
/// environment travels in a short-lived file because WMI passes none, and the
/// launcher deletes that file as soon as it has read it.
#[cfg(windows)]
fn launch_outside_job(root: &Path, executable: &Path, log: &Path) -> bool {
    let Ok(tool) = std::env::current_exe() else {
        return false;
    };
    let spec = json!({
        "executable": executable,
        "log": log,
        "environment": environment(),
    });
    let spec_path = root.join(LAUNCH_SPEC);
    if fs::write(&spec_path, spec.to_string()).is_err() {
        return false;
    }

    let quote = |value: String| format!("'{}'", value.replace('\'', "''"));
    let command_line = format!("\"{}\" __launch", tool.display());
    let script = format!(
        "$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments \
         @{{CommandLine={}; CurrentDirectory={}}}; $r.ReturnValue",
        quote(command_line),
        quote(root.display().to_string()),
    );
    let launched = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .is_ok_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "0"
        });
    if !launched {
        let _ = fs::remove_file(&spec_path);
    }
    launched
}

#[cfg(not(windows))]
fn launch_outside_job(_root: &Path, _executable: &Path, _log: &Path) -> bool {
    false
}

/// `__launch`: the half of a Windows start that runs outside the job object.
pub fn run_launch() -> Result<(), String> {
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    let spec_path = root.join(LAUNCH_SPEC);
    let text = fs::read_to_string(&spec_path).map_err(|error| error.to_string())?;
    let _ = fs::remove_file(&spec_path);
    let spec: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;

    let environment = spec["environment"]
        .as_array()
        .ok_or("the launch spec has no environment")?
        .iter()
        .filter_map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string())))
        .collect::<Vec<_>>();
    let executable = spec["executable"]
        .as_str()
        .ok_or("the launch spec has no executable")?;
    let log = spec["log"].as_str().ok_or("the launch spec has no log")?;

    let child = spawn_detached(&root, Path::new(executable), Path::new(log), &environment)?;
    fs::write(root.join(LAUNCHED_PID), child.id().to_string()).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn process_gone(pid: u64) -> bool {
    Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .is_ok_and(|output| {
            !String::from_utf8_lossy(&output.stdout).contains(&format!("\"{pid}\""))
        })
}

#[cfg(unix)]
fn process_gone(pid: u64) -> bool {
    !Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
#[path = "tests/dev_server.rs"]
mod tests;
