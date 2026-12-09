//! Reading a running development server from outside it.
//!
//! An agent's first question after an edit is whether the server is running
//! that edit. The server cannot answer alone, because it does not know what
//! changed on disk, and the source tree cannot answer alone, because it does
//! not know what is running. This module joins them.
//!
//! `cargo rahti status`, `cargo rahti restart` and the MCP tools all read
//! through here, so the three cannot disagree about what "stale" means. It
//! reads `.rahti/` and file timestamps, and never `.env`.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

/// Written by a dev server once it can be reached.
pub const INFO_PATH: &str = ".rahti/dev-server.json";
/// Browser and backend diagnostics for the current boot.
pub const LOG_PATH: &str = ".rahti/dev.log";
/// A detached server's standard output.
pub const SERVER_LOG_PATH: &str = ".rahti/dev-server.log";

const TOKEN_HEADER: &str = "x-rahti-dev-token";
const STATUS_PATH: &str = "/__rahti/dev/status";
const SHUTDOWN_PATH: &str = "/__rahti/dev/shutdown";
const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_RESPONSE: u64 = 1024 * 1024;
const MAX_CHANGED_FILES: usize = 20;
const MAX_BROWSER_PROBLEMS: usize = 20;
/// The most recent calls a simulated native bridge recorded, kept.
const MAX_NATIVE_CALLS: usize = 20;

/// What a dev server wrote about itself. The token never leaves this type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    pub pid: u64,
    pub url: String,
    pub address: String,
    pub boot: String,
    pub started_at_ms: u64,
    token: String,
}

pub fn read_info(root: &Path) -> Option<ServerInfo> {
    let text = fs::read_to_string(root.join(INFO_PATH)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    Some(ServerInfo {
        pid: value.get("pid")?.as_u64()?,
        url: value.get("url")?.as_str()?.to_string(),
        address: value.get("address")?.as_str()?.to_string(),
        boot: value.get("boot")?.as_str()?.to_string(),
        started_at_ms: value.get("startedAtMs")?.as_u64()?,
        token: value.get("token")?.as_str()?.to_string(),
    })
}

/// The server's own account of itself, or `None` when nothing answers as the
/// boot the file names: a stale file from a crash, or another program that
/// took the port.
pub fn live_status(info: &ServerInfo) -> Option<Value> {
    let (status, body) = request(info, "GET", STATUS_PATH).ok()?;
    if status != 200 {
        return None;
    }
    let value: Value = serde_json::from_str(&body).ok()?;
    (value.get("boot").and_then(Value::as_str) == Some(info.boot.as_str())).then_some(value)
}

/// Ask a server to stop the way Ctrl+C does. Answers the HTTP status.
pub fn request_shutdown(info: &ServerInfo) -> Result<u16, String> {
    request(info, "POST", SHUTDOWN_PATH).map(|(status, _)| status)
}

/// One HTTP/1.1 exchange over a plain socket. The server is on this machine
/// and speaks fixed-length bodies, so an HTTP client would be a dependency in
/// every project that enables MCP for the sake of thirty lines.
fn request(info: &ServerInfo, method: &str, path: &str) -> Result<(u16, String), String> {
    let address = info
        .address
        .to_socket_addrs()
        .map_err(|error| error.to_string())?
        .next()
        .ok_or_else(|| format!("{} is not an address", info.address))?;
    let mut stream =
        TcpStream::connect_timeout(&address, TIMEOUT).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(TIMEOUT)))
        .map_err(|error| error.to_string())?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\n{TOKEN_HEADER}: {}\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n",
        info.address, info.token
    );
    stream
        .write_all(head.as_bytes())
        .map_err(|error| error.to_string())?;

    let mut raw = Vec::new();
    stream
        .take(MAX_RESPONSE)
        .read_to_end(&mut raw)
        .map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or("the server's answer was not HTTP")?;
    let body = text
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    Ok((status, body))
}

/// Source files edited since `since_ms`, newest first. `public/` is absent on
/// purpose: a running server serves those files live.
pub fn changed_since(root: &Path, since_ms: u64) -> Vec<String> {
    let mut changed = Vec::new();
    collect_changed(root, &root.join("src"), since_ms, &mut changed);
    for file in ["Cargo.toml", "rahti.config.json", ".env", "build.rs"] {
        let path = root.join(file);
        if let Some(modified) = modified_ms(&path)
            && modified > since_ms
        {
            changed.push((modified, file.to_string()));
        }
    }
    changed.sort();
    changed.reverse();
    changed
        .into_iter()
        .map(|(_, file)| file)
        .take(MAX_CHANGED_FILES)
        .collect()
}

fn collect_changed(root: &Path, dir: &Path, since_ms: u64, out: &mut Vec<(u64, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path: PathBuf = entry.path();
        if path.is_dir() {
            collect_changed(root, &path, since_ms, out);
        } else if let Some(modified) = modified_ms(&path)
            && modified > since_ms
        {
            let relative = path.strip_prefix(root).unwrap_or(&path);
            out.push((modified, relative.to_string_lossy().replace('\\', "/")));
        }
    }
}

fn modified_ms(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    let elapsed = modified.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(elapsed.as_millis()).ok()
}

/// What one route did under a boot.
#[derive(Default)]
struct RouteSeen {
    loads: u64,
    errors: u64,
    warnings: u64,
    last_load_ms: u64,
    /// `document.visibilityState` at the last load, when the page said.
    visibility: Option<String>,
    /// Whether an animation frame has run since the last load.
    frame: bool,
}

/// What browsers reported to this boot: which routes really loaded, whether
/// each was shown, and what went wrong on each. Only entries from `boot`
/// count, so an old error cannot fail a new server and an old load cannot
/// prove one.
pub fn browser_report(root: &Path, boot: Option<&str>) -> Value {
    let text = fs::read_to_string(root.join(LOG_PATH)).unwrap_or_default();

    let mut routes: BTreeMap<String, RouteSeen> = BTreeMap::new();
    let mut problems = Vec::new();
    let mut native = Vec::new();
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("kind").and_then(Value::as_str) != Some("browser")
            || boot.is_some_and(|boot| entry.get("boot").and_then(Value::as_str) != Some(boot))
        {
            continue;
        }
        let level = entry
            .get("level")
            .and_then(Value::as_str)
            .unwrap_or("error");
        let url = entry.get("url").and_then(Value::as_str).unwrap_or("");
        let at = entry
            .get("receivedAtMs")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        // What a page asked a simulated native bridge for: evidence, like a
        // load, and never a problem.
        if level == "native" {
            native.push(json!({
                "route": route_of(url),
                "message": entry.get("message"),
                "atMs": at,
            }));
            continue;
        }
        let route = routes.entry(route_of(url).to_string()).or_default();
        match level {
            "load" => {
                route.loads += 1;
                route.last_load_ms = route.last_load_ms.max(at);
                route.visibility = entry
                    .get("visibility")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                route.frame = false;
            }
            "frame" => route.frame = true,
            "warn" => route.warnings += 1,
            _ => route.errors += 1,
        }
        if level != "load" && level != "frame" {
            problems.push(json!({
                "level": level,
                "route": route_of(url),
                "message": entry.get("message"),
                "file": entry.get("file"),
                "atMs": at,
            }));
        }
    }

    let errors: u64 = routes.values().map(|route| route.errors).sum();
    let warnings: u64 = routes.values().map(|route| route.warnings).sum();
    let skipped = problems.len().saturating_sub(MAX_BROWSER_PROBLEMS);
    let notes: Vec<Value> = routes
        .iter()
        .filter_map(|(path, route)| unpainted_note(path, route))
        .collect();
    json!({
        "boot": boot,
        "routes": routes
            .iter()
            .map(|(path, route)| json!({
                "route": path,
                "loads": route.loads,
                "errors": route.errors,
                "warnings": route.warnings,
                "lastLoadAtMs": route.last_load_ms,
                "visibility": route.visibility,
                "animationFrame": route.visibility.as_ref().map(|_| route.frame),
            }))
            .collect::<Vec<_>>(),
        "errors": errors,
        "warnings": warnings,
        "problems": problems.split_off(skipped),
        "notes": notes,
        "native": native.split_off(native.len().saturating_sub(MAX_NATIVE_CALLS)),
        "note": "A route that is not listed was never opened under this boot: no errors there proves nothing.",
    })
}

/// The note for a route whose last load has had no animation frame: the page
/// was not being painted, so what was tested there was not what a person sees.
/// A load that did not say whether it was visible is not judged.
fn unpainted_note(path: &str, route: &RouteSeen) -> Option<Value> {
    let visibility = route.visibility.as_deref()?;
    if route.frame {
        return None;
    }
    let (code, message) = if visibility == "hidden" {
        (
            "hidden",
            "the page was hidden while loaded, and no animation frame has run since: nothing \
             scheduled on a frame ran, so what was tested here is not what a visitor sees",
        )
    } else {
        (
            "no-frame",
            "no animation frame has run since the page loaded: it is not being painted, so \
             nothing scheduled on a frame ran",
        )
    };
    Some(json!({
        "code": code,
        "route": path,
        "message": message,
        "next": "show the page, reload it, and test again",
    }))
}

/// `http://localhost:3000/todo?x=1#y` to `/todo`.
fn route_of(url: &str) -> &str {
    let path = url
        .split_once("://")
        .map(|(_, rest)| rest.find('/').map_or("/", |at| &rest[at..]))
        .unwrap_or(url);
    path.split(['?', '#']).next().unwrap_or(path)
}

/// Everything an agent needs to decide its next step, with no secrets in it.
///
/// `ok` is the verdict `cargo rahti status` exits with, and `failures` is why
/// it is false. `notes` are said and never change the verdict.
pub fn status(root: &Path) -> Value {
    let info = read_info(root);
    let live = info.as_ref().and_then(live_status);
    let scripts = crate::script_check::report(root);
    let build_output = crate::build_output::report(root);
    let limit = crate::build_output::warn_bytes(root);
    let mut notes = Vec::new();
    notes.extend(crate::build_output::note(&build_output, limit));
    let Some((info, live)) = info.zip(live) else {
        let mut report = json!({
            "running": false,
            "stale": false,
            "changedFiles": [],
            "scripts": scripts,
            "buildOutput": build_output,
            "notes": notes,
            "next": "Start the server with `cargo rahti restart`.",
        });
        judge(&mut report);
        return report;
    };

    let changed = changed_since(root, info.started_at_ms);
    let stale = !changed.is_empty();
    let browser = browser_report(root, Some(&info.boot));
    notes.extend(browser["notes"].as_array().into_iter().flatten().cloned());
    let mut report = json!({
        "running": true,
        "url": info.url,
        "pid": info.pid,
        "boot": info.boot,
        "startedAtMs": info.started_at_ms,
        "stale": stale,
        "changedFiles": changed,
        "browser": browser,
        "jobs": live.get("jobs"),
        "scripts": scripts,
        "buildOutput": build_output,
        "notes": notes,
    });
    judge(&mut report);
    let next = match report["failures"][0]["code"].as_str() {
        Some("stale") => {
            "The server is running old code. Run `cargo rahti restart`, then load the affected routes."
        }
        Some("scripts") => {
            "The server is running the current source, but the scripts have type errors (see \
             `scripts`). Fix them, then run `cargo rahti status` again."
        }
        Some("browser") => {
            "The server is running the current source, and a page it served reported an error \
             (see `browser.problems`). Fix the cause, run `cargo rahti restart`, and load the \
             route again."
        }
        Some("jobs") => {
            "The server is running the current source, but its job store failed (see \
             `jobs.storeError`). Apply the job migrations, then run `cargo rahti restart`."
        }
        _ => "The server is running the current source. Load the affected routes to verify them.",
    };
    report["next"] = json!(next);
    report
}

/// Write the verdict into a status report: `failures`, each with a `code`
/// and a `message`, and `ok`, which is true exactly when there are none.
///
/// This is the whole exit-code contract of `cargo rahti status`. A failure is
/// no server, a server running older source, a script type error, an error a
/// loaded page reported under this boot, or a job store that failed. A note —
/// the size of the build output, a page that was hidden — is never one.
pub fn judge(report: &mut Value) {
    let mut failures = Vec::new();
    let mut fail = |code: &str, message: String| {
        failures.push(json!({ "code": code, "message": message }));
    };
    if report["running"] != true {
        fail(
            "not-running",
            "no development server is running".to_string(),
        );
    }
    if report["stale"] == true {
        fail(
            "stale",
            "the server was built before the source last changed".to_string(),
        );
    }
    if report["scripts"]["status"] == "failed" {
        fail(
            "scripts",
            format!(
                "the scripts have {} type error(s)",
                report["scripts"]["errorCount"]
            ),
        );
    }
    let errors = report["browser"]["errors"].as_u64().unwrap_or(0);
    if errors > 0 {
        fail(
            "browser",
            format!("{errors} error(s) reported by pages loaded under this boot"),
        );
    }
    if let Some(error) = report["jobs"]["storeError"].as_str() {
        fail("jobs", format!("the job store failed: {error}"));
    }
    report["ok"] = json!(failures.is_empty());
    report["failures"] = json!(failures);
}

#[cfg(test)]
#[path = "tests/dev_server.rs"]
mod tests;
