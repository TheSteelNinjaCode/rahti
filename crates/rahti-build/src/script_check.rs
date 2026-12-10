//! Type-checking the project's browser scripts.
//!
//! A script under `public/js/` that starts with `// @ts-check` is checked
//! against `jsconfig.json` by an editor as it is typed, and by nothing else:
//! the Rust build never reads it, and a JSDoc type error never reaches the
//! browser, so it never reaches `.rahti/dev.log` either. An agent that works
//! from `cargo rahti restart` and `status` would never see one.
//!
//! A template's `<script>` is checked with them. Each is written to
//! `.rahti/check/` as the function the runtime runs it as (see
//! `template_scripts`), `jsconfig.json` includes that directory, and an error
//! found there is reported on the Rust file, line and column it was written
//! at.
//!
//! This runs the TypeScript compiler the way an editor does and keeps what it
//! said in `.rahti/script-check.json`, so `cargo rahti restart`, `status` and
//! the MCP `server_status` tool all report the same errors. TypeScript is the
//! project's own `node_modules/.bin/tsc` when there is one, otherwise a `tsc`
//! on `PATH`; it is never downloaded. Without it the check fails, saying how
//! to install it: a project with a `jsconfig.json` asked for its scripts to
//! be checked, and "skipped" would read as nothing being wrong.

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Where the last check's result is kept.
pub const RECORD_PATH: &str = ".rahti/script-check.json";
/// The TypeScript project the scaffold writes.
pub const CONFIG_PATH: &str = "jsconfig.json";
/// The server contracts the build declares, which a script is checked against.
pub const CONTRACTS_PATH: &str = ".rahti/contracts.d.ts";
const SCRIPT_EXTENSIONS: &[&str] = &["js", "mjs", "cjs", "ts", "mts", "cts"];

const INSTALL_HINT: &str = "TypeScript is not installed, so the scripts in templates and in \
     public/js cannot be type-checked. Install it with `npm install --global typescript`, or \
     `npm install --save-dev typescript` in the project, then run `cargo rahti status`.";

/// The version of the checker a record was written by.
const CHECKER: &str = env!("CARGO_PKG_VERSION");
/// What `jsconfig.json` has to include for a template's script to be checked.
const TEMPLATES_INCLUDE: &str = ".rahti/check/*.js";

/// Check the scripts now, record the result, and return it.
pub fn run(root: &Path) -> Value {
    let result = check(root);
    if let Some(parent) = root.join(RECORD_PATH).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(root.join(RECORD_PATH), result.to_string());
    with_staleness(root, result)
}

/// The last recorded result, without running anything. `stale` says a script
/// or `jsconfig.json` changed after it was taken, so it may no longer hold.
pub fn report(root: &Path) -> Value {
    if !root.join(CONFIG_PATH).is_file() {
        return skipped(format!(
            "{CONFIG_PATH} is absent, so there is nothing to check."
        ));
    }
    let recorded = fs::read_to_string(root.join(RECORD_PATH))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    match recorded {
        Some(result) => with_staleness(root, result),
        None => json!({
            "status": "unchecked",
            "stale": true,
            "errorCount": 0,
            "errors": [],
            "next": "Run `cargo rahti status` to type-check the scripts.",
        }),
    }
}

fn check(root: &Path) -> Value {
    if !root.join(CONFIG_PATH).is_file() {
        return skipped(format!(
            "{CONFIG_PATH} is absent, so there is nothing to check."
        ));
    }
    let Some(tsc) = find_tsc(root) else {
        return unchecked(INSTALL_HINT.to_string());
    };
    let checked_at = now_ms();
    let scripts = crate::template_scripts::write(root);
    // A `jsconfig.json` that does not take the directory in leaves every
    // template unchecked, and a clean result would say otherwise.
    let included = fs::read_to_string(root.join(CONFIG_PATH))
        .is_ok_and(|config| config.contains(TEMPLATES_INCLUDE));

    // The compiler is a pure function of what it reads. When the last check
    // passed and read exactly this, its answer still stands: most restarts
    // follow an edit to Rust that no script, binding or contract felt.
    let inputs = inputs(root, &tsc);
    let stands = fs::read_to_string(root.join(RECORD_PATH))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|last| last["status"] == "passed" && last["inputs"] == inputs.as_str());
    if stands && (included || scripts.is_empty()) {
        return passed_or_failed(root, &tsc, &scripts, checked_at, &inputs, Vec::new());
    }

    let output = Command::new(&tsc)
        .args(["-p", CONFIG_PATH, "--pretty", "false", "--noEmit"])
        .current_dir(root)
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => return unchecked(format!("cannot run {}: {error}", tsc.display())),
    };
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let mut errors = parse(&text);
    for error in &mut errors {
        locate(error, &scripts);
    }
    // One place in a template can stand in several checked functions — a
    // binding a block reads twice, a script its fragment repeats — and tsc
    // reports each copy. Once located they are one error.
    let mut seen = std::collections::HashSet::new();
    errors.retain(|error| seen.insert(error.to_string()));
    if !output.status.success() && errors.is_empty() {
        // Something tsc could not place in a file: a broken config, a crash.
        let message = text.lines().take(10).collect::<Vec<_>>().join("\n");
        errors.push(json!({
            "file": CONFIG_PATH,
            "line": 0,
            "column": 0,
            "code": "",
            "message": if message.trim().is_empty() {
                format!("tsc exited with {}", output.status)
            } else {
                message
            },
        }));
    }
    if !included && !scripts.is_empty() {
        errors.push(json!({
            "file": CONFIG_PATH,
            "line": 0,
            "column": 0,
            "code": "",
            "message": format!(
                "the {} `<script>`s in this project's templates were not type-checked: add \
                 \"{TEMPLATES_INCLUDE}\" to `include`",
                scripts.len()
            ),
        }));
    }
    passed_or_failed(root, &tsc, &scripts, checked_at, &inputs, errors)
}

/// The record of a check that ran, or of one whose last answer still stands.
fn passed_or_failed(
    root: &Path,
    tsc: &Path,
    scripts: &[crate::template_scripts::Script],
    checked_at: u64,
    inputs: &str,
    errors: Vec<Value>,
) -> Value {
    // Every error is listed: an agent that is shown the first fifty fixes
    // fifty and is told about the next fifty.
    let count = errors.len();
    let open: Vec<Value> = scripts
        .iter()
        .flat_map(|script| {
            script.open_values.iter().map(|value| {
                json!({
                    "file": script.file,
                    "line": value.line,
                    "column": value.column,
                    "expression": value.expression,
                    "name": value.why.name,
                    "boundLine": value.why.bound_line,
                    "reason": value.why.reason,
                    // No `let` can type a value of a script that is not in
                    // a function's own template: the script has to move.
                    "scriptUnplaced": value.why.unplaced,
                })
            })
        })
        .collect();
    json!({
        "status": if count == 0 { "passed" } else { "failed" },
        "checkedAtMs": checked_at,
        "checker": CHECKER,
        // What the compiler read, as one hash: a later check that would read
        // the same reuses a pass instead of running the compiler again.
        "inputs": inputs,
        "tool": tsc.strip_prefix(root).unwrap_or(tsc).to_string_lossy().replace('\\', "/"),
        "templateScripts": scripts.len(),
        "markupBindings": scripts.iter().map(|script| script.markup).sum::<usize>(),
        // Components that declare a `Props` type, and the props handed to
        // their tags that were checked against it.
        "componentProps": {
            "declared": scripts.iter().filter(|script| script.declares_props).count(),
            "checked": scripts.iter().map(|script| script.checked_props).sum::<usize>(),
        },
        // A server value the source does not plainly type is `any`: the
        // counts say how much of the scripts' input the check could follow,
        // and each open value says where it is written and why it is open.
        "serverValues": {
            "typed": scripts.iter().map(|script| script.typed_values).sum::<usize>(),
            "open": open.len(),
            "openValues": open,
        },
        "errorCount": count,
        "errors": errors,
    })
}

/// Everything the compiler reads, as one hash: its own identity, the
/// project's `jsconfig.json`, the server contracts, every template script as
/// written for the check, and every script under the public directory.
fn inputs(root: &Path, tsc: &Path) -> String {
    let mut files = vec![root.join(CONFIG_PATH), root.join(CONTRACTS_PATH)];
    collect_files(
        &root.join(crate::template_scripts::DIR),
        &["js"],
        &mut files,
    );
    collect_files(&root.join(public_dir(root)), SCRIPT_EXTENSIONS, &mut files);
    files.sort();

    let mut material = Vec::new();
    // A compiler that was replaced may answer differently.
    material.extend_from_slice(tsc.to_string_lossy().as_bytes());
    material.extend_from_slice(&modified_ms(tsc).unwrap_or(0).to_le_bytes());
    for file in files {
        let name = file.strip_prefix(root).unwrap_or(&file).to_string_lossy();
        let bytes = fs::read(&file).unwrap_or_default();
        material.extend_from_slice(name.replace('\\', "/").as_bytes());
        material.push(0);
        material.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        material.extend_from_slice(&bytes);
    }
    crate::sha256::hex(&material)
}

fn collect_files(dir: &Path, extensions: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, extensions, out);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extensions.contains(&extension))
        {
            out.push(path);
        }
    }
}

/// An error in a file written for a template's script is an error in the
/// template: its place becomes the Rust file, line and column.
fn locate(error: &mut Value, scripts: &[crate::template_scripts::Script]) {
    let Some(script) = scripts
        .iter()
        .find(|script| error["file"] == script.generated.as_str())
    else {
        return;
    };
    let (line, column) = script.source_position(
        error["line"].as_u64().unwrap_or(0),
        error["column"].as_u64().unwrap_or(0),
    );
    error["checked"] = json!(script.generated);
    error["file"] = json!(script.file);
    error["line"] = json!(line);
    error["column"] = json!(column);
}

/// The scripts could not be checked at all, which is a failure: a project
/// with a `jsconfig.json` asked for the check, and a result that only said
/// "skipped" would read as nothing being wrong.
fn unchecked(reason: String) -> Value {
    json!({
        "status": "failed",
        "checkedAtMs": now_ms(),
        "tool": Value::Null,
        "errorCount": 1,
        "errors": [{
            "file": CONFIG_PATH,
            "line": 0,
            "column": 0,
            "code": "",
            "message": reason,
        }],
    })
}

fn skipped(reason: String) -> Value {
    json!({
        "status": "skipped",
        "stale": false,
        "errorCount": 0,
        "errors": [],
        "reason": reason,
    })
}

fn with_staleness(root: &Path, mut result: Value) -> Value {
    if result["status"] == "skipped" {
        result["stale"] = json!(false);
        return result;
    }
    let checked_at = result["checkedAtMs"].as_u64().unwrap_or(0);
    // A record another version of the checker wrote says nothing about what
    // this one would find: what is checked changes between releases while
    // no file in the project does.
    let stale = result["checker"] != CHECKER
        || newest_script_ms(root).is_some_and(|newest| newest > checked_at);
    result["stale"] = json!(stale);
    let in_template = result["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|error| {
            error["file"]
                .as_str()
                .is_some_and(|file| file.ends_with(".rs"))
        });
    result["next"] = json!(match (result["status"].as_str(), stale) {
        (Some("failed"), _) if result["tool"].is_null() =>
            "The scripts were not type-checked. Install TypeScript, then run `cargo rahti status`.",
        (_, true) => "A script changed after this check. Run `cargo rahti status` to check again.",
        (Some("failed"), false) if in_template =>
            "Fix these type errors. One in a `.rs` file is in that template's `<script>`: run \
             `cargo rahti restart` after fixing it. One in public/js needs no restart: \
             `cargo rahti status` checks again.",
        (Some("failed"), false) =>
            "Fix these type errors. public/js is served live, so no restart is needed: \
             `cargo rahti status` checks again.",
        _ => "The scripts type-check.",
    });
    result
}

/// `file(line,col): error TS1234: message`, one per line, as `tsc --pretty
/// false` writes them. An indented line continues the message before it, and
/// a line with no location is an error about the project itself.
pub fn parse(output: &str) -> Vec<Value> {
    let mut errors: Vec<Value> = Vec::new();
    for line in output.lines() {
        if line.starts_with(' ') && !line.trim().is_empty() {
            if let Some(last) = errors.last_mut() {
                let message = format!(
                    "{}\n{}",
                    last["message"].as_str().unwrap_or(""),
                    line.trim()
                );
                last["message"] = json!(message);
            }
            continue;
        }
        if let Some(error) = parse_located(line) {
            errors.push(error);
        } else if let Some(rest) = line.strip_prefix("error ")
            && let Some((code, message)) = rest.split_once(": ")
        {
            errors.push(json!({
                "file": CONFIG_PATH,
                "line": 0,
                "column": 0,
                "code": code,
                "message": message,
            }));
        }
    }
    errors
}

fn parse_located(line: &str) -> Option<Value> {
    let (location, rest) = line.split_once("): ")?;
    let (file, position) = location.rsplit_once('(')?;
    let (row, column) = position.split_once(',')?;
    let rest = rest.strip_prefix("error ")?;
    let (code, message) = rest.split_once(": ")?;
    Some(json!({
        "file": file.replace('\\', "/"),
        "line": row.parse::<u64>().ok()?,
        "column": column.parse::<u64>().ok()?,
        "code": code,
        "message": message,
    }))
}

/// The project's own TypeScript, then one on `PATH`.
pub fn find_tsc(root: &Path) -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["tsc.cmd", "tsc.exe"]
    } else {
        &["tsc"]
    };
    let local = root.join("node_modules").join(".bin");
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::iter::once(local)
        .chain(std::env::split_paths(&path))
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// The newest modification among `jsconfig.json`, the generated contract
/// declarations, the scripts under the public directory, and the Rust files
/// a template's script is written in.
fn newest_script_ms(root: &Path) -> Option<u64> {
    let mut newest =
        modified_ms(&root.join(CONFIG_PATH)).max(modified_ms(&root.join(CONTRACTS_PATH)));
    walk(&root.join(public_dir(root)), SCRIPT_EXTENSIONS, &mut newest);
    walk(&root.join("src"), &["rs"], &mut newest);
    newest
}

pub(crate) fn public_dir(root: &Path) -> String {
    fs::read_to_string(root.join("rahti.config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|config| config["app"]["public"].as_str().map(str::to_string))
        .unwrap_or_else(|| "public".to_string())
}

fn walk(dir: &Path, extensions: &[&str], newest: &mut Option<u64>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, extensions, newest);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extensions.contains(&extension))
            && let Some(modified) = modified_ms(&path)
        {
            *newest = Some(newest.map_or(modified, |known| known.max(modified)));
        }
    }
}

fn modified_ms(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    u64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
#[path = "tests/script_check.rs"]
mod tests;
