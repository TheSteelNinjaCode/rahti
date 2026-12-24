//! `cargo rahti check` — one verdict on the project as it stands.
//!
//! Six checks, in the order a failure in one makes the next pointless:
//! formatting, the build (a warning fails it), the tests (with a note for
//! native-picker behaviour no test reads), the template
//! scripts' types, script functions written in more than one template, and,
//! when a development server is running, what its pages reported. Every
//! problem is one record: where it is, a code, what is wrong, and the next
//! step to take. A `note` is said and does not fail: a server that runs
//! older source is one, because applying the edit is the step after this
//! one. The exit status is zero only when every check that ran passed.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

use rahti_build::{dev_server, duplicates, script_check, unheard};
use serde_json::{Value, json};

use crate::dev_server::{cargo_program, project_root};

#[cfg(test)]
#[path = "tests/check.rs"]
mod tests;

/// One thing that is wrong, and what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    /// The check that found it: `fmt`, `build`, `tests`, `scripts`, `reuse`,
    /// `server`.
    pub step: &'static str,
    /// `error`, or `warning` for a compiler warning: both fail the check. A
    /// `note` does not.
    pub severity: &'static str,
    /// Relative to the project root; empty when no file is to blame.
    pub file: String,
    pub line: u64,
    pub column: u64,
    /// `RAHTI_…`, a rustc error code or lint name, `TS…`, or the kind of
    /// problem (`fmt`, `test`, `stale`, `browser`, `unresolved`, `jobs`).
    pub code: String,
    pub message: String,
    /// The command to run or the edit to make.
    pub next: String,
}

impl Problem {
    /// Whether this fails the check. A note is said, and passes.
    fn fails(&self) -> bool {
        self.severity != "note"
    }

    fn json(&self) -> Value {
        json!({
            "step": self.step,
            "severity": self.severity,
            "file": self.file,
            "line": self.line,
            "column": self.column,
            "code": self.code,
            "message": self.message,
            "next": self.next,
        })
    }

    /// `src/app/page.rs:12:9`, or as much of that as is known.
    fn place(&self) -> String {
        match (self.file.is_empty(), self.line) {
            (true, _) => String::new(),
            (false, 0) => self.file.clone(),
            (false, line) => format!("{}:{line}:{}", self.file, self.column),
        }
    }
}

/// How one check ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Passed,
    Failed,
    /// Not run, and why. Not a failure.
    Skipped(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub name: &'static str,
    pub outcome: Outcome,
    /// What a passing check covered, in a few words.
    pub detail: String,
}

/// Everything the command found.
#[derive(Debug, Default)]
pub(crate) struct Report {
    test_filter: Option<String>,
    pub steps: Vec<Step>,
    pub problems: Vec<Problem>,
    /// What a pass does not cover, said under the verdict; it never changes
    /// the verdict.
    pub caveat: Option<String>,
}

impl Report {
    pub(crate) fn ok(&self) -> bool {
        !self.problems.iter().any(Problem::fails)
            && self.steps.iter().all(|s| s.outcome != Outcome::Failed)
    }

    /// How many problems of a check fail it.
    fn count(&self, step: &str) -> usize {
        self.problems
            .iter()
            .filter(|p| p.step == step && p.fails())
            .count()
    }

    fn notes(&self, step: &str) -> usize {
        self.problems
            .iter()
            .filter(|p| p.step == step && !p.fails())
            .count()
    }

    /// Record a check: failed when it found a problem that fails, passed
    /// otherwise.
    pub(crate) fn finish(&mut self, name: &'static str, detail: String, problems: Vec<Problem>) {
        let outcome = if problems.iter().any(Problem::fails) {
            Outcome::Failed
        } else {
            Outcome::Passed
        };
        self.problems.extend(problems);
        self.steps.push(Step {
            name,
            outcome,
            detail,
        });
    }

    fn skip(&mut self, name: &'static str, reason: &str) {
        self.steps.push(Step {
            name,
            outcome: Outcome::Skipped(reason.to_string()),
            detail: String::new(),
        });
    }

    pub(crate) fn json(&self) -> Value {
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(|step| {
                let (status, reason) = match &step.outcome {
                    Outcome::Passed => ("passed", Value::Null),
                    Outcome::Failed => ("failed", Value::Null),
                    Outcome::Skipped(reason) => ("skipped", json!(reason)),
                };
                json!({
                    "name": step.name,
                    "status": status,
                    "problems": self.count(step.name),
                    "notes": self.notes(step.name),
                    "detail": step.detail,
                    "reason": reason,
                })
            })
            .collect();
        let mut report = json!({
            "ok": self.ok(),
            "caveat": self.caveat,
            "problemCount": self.problems.iter().filter(|p| p.fails()).count(),
            "noteCount": self.problems.iter().filter(|p| !p.fails()).count(),
            "steps": steps,
            "problems": self.problems.iter().map(Problem::json).collect::<Vec<_>>(),
        });
        if let Some(filter) = &self.test_filter {
            report["testFilter"] = json!(filter);
        }
        report
    }

    /// The summary a person or an agent reads: one line per check, then
    /// every problem with its next step, then the verdict.
    pub(crate) fn describe(&self) -> String {
        let mut out = String::new();
        if let Some(name) = &self.test_filter {
            out.push_str(&format!(
                "Test filter {name:?}. Run cargo rahti check for the complete suite.\n"
            ));
        }
        for step in &self.steps {
            let state = match &step.outcome {
                Outcome::Passed if self.notes(step.name) > 0 => match self.notes(step.name) {
                    1 => format!("ok ({}; 1 note)", step.detail),
                    n => format!("ok ({}; {n} notes)", step.detail),
                },
                Outcome::Passed if step.detail.is_empty() => "ok".to_string(),
                Outcome::Passed => format!("ok ({})", step.detail),
                Outcome::Failed => {
                    let count = match self.count(step.name) {
                        1 => "1 problem".to_string(),
                        n => format!("{n} problems"),
                    };
                    if step.detail.is_empty() {
                        count
                    } else {
                        format!("{count} ({})", step.detail)
                    }
                }
                Outcome::Skipped(reason) => format!("skipped: {reason}"),
            };
            out.push_str(&format!("{:<8} {state}\n", step.name));
        }
        out.push_str(&self.describe_problems());
        out.push('\n');
        if self.ok() {
            out.push_str(if self.test_filter.is_some() {
                "OK: focused check passed.\n"
            } else {
                "OK: every check passed.\n"
            });
            // A pass says what it is about, as `status` does.
            if let Some(caveat) = &self.caveat {
                out.push_str(&format!("{caveat}\n"));
            }
        } else {
            out.push_str(&format!(
                "FAILED: {} problem(s). Fix them and run `cargo rahti check` again.\n",
                self.problems.iter().filter(|p| p.fails()).count()
            ));
        }
        out
    }
}

impl Report {
    /// How many problems fail the report.
    pub(crate) fn failing(&self) -> usize {
        self.problems.iter().filter(|p| p.fails()).count()
    }

    /// Every problem with its place, its code and its next step.
    pub(crate) fn describe_problems(&self) -> String {
        let mut out = String::new();
        for problem in &self.problems {
            out.push('\n');
            let place = problem.place();
            let message = problem.message.replace('\n', "\n    ");
            out.push_str(&format!(
                "{place}{}{}[{}] {message}\n    next: {}\n",
                if place.is_empty() { "" } else { " " },
                problem.severity,
                problem.code,
                problem.next
            ));
        }
        out
    }
}

/// The checks that need no server and run no test: the build with every
/// target, formatting, script types, and client code written twice.
///
/// What `cargo rahti upgrade` ends with, so it never reports an upgrade on a
/// project that then fails `check` for a reason these would have named.
pub(crate) fn static_report(root: &Path) -> Result<Report, String> {
    let mut report = Report::default();
    let mut build = build_problems(root)?;
    let built = !build.iter().any(|problem| problem.severity == "error");
    build.extend(backend_problems(root));
    build.extend(cache_problems(root));
    build.extend(field_notes(root));
    report.finish("fmt", String::new(), fmt_problems(root));
    // What a failed check carries in brackets is what did hold.
    report.finish("build", clean_build(&build), build);
    if built {
        report.finish("tests", String::new(), orphan_tests(root));
    }
    let scripts = script_check::run(root);
    if scripts["status"].as_str() != Some("skipped") {
        let mut problems = script_problems(&scripts);
        problems.extend(socket_notes(root));
        report.finish("scripts", String::new(), problems);
    }
    let (_, duplicates) = duplicates::find(root);
    report.finish("reuse", String::new(), duplicate_problems(&duplicates));
    Ok(report)
}

/// One problem per `.rs` file under `src/tests/` that no `mod` line
/// declares.
///
/// Such a file is not part of the crate: rustc never reads it, its tests
/// never run, and nothing says so — the suite passes with the same count as
/// before the file was written. A test file an agent added and forgot to
/// declare is a check that reports green on work it did not check.
pub(crate) fn orphan_tests(root: &Path) -> Vec<Problem> {
    let tests = root.join("src/tests");
    let mut files = Vec::new();
    rust_files(&tests, &mut files);
    let sources: Vec<(std::path::PathBuf, String)> = files
        .into_iter()
        .filter_map(|file| {
            let source = std::fs::read_to_string(&file).ok()?;
            Some((file, source))
        })
        .collect();

    let mut problems = Vec::new();
    for (file, _) in &sources {
        let stem = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("");
        // A directory's `mod.rs` is declared under the directory's name, and
        // `src/tests/mod.rs` itself by `src/lib.rs`.
        let (name, parent) = if stem == "mod" {
            let directory = file.parent().unwrap_or(&tests);
            if directory == tests {
                continue;
            }
            (
                directory
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(""),
                directory.parent().unwrap_or(&tests),
            )
        } else {
            (stem, file.parent().unwrap_or(&tests))
        };
        // Declared by a file of the directory it sits in — that directory's
        // `mod.rs`, or a sibling — or by the file named after the directory.
        let named_after = parent.with_extension("rs");
        let declared = sources.iter().any(|(other, source)| {
            other != file
                && (other.parent() == Some(parent) || *other == named_after)
                && source.lines().any(|line| declares(line, name))
        });
        if !declared {
            let shown = relative(root, &file.display().to_string());
            problems.push(Problem {
                step: "tests",
                severity: "error",
                file: shown,
                line: 0,
                column: 0,
                code: "test-not-compiled".to_string(),
                message: format!(
                    "no `mod {name};` declares this file, so it is not compiled and its \
                     tests never run"
                ),
                next: format!("add `mod {name};` to the `mod.rs` beside it, or delete the file"),
            });
        }
    }
    problems
}

/// One problem per SeaORM crate in `[dependencies]` that does not enable the
/// driver `db.backend` in `rahti.config.json` names. The two are set apart
/// and nothing else compares them: a project switched in one and not the
/// other builds cleanly and fails at its first connection.
pub(crate) fn backend_problems(root: &Path) -> Vec<Problem> {
    let config: Option<serde_json::Value> = std::fs::read_to_string(root.join("rahti.config.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let Some(backend) = config
        .as_ref()
        .and_then(|config| config["db"]["backend"].as_str())
        .map(str::to_string)
    else {
        return Vec::new();
    };
    let Ok(manifest) = std::fs::read_to_string(root.join("Cargo.toml")) else {
        return Vec::new();
    };
    backend_mismatches(&backend, &manifest)
}

/// [`backend_problems`] on the texts themselves.
pub(crate) fn backend_mismatches(backend: &str, manifest: &str) -> Vec<Problem> {
    let feature = format!("sqlx-{backend}");
    ["sea-orm", "sea-orm-migration"]
        .into_iter()
        .filter_map(|name| {
            let declared = dependency_text(manifest, "dependencies", name)?;
            if declared.contains(&format!("\"{feature}\"")) {
                return None;
            }
            Some(Problem {
                step: "build",
                severity: "error",
                file: "Cargo.toml".to_string(),
                line: 0,
                column: 0,
                code: "db-backend".to_string(),
                message: format!(
                    "rahti.config.json says the database is {backend}, and `{name}` in \
                     [dependencies] does not enable `{feature}`"
                ),
                next: format!(
                    "give `{name}` the `{feature}` feature in place of the other driver, or set \
                     `db.backend` to the one it enables; see \"Changing Backend\" in \
                     docs/conventions/database.md"
                ),
            })
        })
        .collect()
}

/// The text that declares `name` in `[table]`: its line, through the closing
/// brace of an inline table written over several lines, or the whole of its
/// own `[table.name]`.
fn dependency_text(manifest: &str, table: &str, name: &str) -> Option<String> {
    let own = format!("[{table}.{name}]");
    let mut current = String::new();
    let mut lines = manifest.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed == own {
            let body: Vec<&str> = lines
                .by_ref()
                .take_while(|line| !line.trim_start().starts_with('['))
                .collect();
            return Some(body.join("\n"));
        }
        if let Some(header) = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            current = header.trim().to_string();
            continue;
        }
        let Some(rest) = trimmed.strip_prefix(name) else {
            continue;
        };
        if current != table || !rest.trim_start().starts_with('=') {
            continue;
        }
        let mut text = trimmed.to_string();
        let mut depth = text.matches('{').count() as i64 - text.matches('}').count() as i64;
        while depth > 0 {
            let Some(next) = lines.next() else { break };
            depth += next.matches('{').count() as i64 - next.matches('}').count() as i64;
            text.push('\n');
            text.push_str(next);
        }
        return Some(text);
    }
    None
}

/// Whether a line of Rust declares the module `name`: `mod name;` or
/// `mod name {`, under any visibility or attribute-free prefix.
fn declares(line: &str, name: &str) -> bool {
    let line = line.trim();
    let Some(at) = line.find("mod ") else {
        return false;
    };
    let before = line[..at].trim_end();
    if !(before.is_empty() || before.starts_with("pub")) {
        return false;
    }
    let rest = line[at + 4..].trim_start();
    rest.strip_prefix(name)
        .is_some_and(|after| matches!(after.trim_start().chars().next(), Some(';' | '{')))
}

fn check_options<'a>(args: &[&'a str]) -> Result<(bool, Option<&'a str>), String> {
    let json = args.contains(&"--json");
    let args = args
        .strip_prefix(&["--json"])
        .or_else(|| args.strip_suffix(&["--json"]))
        .unwrap_or(args);
    match args {
        [] => Ok((json, None)),
        ["--test", name] if !name.trim().is_empty() && !name.starts_with('-') => {
            Ok((json, Some(*name)))
        }
        _ => Err("Usage: cargo rahti check [--test <name-filter>] [--json]".into()),
    }
}

// Cargo releases its build lock before the test executable finishes. On
// Windows a second check can then try to relink that still-running file.
pub(crate) fn test_lock(root: &Path) -> Result<std::fs::File, String> {
    let dir = root.join(".rahti");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = std::fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("tests.lock"))
        .map_err(|e| e.to_string())?;
    file.lock()
        .map_err(|e| format!("cannot lock Rahti test run: {e}"))?;
    Ok(file)
}

pub fn run(args: &[&str]) -> Result<(), String> {
    let (json_output, filter) = check_options(args)?;
    let root = project_root()?;
    let mut report = Report {
        test_filter: filter.map(str::to_owned),
        ..Report::default()
    };

    // The build runs first and is reported second: its build script writes
    // the module lists rustfmt resolves, so a project that has never been
    // built has nothing for `cargo fmt` to read until it has.
    progress("cargo check");
    let mut build = build_problems(&root)?;
    let built = !build.iter().any(|problem| problem.severity == "error");
    // What `html!` and the build refuse in a template, in their own words
    // and with the fix: beside rustc's when the build fails, and alone for
    // what compiles but is refused before a build, a name in both a script
    // and Rust.
    // A refusal rustc also reports, at the same place, is said once, in
    // `html!`'s own words.
    let refusals = refusal_problems(&root);
    build.retain(|problem| {
        !refusals.iter().any(|refusal| {
            refusal.file == problem.file
                && refusal.line == problem.line
                && refusal.column == problem.column
                && refusal.code == problem.code
        })
    });
    build.extend(refusals);
    build.extend(backend_problems(&root));
    build.extend(cache_problems(&root));
    build.extend(field_notes(&root));

    progress("formatting");
    let fmt = fmt_problems(&root);
    report.finish("fmt", String::new(), fmt);
    report.finish("build", clean_build(&build), build);

    if built {
        progress("cargo test");
        let (detail, mut problems) = test_problems(&root, filter)?;
        problems.extend(orphan_tests(&root));
        problems.extend(picker_notes(&root));
        report.finish("tests", detail, problems);
    } else {
        report.skip("tests", "the build has errors");
    }

    if built {
        progress("script types");
        let scripts = script_check::run(&root);
        match scripts["status"].as_str() {
            Some("skipped") => report.skip(
                "scripts",
                scripts["reason"].as_str().unwrap_or("nothing to check"),
            ),
            _ => {
                let mut problems = script_problems(&scripts);
                problems.extend(socket_notes(&root));
                report.finish(
                    "scripts",
                    format!("{} template script(s)", scripts["templateScripts"]),
                    problems,
                );
            }
        }
    } else {
        report.skip("scripts", "the build has errors");
    }

    progress("repeated client code");
    let (read, duplicates) = duplicates::find(&root);
    report.finish(
        "reuse",
        format!("{read} template script(s)"),
        duplicate_problems(&duplicates),
    );

    let status = dev_server::status(&root);
    if status["running"] == true {
        report.finish("server", server_detail(&status), server_problems(&status));
    } else {
        report.skip("server", "no development server is running");
    }
    report.caveat = unverified(&status);

    if json_output {
        println!("{}", report.json());
    } else {
        print!("{}", report.describe());
    }
    if report.ok() {
        Ok(())
    } else {
        std::process::exit(1)
    }
}

/// What `html!` refuses in the project's templates, found by reading them,
/// each as the build problem it is.
fn refusal_problems(root: &Path) -> Vec<Problem> {
    let sources = crate::baseline::capture(root).sources;
    crate::dev_server::refused(root, sources.iter())
        .into_iter()
        .map(|refusal| {
            let code = refusal
                .message
                .strip_prefix("rahti[")
                .and_then(|rest| rest.split_once(']'))
                .map_or("html", |(code, _)| code)
                .to_string();
            // The code and the command are fields of their own here.
            let message = refusal
                .message
                .split_once("]: ")
                .map_or(refusal.message.as_str(), |(_, rest)| rest)
                .lines()
                .filter(|line| !line.trim_start().starts_with("run: cargo rahti explain"))
                .collect::<Vec<_>>()
                .join("\n");
            Problem {
                step: "build",
                severity: "error",
                file: refusal.file,
                line: refusal.line as u64,
                column: refusal.column as u64,
                next: format!("cargo rahti explain {code}"),
                code,
                message,
            }
        })
        .collect()
}

/// One problem per page whose `cache()` can never apply; see
/// [`rahti_build::pages_never_cached`]. It fails the check: the function is
/// code that does nothing, and the page renders on every request.
pub(crate) fn cache_problems(root: &Path) -> Vec<Problem> {
    rahti_build::pages_never_cached(root)
        .into_iter()
        .map(|(file, line)| Problem {
            step: "build",
            severity: "warning",
            file,
            line: line as u64,
            column: u64::from(line > 0),
            code: "cache-never-applies".to_string(),
            message: "this page exports `cache()`, but localization is on and the page is not \
                      under a root `[locale]` segment, so every request to it negotiates its \
                      language and bypasses the page cache"
                .to_string(),
            next: "move the page under `app/[locale]/`, or delete `cache()`; see \
                   \"Page Caching\" in docs/conventions/caching.md"
                .to_string(),
        })
        .collect()
}

/// One note per field that shows a bound value and has nothing to put what
/// the user types into it; see [`unheard`]. It fails nothing: the field may be
/// one nobody edits.
pub(crate) fn field_notes(root: &Path) -> Vec<Problem> {
    unheard::find(root)
        .into_iter()
        .map(|field| {
            // HTML reads `readonly` on a text field only.
            let (state, fixed) = if field.attribute == "checked" || field.element == "select" {
                ("onchange", "disabled")
            } else {
                ("oninput", "readonly")
            };
            Problem {
                step: "build",
                severity: "note",
                message: field.message(),
                line: field.line as u64,
                column: field.column as u64,
                file: field.file,
                code: unheard::CODE.to_string(),
                next: format!(
                    "bind it to a state that `{state}` sets, or write `{fixed}` when nobody \
                     edits it; run: cargo rahti explain {}",
                    unheard::CODE
                ),
            }
        })
        .collect()
}

/// One note per place a `#[socket]` leaves its frames without a type, so the
/// script that reads or sends them is not checked against the server. It
/// fails nothing: the socket works, and a mistyped field in its script is
/// what goes unsaid.
pub(crate) fn socket_notes(root: &Path) -> Vec<Problem> {
    let manifest: Value = std::fs::read(root.join(".rahti/manifest.json"))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    let sockets = rahti_build::context::sockets(&manifest).unwrap_or_default();
    let mut notes: Vec<Problem> = Vec::new();
    for socket in &sockets {
        for open in socket["open"].as_array().into_iter().flatten() {
            let line = open["line"].as_u64().unwrap_or(0);
            let text = |key: &str| open[key].as_str().unwrap_or_default();
            notes.push(Problem {
                step: "scripts",
                severity: "note",
                file: relative(root, socket["file"].as_str().unwrap_or("")),
                line,
                column: u64::from(line > 0),
                code: "socket-frames-open".to_string(),
                message: format!(
                    "the frames a script {} through `{}` are not typed, so nothing it does \
                     with them is checked: {}",
                    text("side"),
                    socket["name"].as_str().unwrap_or(""),
                    text("why"),
                ),
                next: format!(
                    "{}; see \"The Rust Signature\" in docs/conventions/websockets.md",
                    text("next")
                ),
            });
        }
    }
    // A helper two sockets share is one place to edit.
    let mut seen = HashSet::new();
    notes.retain(|note| seen.insert((note.file.clone(), note.line, note.next.clone())));
    notes
}

/// What a build with nothing against it says; a note is not against it.
fn clean_build(problems: &[Problem]) -> String {
    if problems.iter().any(Problem::fails) {
        String::new()
    } else {
        "no errors, no warnings".to_string()
    }
}

/// Said on stderr, so `--json` leaves one document on stdout.
fn progress(what: &str) {
    eprintln!("[rahti] check: {what}");
}

/// A path as the project names it: relative to its root, forward slashes.
pub(crate) fn relative(root: &Path, file: &str) -> String {
    let file = file.strip_prefix(r"\\?\").unwrap_or(file);
    let root = root.display().to_string();
    let root = root.strip_prefix(r"\\?\").unwrap_or(&root);
    let file = file.replace('\\', "/");
    let root = root.replace('\\', "/");
    let lower = file.to_ascii_lowercase();
    match lower.strip_prefix(&root.to_ascii_lowercase()) {
        Some(rest) if rest.starts_with('/') => file[root.len() + 1..].to_string(),
        _ => file,
    }
}

const FMT_NEXT: &str = "cargo rahti fmt";

fn fmt_problems(root: &Path) -> Vec<Problem> {
    let problem = |file: String, message: String, next: &str| Problem {
        step: "fmt",
        severity: "error",
        file,
        line: 0,
        column: 0,
        code: "fmt".to_string(),
        message,
        next: next.to_string(),
    };
    let mut problems = Vec::new();
    match crate::fmt::unformatted() {
        Ok(files) => problems.extend(files.into_iter().map(|file| {
            problem(
                file.replace('\\', "/"),
                "the `html!` markup is not formatted".to_string(),
                FMT_NEXT,
            )
        })),
        // A template the formatter cannot read is a template `html!` refuses;
        // the build reports it with its place.
        Err(error) => problems.push(problem(
            String::new(),
            format!("the `html!` formatter could not read a template: {error}"),
            "fix the template the build reports, then run `cargo rahti fmt`",
        )),
    }
    let output = Command::new(cargo_program())
        .args(["fmt", "--", "--check", "--files-with-diff"])
        .current_dir(root)
        .output();
    match output {
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            let files = rustfmt_files(&String::from_utf8_lossy(&output.stdout), root);
            if files.is_empty() {
                let said = String::from_utf8_lossy(&output.stderr);
                problems.push(problem(
                    String::new(),
                    format!("`cargo fmt --check` failed: {}", last_lines(&said, 6)),
                    "install rustfmt with `rustup component add rustfmt`, or fix the syntax \
                     error the build reports",
                ));
            }
            for file in files {
                if !problems.iter().any(|p| p.file == file) {
                    problems.push(problem(
                        file,
                        "the Rust code is not formatted".to_string(),
                        FMT_NEXT,
                    ));
                }
            }
        }
        Err(error) => problems.push(problem(
            String::new(),
            format!("cannot run `cargo fmt`: {error}"),
            "install rustfmt with `rustup component add rustfmt`",
        )),
    }
    problems
}

/// The files `rustfmt --check --files-with-diff` names, one a line.
pub(crate) fn rustfmt_files(stdout: &str, root: &Path) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| line.ends_with(".rs"))
        .map(|line| relative(root, line))
        .collect()
}

fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

fn build_problems(root: &Path) -> Result<Vec<Problem>, String> {
    let output = Command::new(cargo_program())
        .args(["check", "--all-targets", "--message-format=json"])
        .current_dir(root)
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("cannot run `cargo check`: {error}"))?;
    let mut seen = HashSet::new();
    let mut problems: Vec<Problem> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| compiler_problem(line, root))
        .filter(|problem| seen.insert(format!("{problem:?}")))
        .collect();
    drop_imports_of_refused_templates(&mut problems);
    problems.extend(
        rahti_build::catalog_problems(root)
            .into_iter()
            .map(|found| Problem {
                step: "build",
                severity: "warning",
                file: found.path,
                line: found.line,
                column: 0,
                code: "catalog".to_string(),
                message: found.message,
                next: "fix the call; see \"Numbers\" in docs/conventions/localization.md"
                    .to_string(),
            }),
    );
    if !output.status.success() && !problems.iter().any(|p| p.severity == "error") {
        // Cargo itself refused: a manifest, a lock file, a build script.
        problems.push(Problem {
            step: "build",
            severity: "error",
            file: String::new(),
            line: 0,
            column: 0,
            code: "cargo".to_string(),
            message: last_lines(&String::from_utf8_lossy(&output.stderr), 12),
            next: "fix what cargo reports above, then run `cargo rahti check` again".to_string(),
        });
    }
    Ok(problems)
}

/// Leaves out the unused imports of a file with a refused template. A
/// template that did not expand uses nothing, so the components it names look
/// unused, and removing their imports would be the wrong fix. One that is
/// unused is reported once the template expands.
pub(crate) fn drop_imports_of_refused_templates(problems: &mut Vec<Problem>) {
    let refused: HashSet<String> = problems
        .iter()
        .filter(|problem| problem.severity == "error" && problem.code.starts_with("RAHTI_"))
        .map(|problem| problem.file.clone())
        .collect();
    problems.retain(|problem| {
        problem.code != "unused_imports" || !refused.contains(problem.file.as_str())
    });
}

/// Where the name an error is about stands, when the error is on a string of
/// several lines: a script's body, whose `@{name}` rustc can place no closer
/// than the string. The line and column of the first `@{…}` that names it.
fn place_in_script(span: &Value, message: &str) -> Option<(u64, u64)> {
    let first = span["line_start"].as_u64()?;
    if span["line_end"].as_u64()? <= first {
        return None;
    }
    let name = message.split('`').nth(1)?;
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    for (offset, line) in span["text"].as_array()?.iter().enumerate() {
        let line = line["text"].as_str()?;
        for (open, _) in line.match_indices("@{") {
            let value = &line[open..];
            let value = &value[..value.find('}').unwrap_or(value.len())];
            let found = value.match_indices(name).find(|(at, _)| {
                !value[..*at].ends_with(word) && !value[at + name.len()..].starts_with(word)
            });
            if let Some((at, _)) = found {
                let column = line[..open + at].chars().count() as u64 + 1;
                return Some((first + offset as u64, column));
            }
        }
    }
    None
}

/// The problem in one line of `cargo check --message-format=json`, if that
/// line is an error or a warning about the source.
pub(crate) fn compiler_problem(line: &str, root: &Path) -> Option<Problem> {
    if !line.contains("\"compiler-message\"") {
        return None;
    }
    let message: Value = serde_json::from_str(line).ok()?;
    if message["reason"] != "compiler-message" {
        return None;
    }
    let diagnostic = &message["message"];
    let severity = match diagnostic["level"].as_str()? {
        "error" => "error",
        "warning" => "warning",
        _ => return None,
    };
    let text = diagnostic["message"].as_str()?;
    // rustc's closing summaries say nothing a problem above did not.
    if text.starts_with("aborting due to")
        || text.ends_with("warning emitted")
        || text.ends_with("warnings emitted")
    {
        return None;
    }
    let spans = diagnostic["spans"].as_array();
    let span = spans.and_then(|spans| {
        spans
            .iter()
            .find(|span| span["is_primary"] == true)
            .or(spans.first())
    });
    let (file, line_number, column) = match span {
        Some(span) => (
            relative(root, span["file_name"].as_str().unwrap_or("")),
            span["line_start"].as_u64().unwrap_or(0),
            span["column_start"].as_u64().unwrap_or(0),
        ),
        None => (String::new(), 0, 0),
    };
    let (line_number, column) = span
        .and_then(|span| place_in_script(span, text))
        .unwrap_or((line_number, column));
    // A warning in a crate outside the project — a path dependency, a
    // checkout of the framework — is not the application's to fix, and
    // cargo would not have shown it for a published dependency at all.
    if severity == "warning" && outside(&file) {
        return None;
    }

    let children: Vec<&str> = diagnostic["children"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|child| child["message"].as_str())
        .collect();
    let rustc_code = diagnostic["code"]["code"].as_str().unwrap_or("");
    let explain = std::iter::once(text)
        .chain(children.iter().copied())
        .find_map(explain_code);
    // The first thing rustc itself suggests, when it suggests anything.
    let help = diagnostic["children"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|child| child["level"] == "help")
        .and_then(|child| child["message"].as_str());

    let (code, next) = match (explain, rustc_code) {
        (None, "") if text.contains("internal compiler error") => (
            "compiler-crash".to_string(),
            "the compiler crashed, and no line of yours is at fault: run the same command \
             again. When it crashes a second time, run it once with CARGO_INCREMENTAL=0 set"
                .to_string(),
        ),
        (None, "E0277") if let Some(next) = prop_without_default(text, &children) => {
            (rustc_code.to_string(), next)
        }
        (Some(code), _) => (code.to_string(), format!("cargo rahti explain {code}")),
        (None, "dead_code") => (
            "dead_code".to_string(),
            "delete the unused item, or use it; see \"Dead Code\" in \
             docs/conventions/configuration-and-tooling.md"
                .to_string(),
        ),
        (None, "E0432") if let Some(next) = framework_import(text) => {
            (rustc_code.to_string(), next)
        }
        (None, code) if code.starts_with('E') => (
            code.to_string(),
            match help {
                Some(help) => format!("{help} (rustc --explain {code})"),
                None => format!("rustc --explain {code}"),
            },
        ),
        (None, code) => (
            if code.is_empty() { severity } else { code }.to_string(),
            match help {
                Some(help) => help.to_string(),
                None if severity == "warning" => {
                    "fix the warning: a warning fails the check".to_string()
                }
                None => "fix the error at that place".to_string(),
            },
        ),
    };
    Some(Problem {
        step: "build",
        severity,
        file,
        line: line_number,
        column,
        code,
        message: text.to_string(),
        next,
    })
}

/// Framework types that live in a module of `rahti`, for the import that
/// looks for them at its root. rustc says only that the root has no such name.
const IN_A_MODULE: &[(&str, &[&str])] = &[
    ("client", &["Callback", "Prop"]),
    ("ws", &["Encoded", "Socket", "TypedSocketSender"]),
    ("auth", &["Session"]),
    ("cache", &["PageCache"]),
    ("jobs", &["JobError", "Jobs"]),
    ("observability", &["Observability"]),
    ("rate_limit", &["RateLimit"]),
    ("time", &["AppTime"]),
];

/// The line to write for "unresolved imports `rahti::Prop`, `rahti::Callback`",
/// when every name in it is a framework type of another module.
fn framework_import(text: &str) -> Option<String> {
    let mut wanted: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for path in text.split('`').skip(1).step_by(2) {
        let path = path.strip_prefix("crate::").unwrap_or(path);
        let name = path.strip_prefix("rahti::")?;
        let (module, _) = IN_A_MODULE
            .iter()
            .find(|(_, names)| names.contains(&name))?;
        wanted.entry(module).or_default().push(name);
    }
    let lines: Vec<String> = wanted
        .into_iter()
        .map(|(module, mut names)| {
            names.sort_unstable();
            match names.as_slice() {
                [name] => format!("`use crate::rahti::{module}::{name};`"),
                names => format!("`use crate::rahti::{module}::{{{}}};`", names.join(", ")),
            }
        })
        .collect();
    (!lines.is_empty()).then(|| format!("write {}", lines.join(" and ")))
}

/// What to write for a component prop whose type has no `Default`. A tag may
/// leave out any value the server knows, so each needs one, and rustc names
/// only the trait. `None` for any other missing `Default`.
fn prop_without_default(text: &str, children: &[&str]) -> Option<String> {
    // The props struct `#[component]` writes, or its check at a parameter.
    children.iter().find(|child| {
        child.contains("__RahtiP") || child.contains("a_tag_may_leave_out_this_prop")
    })?;
    let ty = text
        .strip_prefix("the trait bound `")?
        .split_once("Default` is not satisfied")?
        .0
        .rsplit_once(": ")?
        .0;
    let owned = if ty.starts_with('&') {
        "take the value owned, of a type that derives `Default`"
    } else {
        "derive `Default` on the type"
    };
    Some(format!(
        "a tag may leave this prop out, so its type needs a `Default`: declare the parameter \
         `Option<{ty}>` and pass `@{{Some(…)}}`, or {owned}; see \"Components\" in \
         docs/conventions/rendering-and-components.md"
    ))
}

/// Whether a path `relative` returned is outside the project: still
/// absolute, or reached by leaving the root.
fn outside(file: &str) -> bool {
    file.starts_with('/')
        || file.starts_with("../")
        || file.as_bytes().get(1) == Some(&b':')
        || file.starts_with("//")
}

/// The `RAHTI_…` code a message carries: `rahti[CODE]: …` at its start, or
/// `cargo rahti explain CODE` anywhere in it.
pub(crate) fn explain_code(text: &str) -> Option<&str> {
    rahti_build::explain::code_of(text)
}

fn test_problems(root: &Path, filter: Option<&str>) -> Result<(String, Vec<Problem>), String> {
    // `--show-output` prints what a passing test wrote too, which is where a
    // skipped browser test and a render error say so.
    let _lock = test_lock(root)?;
    let output = Command::new(cargo_program())
        .args(["test", "--no-fail-fast", "--color", "never"])
        .args(filter)
        .args(["--", "--show-output"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot run `cargo test`: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let (passed, mut problems) = test_failures(&stdout, root);
    if !output.status.success() && problems.is_empty() {
        problems.push(Problem {
            step: "tests",
            severity: "error",
            file: String::new(),
            line: 0,
            column: 0,
            code: "test".to_string(),
            message: last_lines(&String::from_utf8_lossy(&output.stderr), 12),
            next: "run `cargo test` and read its output".to_string(),
        });
    }
    if let Some(name) = filter
        && passed == 0
        && problems.is_empty()
    {
        problems.push(Problem {
            step: "tests",
            severity: "error",
            file: String::new(),
            line: 0,
            column: 0,
            code: "test-filter".into(),
            message: format!("No tests passed for filter {name:?}."),
            next: "Check the name with cargo test -- --list.".into(),
        });
    }
    let skipped = skipped_browser_tests(&stdout);
    Ok((
        tests_detail(
            passed,
            skipped,
            counted(&stdout, " ignored").saturating_sub(ignored_examples(&stdout)),
        ),
        problems,
    ))
}

/// `41 passed`, how many browser tests ran nothing, and how many tests are
/// marked `#[ignore]` and did not run.
pub(crate) fn tests_detail(passed: u64, skipped: usize, ignored: u64) -> String {
    let mut detail = match skipped {
        0 => format!("{passed} passed"),
        n => format!(
            "{passed} passed, {n} of them browser test(s) that were skipped: no Chrome, \
             Chromium or Edge was found"
        ),
    };
    if ignored > 0 {
        detail.push_str(&format!("; {ignored} ignored and not run"));
    }
    detail
}

/// How many documentation examples `cargo test` listed as ignored: an
/// example fenced `ignore` is prose, not a test that was skipped, so it is
/// not counted with the tests marked `#[ignore]`. Cargo lists one as
/// `test src/db.rs - db::connect (line 12) ... ignored`.
pub(crate) fn ignored_examples(stdout: &str) -> u64 {
    let listed = stdout.lines().map(str::trim_start).filter(|line| {
        line.starts_with("test ")
            && line.contains(" - ")
            && line.contains("(line ")
            && line.contains("... ignored")
    });
    listed.count() as u64
}

/// The sum of one count over every `test result:` line: `" passed"`,
/// `" ignored"`.
pub(crate) fn counted(stdout: &str, what: &str) -> u64 {
    stdout
        .lines()
        .filter_map(|line| line.strip_prefix("test result: "))
        // `ok. 5 passed; 0 failed; 1 ignored; …`
        .filter_map(|rest| {
            rest.split(['.', ';'])
                .find_map(|part| part.trim().strip_suffix(what))
                .and_then(|count| count.parse::<u64>().ok())
        })
        .sum()
}

/// How many browser tests the passing run skipped for want of a browser.
pub(crate) fn skipped_browser_tests(stdout: &str) -> usize {
    stdout
        .lines()
        .filter(|line| line.starts_with("rahti browser test skipped"))
        .count()
}

/// How many tests passed, and one problem per test that failed, placed at
/// its panic.
pub(crate) fn test_failures(stdout: &str, root: &Path) -> (u64, Vec<Problem>) {
    let mut failed: Vec<&str> = Vec::new();
    let passed = counted(stdout, " passed");
    for line in stdout.lines() {
        if let Some(name) = line
            .strip_prefix("test ")
            .and_then(|rest| rest.strip_suffix(" ... FAILED"))
        {
            failed.push(name);
        }
    }
    let problems = failed
        .into_iter()
        .map(|name| {
            // `---- name stdout ----`, then the panic and its message.
            let header = format!("---- {name} stdout ----");
            let block: Vec<&str> = stdout
                .split(&header)
                .nth(1)
                .unwrap_or("")
                .lines()
                .take_while(|line| !line.starts_with("---- "))
                .collect();
            let at = block.iter().position(|line| line.contains("panicked at "));
            let (file, line, column) = at
                .and_then(|at| panic_place(block[at]))
                .map(|(file, line, column)| (relative(root, file), line, column))
                .unwrap_or_default();
            let said: Vec<&str> = at
                .map(|at| {
                    block[at + 1..]
                        .iter()
                        .copied()
                        .take_while(|line| {
                            !line.trim().is_empty() && !line.starts_with("note: run with")
                        })
                        .take(8)
                        .collect()
                })
                .unwrap_or_default();
            Problem {
                step: "tests",
                severity: "error",
                file,
                line,
                column,
                code: "test".to_string(),
                message: if said.is_empty() {
                    format!("`{name}` failed")
                } else {
                    format!("`{name}` failed: {}", said.join("\n"))
                },
                next: format!("cargo test {name}"),
            }
        })
        .collect();
    (passed, problems)
}

/// `thread 'x' panicked at src\tests\rpc.rs:12:5:` → the file, line, column.
fn panic_place(line: &str) -> Option<(&str, u64, u64)> {
    let place = line.split("panicked at ").nth(1)?.trim_end_matches(':');
    let mut parts = place.rsplitn(3, ':');
    let column = parts.next()?.parse().ok()?;
    let line = parts.next()?.parse().ok()?;
    Some((parts.next()?, line, column))
}

/// The code a template writes to open a native picker or to read whether
/// one is open.
const PICKER_CODE: [&str; 3] = ["showPicker(", "matches(\":open\")", "matches(':open')"];
/// What a browser test that reads a picker's state contains.
const PICKER_TESTED: [&str; 3] = ["is_open(", "show_picker(", ":open"];

/// What the tests cannot have covered: a template that changes how a native
/// picker opens or closes, in a project where no test reads a picker's
/// state. A note at the first such line of each file; it fails nothing.
pub(crate) fn picker_notes(root: &Path) -> Vec<Problem> {
    let mut sources = Vec::new();
    let mut tests = Vec::new();
    rust_files(&root.join("src"), &mut sources);
    rust_files(&root.join("tests"), &mut tests);
    let (in_tests, sources): (Vec<_>, Vec<_>) = sources
        .into_iter()
        .partition(|path| path.strip_prefix(root.join("src").join("tests")).is_ok());
    tests.extend(in_tests);

    let read = |path: &std::path::PathBuf| std::fs::read_to_string(path).unwrap_or_default();
    if tests
        .iter()
        .any(|path| PICKER_TESTED.iter().any(|code| read(path).contains(code)))
    {
        return Vec::new();
    }
    sources
        .iter()
        .filter_map(|path| {
            let text = read(path);
            let (line, written) = text
                .lines()
                .enumerate()
                .find(|(_, line)| PICKER_CODE.iter().any(|code| line.contains(code)))?;
            let column = PICKER_CODE
                .iter()
                .filter_map(|code| written.find(code))
                .min()
                .unwrap_or(0);
            Some(Problem {
                step: "tests",
                severity: "note",
                file: relative(root, &path.display().to_string()),
                line: line as u64 + 1,
                column: column as u64 + 1,
                code: "picker-untested".to_string(),
                message: "this template changes how a native picker opens or closes, and no \
                          test reads whether a picker is open, so the tests above do not cover it"
                    .to_string(),
                next: "add a browser test that asserts `browser.is_open(selector)` after each \
                       click; see \"Native Pickers and Controls\" in \
                       docs/conventions/pulsepoint-web-apis.md"
                    .to_string(),
            })
        })
        .collect()
}

/// Every `.rs` file under `dir`, in a stable order.
fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// One problem per type error the script check recorded.
pub(crate) fn script_problems(scripts: &Value) -> Vec<Problem> {
    let errors = scripts["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|_| scripts["status"] == "failed")
        .map(|error| {
            let code = error["code"].as_str().unwrap_or("");
            let message = error["message"].as_str().unwrap_or("");
            Problem {
                step: "scripts",
                severity: "error",
                file: error["file"].as_str().unwrap_or("").replace('\\', "/"),
                line: error["line"].as_u64().unwrap_or(0),
                column: error["column"].as_u64().unwrap_or(0),
                code: if code.is_empty() { "script" } else { code }.to_string(),
                message: message.to_string(),
                next: if error["line"].as_u64().unwrap_or(0) == 0 {
                    "do what the message says, then run `cargo rahti check` again".to_string()
                } else if code == "TS2339" && message.contains("'cancelled'") {
                    "an answer of `pp.rpc` has `cancelled` only when the call can be cancelled: \
                     pass `{ abortPrevious: true }` or a `signal`, or remove the guard; see \
                     \"Client Options\" in docs/conventions/rpc-and-uploads.md"
                        .to_string()
                } else {
                    "fix the script at that place; see \"Typed Scripts\" in \
                     docs/conventions/pulsepoint.md"
                        .to_string()
                },
            }
        });
    // A server value the check could not type is said, and fails nothing:
    // it is `any`, so nothing made from it was checked.
    let open = scripts["serverValues"]["openValues"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|value| Problem {
            step: "scripts",
            severity: "note",
            file: value["file"].as_str().unwrap_or("").replace('\\', "/"),
            line: value["line"].as_u64().unwrap_or(0),
            column: value["column"].as_u64().unwrap_or(0),
            code: "server-value-open".to_string(),
            message: format!(
                "`@{{{}}}` is not typed, so nothing the script makes from it is checked: {}",
                value["expression"].as_str().unwrap_or(""),
                value["reason"].as_str().unwrap_or("")
            ),
            next: if value["scriptUnplaced"] == true {
                "move the script into the `html!` of a function written outside the closure, \
                 `@{…}` or `macro_rules!` it is in; a type on a `let` does not reach it; see \
                 \"Typed server values\" in docs/conventions/pulsepoint.md"
            } else {
                "give the value a type in Rust; see \"Typed server values\" in \
                 docs/conventions/pulsepoint.md"
            }
            .to_string(),
        });
    errors.chain(open).collect()
}

/// One problem per function written in more than one script, placed at its
/// second copy: the first is the one to keep.
pub(crate) fn duplicate_problems(found: &[duplicates::Duplicate]) -> Vec<Problem> {
    found
        .iter()
        .map(|duplicate| {
            let at = &duplicate.copies[1];
            Problem {
                step: "reuse",
                severity: "error",
                file: at.file.clone(),
                line: at.line as u64,
                column: at.column as u64,
                code: duplicates::CODE.to_string(),
                message: duplicate.message(),
                next: format!(
                    "write it once and use it in each place: cargo rahti explain {}",
                    duplicates::CODE
                ),
            }
        })
        .collect()
}

/// `running at http://…, 3 of 12 page route(s) loaded`.
pub(crate) fn server_detail(status: &Value) -> String {
    let at = format!("running at {}", status["url"].as_str().unwrap_or("?"));
    match &status["browser"]["coverage"] {
        coverage if coverage.is_object() => format!(
            "{at}, {} of {} page route(s) loaded",
            coverage["loaded"], coverage["pages"]
        ),
        _ => at,
    }
}

/// What a pass does not cover, when no page was loaded in a browser: the
/// build, the tests and the scripts passed, and no page is verified.
pub(crate) fn unverified(status: &Value) -> Option<String> {
    let next = "load each route in a browser and run `cargo rahti check` again";
    if status["running"] != true {
        return Some(format!(
            "No development server is running, so no page is verified in a browser: \
             `cargo rahti restart`, then {next}."
        ));
    }
    let coverage = &status["browser"]["coverage"];
    (coverage.is_object() && coverage["loaded"] == 0).then(|| {
        format!(
            "None of the {} page route(s) was loaded under this boot, so no page is verified \
             in a browser: {next}.",
            coverage["pages"]
        )
    })
}

/// What a running development server has to say: old source, pages that
/// were not painted and pages nothing loaded, as notes, and as errors what
/// its pages reported under this boot and what a route reported before the
/// last restart and has not answered since.
pub(crate) fn server_problems(status: &Value) -> Vec<Problem> {
    let problem = |file: String, code: &str, message: String, next: &str| Problem {
        step: "server",
        severity: if matches!(code, "browser" | "unresolved" | "jobs") {
            "error"
        } else {
            "note"
        },
        file,
        line: 0,
        column: 0,
        code: code.to_string(),
        message,
        next: next.to_string(),
    };
    let mut problems = Vec::new();
    let changed: Vec<&str> = status["changedFiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let stale = status["stale"] == true;
    if stale {
        problems.push(problem(
            changed.first().copied().unwrap_or("").replace('\\', "/"),
            "stale",
            format!(
                "the running server was built before {} file(s) changed: {}",
                changed.len(),
                changed.join(", ")
            ),
            "cargo rahti restart, then load each affected route",
        ));
    }
    // Everything a page reported but a warning: the same errors
    // `cargo rahti status` fails on, one per distinct error, at the Rust line
    // its code was written on when the record names one. When the server is
    // already stale (files changed since it booted), report those prior-boot
    // browser errors as notes so `cargo rahti check` validates the current
    // source before `cargo rahti restart`.
    for entry in status["browser"]["problems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["level"] != "warn")
    {
        let routes: Vec<&str> = entry["routes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let count = match entry["count"].as_u64() {
            Some(count) if count > 1 => format!(" ×{count}"),
            _ => String::new(),
        };
        // Code written in several files names no one place to open.
        let (file, line) = entry["at"][0]
            .as_str()
            .filter(|_| entry["atAmbiguous"] != true)
            .and_then(|at| at.rsplit_once(':'))
            .map_or((String::new(), 0), |(file, line)| {
                (file.to_string(), line.parse().unwrap_or(0))
            });
        let (code, next) = if stale {
            (
                "stale-browser",
                "recorded before the latest edits: run `cargo rahti restart` and reload the route",
            )
        } else {
            (
                "browser",
                "fix the cause, run `cargo rahti restart`, and load the route again; the whole \
                 record is in .rahti/dev.log",
            )
        };
        let mut found = problem(
            file,
            code,
            format!(
                "{} reported{count}: {}{}",
                routes.join(", "),
                entry["message"].as_str().unwrap_or(""),
                if entry["atAmbiguous"] == true {
                    crate::dev_server::written_at(entry)
                } else {
                    String::new()
                }
            ),
            next,
        );
        // The record names a line and no column: the line's start.
        found.line = line;
        found.column = u64::from(line > 0);
        problems.push(found);
    }
    for route in status["browser"]["unresolved"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for carried in route["problems"].as_array().into_iter().flatten() {
            let count = match carried["count"].as_u64() {
                Some(count) if count > 1 => format!(" ×{count}"),
                _ => String::new(),
            };
            let at = carried["at"]
                .as_array()
                .and_then(|at| at.first())
                .and_then(Value::as_str)
                .map(|at| format!(" (at {at})"))
                .unwrap_or_default();
            let (code, next) = if stale {
                (
                    "stale-browser",
                    "recorded before the latest edits: run `cargo rahti restart` and reload the route",
                )
            } else {
                (
                    "unresolved",
                    "load the route: it passes once it loads under this boot with no error",
                )
            };
            problems.push(problem(
                String::new(),
                code,
                format!(
                    "{} reported an error before the last restart and has not been loaded \
                     since{count}: {}{at}",
                    route["route"].as_str().unwrap_or("a page"),
                    carried["message"].as_str().unwrap_or("")
                ),
                next,
            ));
        }
    }
    for err in status["serverErrors"].as_array().into_iter().flatten() {
        let (code, next) = if stale {
            (
                "stale-browser",
                "recorded before the latest edits: run `cargo rahti restart` and retry",
            )
        } else {
            (
                "server",
                "fix the backend cause, run `cargo rahti restart`, and retry; the full record is in .rahti/dev.log",
            )
        };
        let url = err["url"].as_str().unwrap_or("");
        let msg = err["message"].as_str().unwrap_or("");
        let summary = if url.is_empty() {
            format!("server recorded an error: {msg}")
        } else {
            format!("{url} recorded a server error: {msg}")
        };
        problems.push(problem(String::new(), code, summary, next));
    }
    for note in status["browser"]["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(status["performanceNotes"].as_array().into_iter().flatten())
        .chain(status["serverNotes"].as_array().into_iter().flatten())
    {
        problems.push(problem(
            String::new(),
            note["code"].as_str().unwrap_or("no-frame"),
            note["message"].as_str().unwrap_or("").to_string(),
            note["next"].as_str().unwrap_or(""),
        ));
    }
    if let Some(error) = status["jobs"]["storeError"].as_str() {
        problems.push(problem(
            String::new(),
            "jobs",
            format!("the job store failed: {error}"),
            "apply the job migrations; see docs/conventions/background-jobs.md",
        ));
    }
    problems
}
