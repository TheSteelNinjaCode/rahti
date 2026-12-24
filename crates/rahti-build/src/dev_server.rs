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
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Written by a dev server once it can be reached.
pub const INFO_PATH: &str = ".rahti/dev-server.json";
/// Browser and backend diagnostics for the current boot.
pub const LOG_PATH: &str = ".rahti/dev.log";
/// A detached server's standard output.
pub const SERVER_LOG_PATH: &str = ".rahti/dev-server.log";

const TOKEN_HEADER: &str = "x-rahti-dev-token";
const STATUS_PATH: &str = "/__rahti/dev/status";
const SHUTDOWN_PATH: &str = "/__rahti/dev/shutdown";
const BUILD_PATH: &str = "/__rahti/dev/build";
const PATCH_PATH: &str = "/__rahti/dev/patch";
const DELAY_PATH: &str = "/__rahti/dev/database-delay";
const SESSION_STATUS_PATH: &str = "/__rahti/dev/session";
const SESSION_REQUEST_PATH: &str = "/__rahti/dev/session/request";
const SESSION_MINT_PATH: &str = "/__rahti/dev/session/mint";
const SESSION_REVOKE_PATH: &str = "/__rahti/dev/session/revoke";
const TIMEOUT: Duration = Duration::from_secs(5);
/// How long to wait for this machine to take a connection. The system takes
/// it for a program that listens, however busy, in well under a millisecond.
/// Windows retries a port nobody listens on for two seconds before it says so.
const LOCAL_CONNECT: Duration = Duration::from_millis(250);
const MAX_RESPONSE: u64 = 1024 * 1024;
const MAX_CHANGED_FILES: usize = 20;
/// The most distinct errors, and the most distinct warnings, a report lists.
const MAX_BROWSER_PROBLEMS: usize = 20;
/// The longest headline a problem is listed with.
const MAX_HEADLINE: usize = 400;
/// The most stack frames a problem is listed with.
const MAX_FRAMES: usize = 3;
/// The most routes a note names before it counts the rest.
const MAX_LISTED_ROUTES: usize = 12;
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
    let (status, body) = request(info, "GET", STATUS_PATH, "").ok()?;
    if status != 200 {
        return None;
    }
    let value: Value = serde_json::from_str(&body).ok()?;
    (value.get("boot").and_then(Value::as_str) == Some(info.boot.as_str())).then_some(value)
}

/// The most of a server's log read for the line it crashed with.
const CRASH_TAIL: u64 = 16 * 1024;

/// What the last server's process ended with, when it aborted: a stack
/// overflow or an allocation that failed, which no handler can catch. Its own
/// words, from the log it wrote; `None` for a server that was stopped, that
/// is running, or that wrote to a terminal instead of the log.
pub fn crash(root: &Path) -> Option<String> {
    // A clean stop removes the file, so one that stands is a server that
    // runs or that ended without stopping.
    let info = read_info(root)?;
    let mut log = fs::File::open(root.join(SERVER_LOG_PATH)).ok()?;
    let metadata = log.metadata().ok()?;
    let written = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    if (written.as_millis() as u64) < info.started_at_ms {
        return None;
    }
    let from = metadata.len().saturating_sub(CRASH_TAIL);
    std::io::Seek::seek(&mut log, std::io::SeekFrom::Start(from)).ok()?;
    let mut tail = Vec::new();
    log.read_to_end(&mut tail).ok()?;
    let tail = String::from_utf8_lossy(&tail);
    let line = tail.lines().rev().take(8).find(|line| {
        (line.starts_with("thread '") && line.ends_with("has overflowed its stack"))
            || (line.starts_with("memory allocation of ") && line.ends_with(" failed"))
    })?;
    Some(line.chars().take(MAX_HEADLINE).collect())
}

/// Ask a server to stop the way Ctrl+C does. Answers the HTTP status.
pub fn request_shutdown(info: &ServerInfo) -> Result<u16, String> {
    request(info, "POST", SHUTDOWN_PATH, "").map(|(status, _)| status)
}

/// What a build of the next server is doing, for [`report_build`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildState {
    /// The build started.
    Building,
    /// The source did not compile: the pages show the compiler's output.
    Failed,
    /// The build ended and the server stays: the pages show nothing.
    Finished,
}

/// Tell a running server what the build of its replacement is doing, so the
/// pages it has open can show it. `output` is the compiler's own text for a
/// failed build. Answers the HTTP status.
pub fn report_build(info: &ServerInfo, state: BuildState, output: &str) -> Result<u16, String> {
    let state = match state {
        BuildState::Building => "building",
        BuildState::Failed => "failed",
        BuildState::Finished => "ok",
    };
    let body = json!({ "state": state, "message": output }).to_string();
    request(info, "POST", BUILD_PATH, &body).map(|(status, _)| status)
}

/// Hand a running server a template patch from [`crate::hot::plan`]. Answers
/// the HTTP status, and with a refusal the server's reason: `205` when pages
/// render differently now, `204` when the edit changed nothing they render,
/// `409` when the patch does not fit what the server was compiled from.
pub fn send_patch(info: &ServerInfo, patch: &Value) -> Result<(u16, String), String> {
    request(info, "POST", PATCH_PATH, &patch.to_string())
}

/// Make each trip to the database take `ms` longer on a running server, or
/// end that with 0. Answers what was measured since the last call.
pub fn simulate_delay(info: &ServerInfo, ms: u64) -> Result<Value, String> {
    let (status, body) = request(info, "POST", DELAY_PATH, &ms.to_string())?;
    if status != 200 {
        return Err(format!(
            "the server answered HTTP {status}: {}",
            body.trim()
        ));
    }
    serde_json::from_str(&body).map_err(|error| error.to_string())
}

/// Current dev browser-session handoff state (`active`, `pending`, `lastDecision`).
pub fn session_status(info: &ServerInfo) -> Result<Value, String> {
    let (status, body) = request(info, "GET", SESSION_STATUS_PATH, "")?;
    if status != 200 {
        return Err(format!(
            "dev server answered HTTP {status} for session status"
        ));
    }
    serde_json::from_str(&body).map_err(|error| format!("invalid session status JSON: {error}"))
}

/// Ask open browser tabs (and the fallback approval URL) to share the user's
/// current dev session for `paths`.
pub fn request_session(info: &ServerInfo, paths: &[String]) -> Result<Value, String> {
    let payload = json!({ "paths": paths }).to_string();
    let (status, body) = request(info, "POST", SESSION_REQUEST_PATH, &payload)?;
    if status != 200 {
        return Err(format!(
            "dev server answered HTTP {status} for session request: {}",
            body.trim()
        ));
    }
    serde_json::from_str(&body).map_err(|error| format!("invalid session request JSON: {error}"))
}

/// Mint a single-use, short-lived redeem path for the local headless browser.
pub fn mint_session(info: &ServerInfo) -> Result<Value, String> {
    let (status, body) = request(info, "POST", SESSION_MINT_PATH, "")?;
    if status != 200 {
        return Err(format!(
            "dev server answered HTTP {status} when minting browser session: {}",
            body.trim()
        ));
    }
    serde_json::from_str(&body).map_err(|error| format!("invalid session mint JSON: {error}"))
}

/// Revoke any active or pending dev browser-session handoff.
pub fn revoke_session(info: &ServerInfo) -> Result<u16, String> {
    request(info, "POST", SESSION_REVOKE_PATH, "").map(|(status, _)| status)
}

/// One HTTP/1.1 exchange over a plain socket. The server is on this machine
/// and speaks fixed-length bodies, so an HTTP client would be a dependency in
/// every project that enables MCP for the sake of thirty lines.
fn request(
    info: &ServerInfo,
    method: &str,
    path: &str,
    body: &str,
) -> Result<(u16, String), String> {
    let address = info
        .address
        .to_socket_addrs()
        .map_err(|error| error.to_string())?
        .next()
        .ok_or_else(|| format!("{} is not an address", info.address))?;
    let patience = if address.ip().is_loopback() {
        LOCAL_CONNECT
    } else {
        TIMEOUT
    };
    let mut stream =
        TcpStream::connect_timeout(&address, patience).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(TIMEOUT)))
        .map_err(|error| error.to_string())?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\n{TOKEN_HEADER}: {}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n",
        info.address,
        info.token,
        body.len()
    );
    stream
        .write_all(format!("{head}{body}").as_bytes())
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

/// What the running server was compiled from, as the command that started it
/// recorded it.
pub const COMPILED_PATH: &str = ".rahti/dev-compiled.json";

/// The packages beside the project's own that its server is built from: the
/// others of its workspace, and those it depends on by path. A server that no
/// `cargo rahti` command started has no record of them.
fn other_packages(root: &Path) -> Vec<PathBuf> {
    let record = fs::read_to_string(root.join(COMPILED_PATH)).unwrap_or_default();
    let record: Value = serde_json::from_str(&record).unwrap_or_default();
    let packages = record["packages"].as_array();
    let names = packages.into_iter().flatten().filter_map(Value::as_str);
    names.map(PathBuf::from).collect()
}

/// Source files edited since `since_ms`, newest first. `public/` is absent on
/// purpose: a running server serves those files live. So is the test suite,
/// `src/tests/` and `src/tests.rs`, which is compiled into no server.
pub fn changed_since(root: &Path, since_ms: u64) -> Vec<String> {
    let mut changed = Vec::new();
    collect_changed(root, root, &root.join("src"), since_ms, &mut changed);
    for package in other_packages(root) {
        collect_changed(root, &package, &package.join("src"), since_ms, &mut changed);
        for file in ["Cargo.toml", "build.rs"] {
            note_changed(root, &package.join(file), since_ms, &mut changed);
        }
    }
    // Fluent catalogs are embedded into generated `src/routes.rs` at compile
    // time, so edits there make a running server stale too.
    if let Some(catalogs) = crate::catalog_dir(root) {
        collect_changed(root, root, &catalogs, since_ms, &mut changed);
    }
    for file in ["Cargo.toml", "rahti.config.json", ".env", "build.rs"] {
        note_changed(root, &root.join(file), since_ms, &mut changed);
    }
    changed.sort();
    changed.reverse();
    changed
        .into_iter()
        .map(|(_, file)| file)
        .take(MAX_CHANGED_FILES)
        .collect()
}

/// The files under `dir`, a directory of `package`, written since `since_ms`.
fn collect_changed(
    root: &Path,
    package: &Path,
    dir: &Path,
    since_ms: u64,
    out: &mut Vec<(u64, String)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path: PathBuf = entry.path();
        if is_test_suite(package, &path) {
            continue;
        }
        if path.is_dir() {
            collect_changed(root, package, &path, since_ms, out);
        } else {
            note_changed(root, &path, since_ms, out);
        }
    }
}

/// `path` with when it was written, when that was after `since_ms`: named
/// from the project, or whole when it is outside it.
fn note_changed(root: &Path, path: &Path, since_ms: u64, out: &mut Vec<(u64, String)>) {
    if let Some(modified) = modified_ms(path)
        && modified > since_ms
    {
        let name = path.strip_prefix(root).unwrap_or(path);
        out.push((modified, name.to_string_lossy().replace('\\', "/")));
    }
}

/// The application's test suite: `src/tests/` or `src/tests.rs`, which only
/// a test build compiles. A `tests` directory anywhere else is not one: under
/// the application directory it is a route.
fn is_test_suite(package: &Path, path: &Path) -> bool {
    path == package.join("src").join("tests") || path == package.join("src").join("tests.rs")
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
    /// Whether the page was left before that frame.
    left: bool,
    /// The elements the last load measured closed over their own content.
    collapsed: Vec<Value>,
    /// The component and route tags the last load measured standing between
    /// a flex or grid container and what they hold.
    boxed: Vec<Value>,
    /// The text the last load measured in almost the colour behind it.
    unreadable: Vec<Value>,
}

/// One distinct problem pages reported: the same level, message and place,
/// however many times and on however many routes it was written.
struct Problem {
    warning: bool,
    level: String,
    message: String,
    /// The message with every number replaced, which is what two reports of
    /// one failure share when the message quotes a value.
    shape: String,
    at: Value,
    at_others: Value,
    at_ambiguous: Value,
    block_at: Value,
    called_from: Value,
    expression: Value,
    file: Value,
    frames: Vec<String>,
    count: u64,
    routes: Vec<String>,
    /// The boundaries that reported it, when the runtime named them: one
    /// failure in several instances of a block is one problem, and these
    /// say which.
    components: Vec<String>,
    last_at_ms: u64,
}

/// At most this many boundaries are named for one problem.
const MAX_PROBLEM_COMPONENTS: usize = 5;

impl Problem {
    fn json(&self) -> Value {
        json!({
            "level": self.level,
            "message": self.message,
            "count": self.count,
            "routes": self.routes,
            "components": self.components,
            "at": self.at,
            "atOthers": self.at_others,
            "atAmbiguous": self.at_ambiguous,
            "blockAt": self.block_at,
            "calledFrom": self.called_from,
            "expression": self.expression,
            "file": self.file,
            "frames": self.frames,
            "lastAtMs": self.last_at_ms,
        })
    }
}

/// What browsers reported to this boot: which routes really loaded, whether
/// each was painted, what went wrong on each, which pages of the application
/// nothing loaded, and which routes still owe an answer for an error an
/// earlier boot recorded.
///
/// Only entries from `boot` count, so an old load cannot prove a new server.
/// An old error is not forgotten either: the server carries the errors of a
/// route forward across a restart as `carried` records, and such a route is
/// `unresolved` until it loads under this boot.
pub fn browser_report(root: &Path, boot: Option<&str>) -> Value {
    browser_with_manifest(root, boot, &read_manifest(root))
}

fn read_manifest(root: &Path) -> Value {
    fs::read(root.join(".rahti/manifest.json"))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default()
}

fn browser_with_manifest(root: &Path, boot: Option<&str>, manifest: &Value) -> Value {
    let text = fs::read_to_string(root.join(LOG_PATH)).unwrap_or_default();

    let mut routes: BTreeMap<String, RouteSeen> = BTreeMap::new();
    let mut problems: Vec<Problem> = Vec::new();
    let mut carried: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut redirects: BTreeMap<String, String> = BTreeMap::new();
    let mut answered: BTreeMap<String, u64> = BTreeMap::new();
    let mut native: Vec<Value> = Vec::new();
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("");
        if !matches!(
            kind,
            "browser" | "carried" | "redirect" | "answered" | "patch"
        ) || boot.is_some_and(|boot| entry.get("boot").and_then(Value::as_str) != Some(boot))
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
        let message = entry.get("message").and_then(Value::as_str).unwrap_or("");
        // A template patch changed what the server renders on the routes
        // it names, or on every route when it names none: what such a page
        // showed before proves nothing now. A route that had loaded
        // answered for the errors carried to it, and one that reported an
        // error carries it until it loads again, as across a restart.
        if kind == "patch" {
            let named: Option<Vec<&str>> = entry["routes"]
                .as_array()
                .map(|routes| routes.iter().filter_map(Value::as_str).collect());
            let reached = |route: &str| named.as_ref().is_none_or(|named| named.contains(&route));
            carried.retain(|route, _| {
                !reached(route) || routes.get(route).is_none_or(|seen| seen.loads == 0)
            });
            for problem in &mut problems {
                let (gone, kept): (Vec<String>, Vec<String>) = std::mem::take(&mut problem.routes)
                    .into_iter()
                    .partition(|route| reached(route));
                problem.routes = kept;
                for route in gone.iter().filter(|_| !problem.warning) {
                    carried.entry(route.clone()).or_default().push(json!({
                        "level": problem.level,
                        "message": problem.message,
                        "shape": problem.shape,
                        "count": problem.count,
                        "at": problem.at,
                        "atAmbiguous": problem.at_ambiguous,
                        "expression": problem.expression,
                        "fromBoot": Value::Null,
                    }));
                }
            }
            problems.retain(|problem| !problem.routes.is_empty());
            routes.retain(|route, _| !reached(route));
            redirects.retain(|route, _| !reached(route));
            answered.retain(|route, _| !reached(route));
            continue;
        }
        if kind == "redirect" {
            let to = entry.get("to").and_then(Value::as_str).unwrap_or("");
            redirects.insert(route_of(url).to_string(), to.to_string());
            continue;
        }
        if kind == "answered" {
            let status = entry.get("status").and_then(Value::as_u64).unwrap_or(0);
            answered.insert(route_of(url).to_string(), status);
            continue;
        }
        if kind == "carried" {
            let route = entry
                .get("route")
                .and_then(Value::as_str)
                .unwrap_or_else(|| route_of(url));
            let headline = headline(message);
            let shape = shape(&headline);
            let place = entry.get("at").cloned().unwrap_or(Value::Null);
            let problems = carried.entry(route.to_string()).or_default();
            // One failure written several times is one line with a count.
            let known = problems.iter_mut().find(|problem| {
                problem["level"] == level && problem["shape"] == shape && problem["at"] == place
            });
            match known {
                Some(problem) => {
                    let more = entry.get("count").and_then(Value::as_u64).unwrap_or(1);
                    problem["count"] = json!(problem["count"].as_u64().unwrap_or(1) + more);
                    // The latest report's words, as a live problem quotes.
                    problem["message"] = json!(headline);
                }
                None => problems.push(json!({
                    "level": level,
                    "message": headline,
                    "shape": shape,
                    "count": entry.get("count").and_then(Value::as_u64).unwrap_or(1),
                    "at": place,
                    "atAmbiguous": entry.get("atAmbiguous"),
                    "expression": entry.get("expression"),
                    "calledFrom": entry.get("calledFrom"),
                    "fromBoot": entry.get("fromBoot"),
                })),
            }
            continue;
        }
        // What a page asked a simulated native bridge for: evidence, like a
        // load, and never a problem.
        if level == "native" {
            // The same call, said once with a count and the routes it was
            // made on: every route of a simulated package turns the bridge on.
            let route = json!(route_of(url));
            let known = native
                .iter_mut()
                .find(|call| call.get("message") == entry.get("message"));
            match known {
                Some(call) => {
                    call["count"] = json!(call["count"].as_u64().unwrap_or(1) + 1);
                    call["atMs"] = json!(at);
                    if let Some(routes) = call["routes"].as_array_mut()
                        && !routes.contains(&route)
                    {
                        routes.push(route);
                    }
                }
                None => native.push(json!({
                    "routes": [route],
                    "message": entry.get("message"),
                    "count": 1,
                    "atMs": at,
                })),
            }
            continue;
        }
        let path = route_of(url);
        let route = routes.entry(path.to_string()).or_default();
        match level {
            "load" => {
                route.loads += 1;
                route.last_load_ms = route.last_load_ms.max(at);
                route.visibility = entry
                    .get("visibility")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                route.frame = false;
                route.left = false;
                route.collapsed.clear();
                route.boxed.clear();
                route.unreadable.clear();
                continue;
            }
            "frame" => {
                route.frame = true;
                continue;
            }
            // Left before its first frame, and soon: a page on screen
            // paints well inside that time, so one left later was not
            // being painted.
            "left" => {
                route.left = entry
                    .get("afterMs")
                    .and_then(Value::as_u64)
                    .is_some_and(|after| after < LEFT_SOON_MS);
                continue;
            }
            "collapsed" => {
                let field = |name: &str| entry.get(name).cloned().unwrap_or(Value::Null);
                route.collapsed.push(json!({
                    "route": path,
                    "element": field("element"),
                    "height": field("height"),
                    "contentHeight": field("contentHeight"),
                    "count": field("count"),
                    "cause": field("cause"),
                    "viewport": field("viewport"),
                }));
                continue;
            }
            "component-box" => {
                let mut element = json!({ "route": path });
                for name in [
                    "tag",
                    "container",
                    "element",
                    "cause",
                    "property",
                    "height",
                    "containerHeight",
                    "count",
                    "viewport",
                ] {
                    if let Some(value) = entry.get(name) {
                        element[name] = value.clone();
                    }
                }
                route.boxed.push(element);
                continue;
            }
            "unreadable" => {
                let mut text = json!({ "route": path });
                for name in [
                    "element",
                    "surface",
                    "color",
                    "background",
                    "ratio",
                    "scheme",
                    "count",
                    "viewport",
                ] {
                    if let Some(value) = entry.get(name) {
                        text[name] = value.clone();
                    }
                }
                // A scheme that changed and changed back was measured twice.
                if !route.unreadable.contains(&text) {
                    route.unreadable.push(text);
                }
                continue;
            }
            "warn" => route.warnings += 1,
            _ => route.errors += 1,
        }

        let headline = headline(message);
        let shape = shape(&headline);
        let place = entry.get("at").cloned().unwrap_or(Value::Null);
        let known = problems.iter_mut().find(|problem| {
            problem.level == level && problem.shape == shape && problem.at == place
        });
        let problem = match known {
            Some(problem) => {
                // The latest report's words: the value it quotes is current.
                problem.message = headline;
                problem
            }
            None => {
                let field = |name: &str| entry.get(name).cloned().unwrap_or(Value::Null);
                problems.push(Problem {
                    warning: level == "warn",
                    level: level.to_string(),
                    message: headline,
                    shape,
                    at: place,
                    at_others: field("atOthers"),
                    at_ambiguous: field("atAmbiguous"),
                    block_at: field("blockAt"),
                    called_from: field("calledFrom"),
                    expression: entry.get("expression").cloned().unwrap_or(Value::Null),
                    file: entry.get("file").cloned().unwrap_or(Value::Null),
                    frames: frames(&entry),
                    count: 0,
                    routes: Vec::new(),
                    components: Vec::new(),
                    last_at_ms: 0,
                });
                problems.last_mut().expect("just pushed")
            }
        };
        problem.count += 1;
        problem.last_at_ms = problem.last_at_ms.max(at);
        if let Some(component) = entry.get("component").and_then(Value::as_str)
            && !component.is_empty()
            && problem.components.len() < MAX_PROBLEM_COMPONENTS
            && !problem.components.iter().any(|known| known == component)
        {
            problem.components.push(component.to_string());
        }
        if !problem.routes.iter().any(|route| route == path) {
            problem.routes.push(path.to_string());
        }
    }

    let errors: u64 = routes.values().map(|route| route.errors).sum();
    let warnings: u64 = routes.values().map(|route| route.warnings).sum();

    // Errors first, so a page of warnings cannot push one off the list, and
    // within each the most recent distinct problems.
    let (failed, warned): (Vec<Problem>, Vec<Problem>) =
        problems.into_iter().partition(|problem| !problem.warning);
    let mut omitted = [0_u64; 2];
    let mut listed = Vec::new();
    for (group, omitted) in [failed, warned].into_iter().zip(&mut omitted) {
        let skipped = group.len().saturating_sub(MAX_BROWSER_PROBLEMS);
        *omitted = group[..skipped].iter().map(|problem| problem.count).sum();
        listed.extend(group[skipped..].iter().map(Problem::json));
    }

    // A route loaded under this boot answers for itself.
    let unresolved: Vec<Value> = carried
        .into_iter()
        .filter(|(route, _)| routes.get(route).is_none_or(|seen| seen.loads == 0))
        .map(|(route, mut problems)| {
            for problem in &mut problems {
                if let Some(problem) = problem.as_object_mut() {
                    problem.remove("shape");
                }
            }
            json!({ "route": route, "problems": problems })
        })
        .collect();

    let pages = manifest_pages(manifest);
    // A path that is no page of the application now, and that reported
    // nothing, is a route since deleted or a URL nothing serves.
    if let Some(pages) = &pages {
        routes.retain(|path, seen| {
            seen.errors + seen.warnings > 0 || best_page(pages, path).is_some()
        });
    }
    // Middleware answers an API's URL too, and one may lie under a page that
    // takes the rest of a path.
    let served: Vec<String> = manifest["routes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|route| route["url"].as_str().map(str::to_string))
        .collect();
    answered.retain(|path, _| {
        best_page(&served, path)
            .is_some_and(|url| pages.iter().flatten().any(|page| page.as_str() == url))
    });
    let coverage = coverage(pages, &routes, &redirects, &answered);
    let mut notes: Vec<Value> = Vec::new();
    notes.extend(untested_note(&coverage));
    notes.extend(redirected_note(&coverage));
    notes.extend(answered_note(&coverage));
    notes.extend(unpainted_notes(&routes));
    notes.extend(collapsed_note(&routes));
    notes.extend(component_box_note(&routes));
    notes.extend(unreadable_note(&routes));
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
        "problems": listed,
        "omitted": { "errors": omitted[0], "warnings": omitted[1] },
        "unresolved": unresolved,
        "coverage": coverage,
        "notes": notes,
        "native": native.split_off(native.len().saturating_sub(MAX_NATIVE_CALLS)),
    })
}

/// What two reports of one failure have in common when the message quotes a
/// value that changed between them: the message with each run of digits
/// replaced. `probe 0 failed` and `probe 12 failed` are one problem.
fn shape(headline: &str) -> String {
    let mut shape = String::with_capacity(headline.len());
    let mut in_number = false;
    for c in headline.chars() {
        if c.is_ascii_digit() {
            if !in_number {
                shape.push('0');
            }
            in_number = true;
        } else {
            in_number = false;
            shape.push(c);
        }
    }
    shape
}

/// What a message says before its stack: the lines ahead of the first frame,
/// without a line that only repeats the end of the one before it, as the
/// runtime's `… TypeError: x` followed by the error's own `TypeError: x` is.
fn headline(message: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in message.lines().map(str::trim) {
        if is_frame(line) {
            break;
        }
        if line.is_empty() || lines.last().is_some_and(|before| before.ends_with(line)) {
            continue;
        }
        lines.push(line);
    }
    let mut headline = lines.join(" / ");
    if headline.len() > MAX_HEADLINE {
        let mut end = MAX_HEADLINE;
        while !headline.is_char_boundary(end) {
            end -= 1;
        }
        headline.truncate(end);
        headline.push('…');
    }
    headline
}

fn is_frame(line: &str) -> bool {
    line.starts_with("at ")
}

/// The useful head of a record's stack: its first frames outside the
/// PulsePoint bundle and the development client, which are minified or not
/// the application's, each without the server's address.
fn frames(entry: &Value) -> Vec<String> {
    let mut frames: Vec<String> = Vec::new();
    for field in ["message", "stack"] {
        let text = entry.get(field).and_then(Value::as_str).unwrap_or("");
        for line in text.lines().map(str::trim).filter(|line| is_frame(line)) {
            if line.contains("pp-reactive-v2") || line.contains("/__rahti/dev.js") {
                continue;
            }
            let frame = match line.split_once("://") {
                Some((before, rest)) => {
                    let scheme = before.rfind(['(', ' ']).map_or(0, |at| at + 1);
                    let path = rest.find('/').map_or("", |at| &rest[at..]);
                    format!("{}{path}", &before[..scheme])
                }
                None => line.to_string(),
            };
            if !frames.contains(&frame) {
                frames.push(frame);
            }
            if frames.len() == MAX_FRAMES {
                return frames;
            }
        }
    }
    frames
}

/// How soon after its load a page left before its first frame was left for
/// that to be the cause. Longer, and the page was not being painted.
const LEFT_SOON_MS: u64 = 500;

/// Which pages of the application a load under this boot reached, from the
/// build manifest's page routes. `Null` when there is no manifest to read:
/// then nothing is known about what was not loaded.
///
/// A page nothing loaded whose URL the server answered with a redirect is
/// `redirected`, with where it sent the browser, and not `untested`: no
/// browser can load a page that is never sent. One whose URL application
/// middleware answered without running the page is `answeredEarly`, with the
/// path and the status, for the same reason.
///
/// A path is the page the router serves it with: of the patterns it fits,
/// the one whose first differing segment is literal, then a parameter, then
/// the rest of the path. `/editor` is the page `/editor` and not
/// `/{locale}`.
fn coverage(
    pages: Option<Vec<String>>,
    routes: &BTreeMap<String, RouteSeen>,
    redirects: &BTreeMap<String, String>,
    answered: &BTreeMap<String, u64>,
) -> Value {
    let Some(pages) = pages else {
        return Value::Null;
    };
    let served_by = |page: &str, path: &str| best_page(&pages, path) == Some(page);
    let loaded = |page: &str| {
        routes
            .iter()
            .any(|(path, seen)| seen.loads > 0 && served_by(page, path))
    };
    let redirect = |page: &str| {
        redirects
            .iter()
            .find(|(path, _)| served_by(page, path))
            .map(|(_, to)| to.as_str())
    };
    let mut untested = Vec::new();
    let mut redirected = Vec::new();
    let mut early = Vec::new();
    for page in pages.iter().filter(|page| !loaded(page)) {
        if let Some(to) = redirect(page) {
            redirected.push(json!({ "route": page, "to": to }));
        } else if let Some((path, status)) = answered.iter().find(|(path, _)| served_by(page, path))
        {
            early.push(json!({ "route": page, "path": path, "status": status }));
        } else {
            untested.push(page);
        }
    }
    json!({
        "pages": pages.len(),
        "loaded": pages.len() - untested.len() - redirected.len() - early.len(),
        "redirected": redirected,
        "answeredEarly": early,
        "untested": untested,
    })
}

/// The URL pattern of every page in the build manifest.
fn manifest_pages(manifest: &Value) -> Option<Vec<String>> {
    Some(
        manifest
            .get("routes")?
            .as_array()?
            .iter()
            .filter(|route| route.get("kind").and_then(Value::as_str) == Some("page"))
            .filter_map(|route| route.get("url").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
    )
}

/// The page of `pages` the router serves `path` with: the most specific
/// pattern it fits.
pub(crate) fn best_page<'a>(pages: &'a [String], path: &str) -> Option<&'a str> {
    let rank = |pattern: &str| -> Vec<u8> {
        pattern
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(|segment| match segment {
                _ if segment.starts_with("{*") => 2,
                _ if segment.starts_with('{') => 1,
                _ => 0,
            })
            .collect()
    };
    pages
        .iter()
        .filter(|page| route_matches(page, path))
        .min_by_key(|page| rank(page))
        .map(String::as_str)
}

/// Whether `path` is a URL of the manifest route `pattern`, in which
/// `{name}` is one segment and `{*name}` is the rest of the path.
fn route_matches(pattern: &str, path: &str) -> bool {
    let mut pattern = pattern.split('/').filter(|segment| !segment.is_empty());
    let mut path = path.split('/').filter(|segment| !segment.is_empty());
    loop {
        match (pattern.next(), path.next()) {
            (None, None) => return true,
            (Some(wanted), Some(_)) if wanted.starts_with("{*") => return true,
            (Some(wanted), Some(given)) if wanted.starts_with('{') || wanted == given => {}
            _ => return false,
        }
    }
}

/// The note that says what an `ok` does not cover: the pages nothing loaded
/// under this boot.
fn untested_note(coverage: &Value) -> Option<Value> {
    let untested = coverage["untested"].as_array()?;
    if untested.is_empty() {
        return None;
    }
    Some(json!({
        "code": "untested",
        "routes": untested,
        "message": format!(
            "{} of {} page route(s) were not loaded under this boot, so nothing is known \
             about them: {}",
            untested.len(),
            coverage["pages"],
            listed_routes(untested),
        ),
        "next": "run `cargo rahti status --visit` to load them in a headless browser (a route \
                 with a parameter needs a path: `--visit /teams/7`), or load each route your \
                 change can reach and run `cargo rahti status` again",
    }))
}

/// The note for pages that were asked for and only ever redirected: where
/// each went, so a guard that sent a private page to the sign-in form is not
/// mistaken for a page that works.
fn redirected_note(coverage: &Value) -> Option<Value> {
    let redirected = coverage["redirected"].as_array()?;
    if redirected.is_empty() {
        return None;
    }
    let listed: Vec<Value> = redirected
        .iter()
        .map(|page| {
            json!(format!(
                "{} → {}",
                page["route"].as_str().unwrap_or(""),
                page["to"].as_str().unwrap_or("")
            ))
        })
        .collect();
    Some(json!({
        "code": "redirected",
        "routes": redirected.iter().map(|page| page["route"].clone()).collect::<Vec<_>>(),
        "message": format!(
            "{} page route(s) answered with a redirect and were never loaded: {}",
            redirected.len(),
            listed_routes(&listed),
        ),
        "next": "nothing to load for a route that always redirects; when one should have \
                 rendered (a private page asked for without a session), sign in and load it",
    }))
}

/// The note for pages whose URL application middleware answered itself: the
/// page behind it was never sent, whatever the browser showed.
fn answered_note(coverage: &Value) -> Option<Value> {
    let early = coverage["answeredEarly"].as_array()?;
    if early.is_empty() {
        return None;
    }
    let listed: Vec<Value> = early
        .iter()
        .map(|page| {
            json!(format!(
                "{} (HTTP {})",
                page["path"].as_str().unwrap_or(""),
                page["status"]
            ))
        })
        .collect();
    Some(json!({
        "code": "answered-early",
        "routes": early.iter().map(|page| page["route"].clone()).collect::<Vec<_>>(),
        "message": format!(
            "{} page route(s) were answered by application middleware and never loaded: {}",
            early.len(),
            listed_routes(&listed),
        ),
        "next": "nothing to load for a URL the middleware always answers; to see the page \
                 itself, make a request the middleware passes on to `next.run`",
    }))
}

/// Routes as a note lists them: the first few, and how many more there are.
fn listed_routes(routes: &[Value]) -> String {
    let mut listed: Vec<&str> = routes
        .iter()
        .filter_map(Value::as_str)
        .take(MAX_LISTED_ROUTES)
        .collect();
    let more = format!("and {} more", routes.len().saturating_sub(listed.len()));
    if routes.len() > listed.len() {
        listed.push(&more);
    }
    listed.join(", ")
}

/// The notes for routes whose last load has had no animation frame: the page
/// was not being painted, so what was tested there was not what a person
/// sees. `no-frame` is that fact, and `cause` is what the page said about
/// itself: `hidden`, or `visible`, which a tab behind another tab in a
/// window that is shown also says. A load that did not say is not judged.
fn unpainted_notes(routes: &BTreeMap<String, RouteSeen>) -> Vec<Value> {
    // A hidden page is hidden whether or not it was then left; a page that
    // said it was visible and was left before its frame is `left`.
    let cause_of = |route: &RouteSeen| match route.visibility.as_deref()? {
        "hidden" => Some("hidden"),
        _ if route.left => Some("left"),
        _ => Some("visible"),
    };
    let unpainted = |cause: &str| -> Vec<Value> {
        routes
            .iter()
            .filter(|(_, route)| !route.frame && cause_of(route) == Some(cause))
            .map(|(path, _)| json!(path))
            .collect()
    };
    let note = |cause: &str, said: &str, next: &str| {
        let routes = unpainted(cause);
        (!routes.is_empty()).then(|| {
            json!({
                "code": "no-frame",
                "cause": cause,
                "message": format!(
                    "no animation frame has run since the last load of {} route(s), so they \
                     were not painted and nothing scheduled on a frame ran; {said}: {}",
                    routes.len(),
                    listed_routes(&routes),
                ),
                "routes": routes,
                "next": next,
            })
        })
    };
    [
        note(
            "hidden",
            "each page said it was hidden",
            "run `cargo rahti status --visit` to load them where they are painted, or show the \
             page, reload it, and test again",
        ),
        note(
            "left",
            "each page was left before its first frame",
            "run `cargo rahti status --visit`, or load the page again and stay on it until it \
             has rendered, then test",
        ),
        note(
            "visible",
            "each page said it was visible, which a tab behind another tab says too",
            "run `cargo rahti status --visit`, or bring the page's own tab to the front of a \
             window that is on screen, reload it, and test again",
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The most collapsed elements a note's message describes; `elements` lists
/// every one.
const MAX_DESCRIBED_ELEMENTS: usize = 3;

/// The note for elements whose box closed over their own content on a route's
/// last load: the page painted and threw nothing, and a person cannot see
/// what they hold.
fn collapsed_note(routes: &BTreeMap<String, RouteSeen>) -> Option<Value> {
    let elements: Vec<&Value> = routes.values().flat_map(|route| &route.collapsed).collect();
    if elements.is_empty() {
        return None;
    }
    let mut described: Vec<String> = elements
        .iter()
        .take(MAX_DESCRIBED_ELEMENTS)
        .map(|element| {
            let text = |name: &str| element[name].as_str().unwrap_or_default();
            let times = match element["count"].as_u64() {
                Some(count) if count > 1 => format!(" ×{count}"),
                _ => String::new(),
            };
            let cause = match text("cause") {
                "flex-shrink" => ", shrunk by its flex column",
                _ => "",
            };
            format!(
                "{} at {}: `{}`{times} is {}px tall over {}px of content{cause}",
                text("route"),
                text("viewport"),
                text("element"),
                element["height"],
                element["contentHeight"],
            )
        })
        .collect();
    if elements.len() > described.len() {
        described.push(format!("and {} more", elements.len() - described.len()));
    }
    Some(json!({
        "code": "collapsed",
        "routes": routes
            .iter()
            .filter(|(_, route)| !route.collapsed.is_empty())
            .map(|(path, _)| path)
            .collect::<Vec<_>>(),
        "elements": elements,
        "message": format!(
            "content is on the page and cannot be seen, because the element around it has \
             almost no height: {}",
            described.join("; "),
        ),
        "next": "keep a child of a flex column at its own height with `shrink-0`, or let the \
                 pane that scrolls hold it in a plain block, then load the route again. When \
                 the element is meant to be closed, say so with `hidden`, `inert` or a zero \
                 height. `cargo rahti status --visit <path> --screenshot` shows the page",
    }))
}

/// The note for a component's or route's tag that is the item of a flex or
/// grid container, where what it holds was written to be: the layout asked
/// for on the component's root had no effect.
fn component_box_note(routes: &BTreeMap<String, RouteSeen>) -> Option<Value> {
    let elements: Vec<&Value> = routes.values().flat_map(|route| &route.boxed).collect();
    if elements.is_empty() {
        return None;
    }
    let text = |element: &Value, name: &str| -> String {
        element[name].as_str().unwrap_or_default().to_string()
    };
    // A layout's tag is on every route below it: one finding, said once.
    let mut findings: Vec<(&Value, Vec<String>)> = Vec::new();
    for element in &elements {
        let same = |known: &Value| {
            ["tag", "container", "element", "cause", "property"]
                .iter()
                .all(|name| known[*name] == element[*name])
        };
        let route = text(element, "route");
        match findings.iter_mut().find(|(known, _)| same(known)) {
            Some((_, routes)) => routes.push(route),
            None => findings.push((element, vec![route])),
        }
    }
    let mut described: Vec<String> = findings
        .iter()
        .take(MAX_DESCRIBED_ELEMENTS)
        .map(|(element, routes)| {
            let times = match element["count"].as_u64() {
                Some(count) if count > 1 => format!(" ×{count}"),
                _ => String::new(),
            };
            let mut on = routes[..routes.len().min(MAX_DESCRIBED_ELEMENTS)].join(", ");
            if routes.len() > MAX_DESCRIBED_ELEMENTS {
                on.push_str(&format!(
                    " and {} more route(s)",
                    routes.len() - MAX_DESCRIBED_ELEMENTS
                ));
            }
            let effect = match text(element, "cause").as_str() {
                "grew" => format!(
                    "`{}` inside it grew to {}px in a {}px container and never scrolls",
                    text(element, "element"),
                    element["height"],
                    element["containerHeight"],
                ),
                _ => format!(
                    "`{}` on `{}` inside it does nothing",
                    text(element, "property"),
                    text(element, "element"),
                ),
            };
            format!(
                "{on} at {}: `<{}>`{times} in `{}`: {effect}",
                text(element, "viewport"),
                text(element, "tag"),
                text(element, "container"),
            )
        })
        .collect();
    if findings.len() > described.len() {
        described.push(format!("and {} more", findings.len() - described.len()));
    }
    let mut components: Vec<String> = elements
        .iter()
        .map(|element| text(element, "tag"))
        .filter(|tag| tag.starts_with("x-"))
        .collect();
    components.sort();
    components.dedup();
    // A route's tag is numbered by its depth, so its remedy is on the
    // element around it and names no tag.
    let route = elements
        .iter()
        .any(|element| text(element, "tag").starts_with("pulse-route-"));
    let mut next = Vec::new();
    if !components.is_empty() {
        next.push(format!(
            "write `{} {{ display: contents; }}` in the application's stylesheet, so the \
             component's root is the item",
            components.join(", ")
        ));
    }
    if route {
        next.push(
            "for a `pulse-route-…` tag, which holds a layout or a page, move the flex or grid \
             classes from `<body>` to an element of the layout, or add `[&>*]:contents` to the \
             element that holds only `@{children}`"
                .to_string(),
        );
    }
    Some(json!({
        "code": "component-box",
        "routes": routes
            .iter()
            .filter(|(_, route)| !route.boxed.is_empty())
            .map(|(path, _)| path)
            .collect::<Vec<_>>(),
        "elements": elements,
        "message": format!(
            "a component's tag is an element with its own box, and it is the flex or grid item \
             instead of the component's root: {}",
            described.join("; "),
        ),
        "next": format!(
            "{}. Then load the route again. `cargo rahti docs component-box` explains it",
            next.join("; "),
        ),
    }))
}

/// The note for text in almost the colour of what is behind it. A layout's
/// text is on every route below it, so one element is described once, with
/// the routes that show it.
fn unreadable_note(routes: &BTreeMap<String, RouteSeen>) -> Option<Value> {
    let elements: Vec<&Value> = routes
        .values()
        .flat_map(|route| &route.unreadable)
        .collect();
    if elements.is_empty() {
        return None;
    }
    let mut findings: Vec<(&Value, Vec<&str>)> = Vec::new();
    for element in &elements {
        let same = |known: &Value| {
            ["element", "surface", "color", "background", "scheme"]
                .iter()
                .all(|name| known[*name] == element[*name])
        };
        let route = element["route"].as_str().unwrap_or_default();
        match findings.iter_mut().find(|(known, _)| same(known)) {
            Some((_, routes)) if routes.contains(&route) => {}
            Some((_, routes)) => routes.push(route),
            None => findings.push((element, vec![route])),
        }
    }
    let mut described: Vec<String> = findings
        .iter()
        .take(MAX_DESCRIBED_ELEMENTS)
        .map(|(element, routes)| {
            let text = |name: &str| element[name].as_str().unwrap_or_default();
            let times = match element["count"].as_u64() {
                Some(count) if count > 1 => format!(" ×{count}"),
                _ => String::new(),
            };
            let more = match routes.len() {
                1 => String::new(),
                routes => format!(" and {} more route(s)", routes - 1),
            };
            let behind = match text("surface") {
                "" => "of the page".to_string(),
                surface => format!("of `{surface}`"),
            };
            format!(
                "{}{more} in the {} scheme: `{}`{times} is {} on the {} {behind}",
                routes[0],
                text("scheme"),
                text("element"),
                text("color"),
                text("background"),
            )
        })
        .collect();
    if findings.len() > described.len() {
        described.push(format!("and {} more", findings.len() - described.len()));
    }
    Some(json!({
        "code": "unreadable",
        "routes": routes
            .iter()
            .filter(|(_, route)| !route.unreadable.is_empty())
            .map(|(path, _)| path)
            .collect::<Vec<_>>(),
        "elements": elements,
        "message": format!(
            "text is almost the colour of what is behind it, so nobody can read it: {}",
            described.join("; "),
        ),
        "next": "give an element that sets its own background its own text colour too \
                 (`bg-white text-gray-900`), or take both from the theme (`bg-background \
                 text-foreground`), then load the route again. A colour class that changes \
                 nothing is beaten by a rule in `globals.css`: move that rule into `@layer \
                 base`. `cargo rahti docs unreadable` \
                 explains it",
    }))
}

/// Which API routes answered a request under this boot, from the endpoints
/// the build manifest declares and the calls the server counted. `Null` when
/// either is not known.
///
/// No browser loads an API route, so page coverage never mentions one: this
/// is where a report says that nothing has called it.
fn api_coverage(manifest: &Value, live: &Value) -> Value {
    let (Some(routes), Some(calls)) = (manifest["routes"].as_array(), live["apis"].as_array())
    else {
        return Value::Null;
    };
    let endpoints: Vec<(&str, &str)> = routes
        .iter()
        .filter(|route| route["kind"] == "route")
        .flat_map(|route| {
            let url = route["url"].as_str();
            route["methods"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(move |method| Some((method.as_str()?, url?)))
        })
        .collect();
    let uncalled: Vec<String> = endpoints
        .iter()
        .filter(|(method, url)| {
            !calls
                .iter()
                .any(|call| call["route"] == *url && call["method"] == *method)
        })
        .map(|(method, url)| format!("{method} {url}"))
        .collect();
    json!({
        "endpoints": endpoints.len(),
        "called": endpoints.len() - uncalled.len(),
        "calls": calls,
        "uncalled": uncalled,
    })
}

/// `http://localhost:3000/todo?x=1#y` to `/todo`.
fn route_of(url: &str) -> &str {
    let path = url
        .split_once("://")
        .map(|(_, rest)| rest.find('/').map_or("/", |at| &rest[at..]))
        .unwrap_or(url);
    path.split(['?', '#']).next().unwrap_or(path)
}

/// Whether `.rahti/manifest.json` is older than any source/config/catalog edit.
pub fn manifest_stale(root: &Path) -> bool {
    let Some(modified) = modified_ms(&root.join(".rahti/manifest.json")) else {
        return false;
    };
    !changed_since(root, modified).is_empty()
}

/// Recent backend (`kind: "server"`) errors recorded in `.rahti/dev.log` for
/// `boot`. An answer given on purpose is not one: see [`deliberate_errors`].
pub fn server_errors(root: &Path, boot: Option<&str>) -> Vec<Value> {
    server_records(root, boot, false)
}

/// The 5xx answers the application gave on purpose, with `Error::public`.
fn deliberate_errors(root: &Path, boot: Option<&str>) -> Vec<Value> {
    server_records(root, boot, true)
}

fn server_records(root: &Path, boot: Option<&str>, deliberate: bool) -> Vec<Value> {
    let text = fs::read_to_string(root.join(LOG_PATH)).unwrap_or_default();
    let mut errors = Vec::new();
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("kind").and_then(Value::as_str) != Some("server") {
            continue;
        }
        if boot.is_some_and(|b| entry.get("boot").and_then(Value::as_str) != Some(b)) {
            continue;
        }
        let level = entry
            .get("level")
            .and_then(Value::as_str)
            .unwrap_or("error");
        if level != "error" || (entry["deliberate"] == true) != deliberate {
            continue;
        }
        errors.push(json!({
            "level": level,
            "url": entry.get("url").and_then(Value::as_str).unwrap_or(""),
            "target": entry.get("target").and_then(Value::as_str).unwrap_or(""),
            "message": entry.get("message").and_then(Value::as_str).unwrap_or(""),
            "source": entry.get("source").cloned().unwrap_or(Value::Null),
            "receivedAtMs": entry.get("receivedAtMs").and_then(Value::as_u64).unwrap_or(0),
        }));
    }
    let skip = errors.len().saturating_sub(MAX_BROWSER_PROBLEMS);
    errors.split_off(skip)
}

/// The note for the 5xx answers given with `Error::public`: each message
/// once, with how often it was sent.
fn deliberate_note(errors: &[Value]) -> Option<Value> {
    let mut seen: Vec<(&str, usize)> = Vec::new();
    for error in errors {
        let message = error["message"].as_str().unwrap_or("");
        let message = message.strip_prefix("rahti: ").unwrap_or(message);
        match seen.iter_mut().find(|(known, _)| *known == message) {
            Some((_, count)) => *count += 1,
            None => seen.push((message, 1)),
        }
    }
    if seen.is_empty() {
        return None;
    }
    let listed: Vec<Value> = seen
        .iter()
        .map(|(message, count)| match count {
            1 => json!(message),
            _ => json!(format!("{message} ×{count}")),
        })
        .collect();
    Some(json!({
        "code": "public-error",
        "message": format!(
            "the application answered with `Error::public` on purpose, which fails nothing: {}",
            listed_routes(&listed),
        ),
        "next": "nothing to fix when the answer was meant; report a failure nobody planned with \
                 `Error::internal`, and `status` fails on it",
    }))
}

/// What the server wrote down once per place under `boot`, of one kind.
fn records(root: &Path, boot: &str, kind: &str) -> Vec<Value> {
    let text = fs::read_to_string(root.join(LOG_PATH)).unwrap_or_default();
    text.lines()
        .filter(|line| line.contains(kind))
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|entry| entry["kind"] == kind && entry["boot"] == boot)
        .collect()
}

/// The note for a page that works in development and is refused in
/// production, where the default request budget is a tenth of it.
fn over_budget_note(root: &Path, boot: &str) -> Option<Value> {
    let pages = records(root, boot, "over-budget");
    let budget = pages.first()?["budget"].as_u64()?;
    let routes: Vec<Value> = pages.iter().map(|page| page["url"].clone()).collect();
    Some(json!({
        "code": "over-budget",
        "routes": routes,
        "message": format!(
            "scripts call the server more than {budget} times in a minute, which production \
             answers with HTTP 429: {}",
            listed_routes(&routes),
        ),
        "next": "send fewer calls that carry more, or push over a `#[socket]`; when the page \
                 needs them, raise the budget with `rahti::rate_limit::configure` in \
                 `initialize_application`. `cargo rahti docs over-budget` explains it",
    }))
}

/// The note for streams that take the connections every other call needs.
fn open_streams_note(root: &Path, boot: &str) -> Option<Value> {
    let pages = records(root, boot, "open-streams");
    pages.first()?;
    let listed: Vec<String> = pages
        .iter()
        .map(|page| {
            format!(
                "{} holds {}",
                page["url"].as_str().unwrap_or("?"),
                page["held"].as_u64().unwrap_or(0)
            )
        })
        .collect();
    let routes: Vec<Value> = pages.iter().map(|page| page["url"].clone()).collect();
    Some(json!({
        "code": "open-streams",
        "routes": routes,
        "message": format!(
            "one browser held five or more rpc streams open at once. It opens six connections \
             to one address, live reload uses one of them here, and every other call waits \
             without an error until a stream ends: {}",
            listed.join("; "),
        ),
        "next": "push over a `#[socket]`, which takes none of the six, or send several sources \
                 through one stream. `cargo rahti docs open-streams` explains it",
    }))
}

/// A Rust type as it is written in a file: `Vec<Order>` for
/// `alloc::vec::Vec<shop::orders::Order>`.
fn short_type(full: &str) -> String {
    let mut short = String::new();
    let mut name = 0;
    let mut rest = full.char_indices().peekable();
    while let Some((_, c)) = rest.next() {
        if c == ':' && rest.next_if(|(_, next)| *next == ':').is_some() {
            short.truncate(name);
            continue;
        }
        short.push(c);
        if !c.is_alphanumeric() && c != '_' {
            name = short.len();
        }
    }
    short
}

/// The note for integers a browser rounds: each place once, by the Rust type
/// that was sent and the field in it.
fn rounded_note(root: &Path, boot: &str) -> Option<Value> {
    let places: Vec<Value> = records(root, boot, "rounded-integer")
        .into_iter()
        .map(|entry| {
            json!({"sent": entry["sent"], "rustType": entry["rustType"],
                "field": entry["field"], "number": entry["number"]})
        })
        .collect();
    if places.is_empty() {
        return None;
    }
    let mut described: Vec<String> = places
        .iter()
        .take(MAX_DESCRIBED_ELEMENTS)
        .map(|place| {
            let text = |name: &str| place[name].as_str().unwrap_or_default();
            let field = match text("field") {
                "" => String::new(),
                field => format!("`{field}` of "),
            };
            format!(
                "{} {field}`{}`, {}",
                text("sent"),
                short_type(text("rustType")),
                text("number")
            )
        })
        .collect();
    if places.len() > described.len() {
        described.push(format!("and {} more", places.len() - described.len()));
    }
    Some(json!({
        "code": "rounded-integer",
        "places": places,
        "message": format!(
            "the browser changes the last digits of an integer past 9007199254740991: {}",
            described.join("; "),
        ),
        "next": "send it as text: make the field a `String` and fill it with `.to_string()`, and \
                 take a `String` where it comes back. `cargo rahti docs rounded-integer` \
                 explains it",
    }))
}

/// Performance is evidence for investigation. A slow sample is not a failed test.
fn performance_notes(samples: &Value) -> Vec<Value> {
    let mut notes = Vec::new();
    for sample in samples.as_array().into_iter().flatten() {
        let (Some(route), Some(mode), Some(ms)) = (
            sample["route"].as_str(),
            sample["mode"].as_str(),
            sample["medianMs"].as_f64(),
        ) else {
            continue;
        };
        let mut note = |code: &str, message: String, next: &str| {
            notes.push(json!({"code":code,"route":route,"mode":mode,
                "message":format!("{route} ({mode}) {message}"),
                "next":format!("Run cargo rahti context {route} and {next}")}));
        };
        if let Some(base) = sample["baselineMs"].as_f64()
            && ms >= base * 2.0
            && ms - base >= 100.0
        {
            note(
                "route-regression",
                format!(
                    "median server time rose from {base:.1} ms to {ms:.1} ms (first five vs latest five)."
                ),
                "repeat with comparable inputs and cache state. Check serverCalls and lastAssemblyMs.",
            );
        } else if ms >= 300.0 {
            note(
                "slow-route",
                format!("median server time is {ms:.1} ms across up to five recent requests."),
                "compare lastMs with lastAssemblyMs. Time awaited helpers before changing queries or caching.",
            );
        }
        if let Some(bytes) = sample["lastBytes"].as_u64()
            && bytes >= 512 * 1024
        {
            note(
                "large-page",
                format!("last rendered document was {bytes} bytes before compression."),
                "inspect initial lists and serialized fields. Send only the first page where appropriate.",
            );
        }
    }
    notes
}

fn database_notes(db: &Value) -> Vec<Value> {
    let mut notes = Vec::new();
    for sample in db["samples"].as_array().into_iter().flatten() {
        let (Some(route), Some(mode)) = (sample["route"].as_str(), sample["mode"].as_str()) else {
            continue;
        };
        let last = &sample["last"];
        let mut note = |code: &str, message: String, next: &str| {
            notes.push(json!({"code":code,"route":route,"mode":mode,
                "message":format!("{route} ({mode}) {message}"),"next":next}));
        };
        for (field, code, threshold, next) in [
            (
                "acquisition",
                "db-pool-wait",
                100.,
                "Inspect connection setup, pool size and concurrent borrowers.",
            ),
            (
                "transactions",
                "db-long-transaction",
                500.,
                "Inspect transaction scope and independent work held inside it.",
            ),
        ] {
            let timing = &last[field];
            let slow = timing["slowestMs"].as_f64().unwrap_or_default();
            let errors = timing["failures"].as_u64().unwrap_or_default();
            if slow >= threshold || errors > 0 {
                note(
                    code,
                    format!("{field} reached {slow:.1} ms with {errors} failure(s)."),
                    next,
                );
            }
        }
        let failures = last["failures"].as_u64().unwrap_or_default();
        if failures > 0 {
            note(
                "db-failure",
                format!("{failures} failed database operations."),
                "Inspect error handling even if the response succeeded.",
            );
        }
        let slow = last["slowestMs"].as_f64().unwrap_or_default();
        if slow >= 100. {
            note(
                "db-slow-query",
                format!("Slowest observed query took {slow:.1} ms."),
                "Repeat with comparable inputs and inspect the query plan.",
            );
        }
        let repeats = last["duplicateReads"].as_u64().unwrap_or_default();
        if repeats > 0 {
            note(
                "db-duplicate",
                format!("{repeats} possible repeated reads."),
                "Check transactions, freshness and authorization before reusing results.",
            );
        }
        let distinct = last["maxDistinctReads"].as_u64().unwrap_or_default();
        if distinct >= 5 {
            note(
                "db-n-plus-one",
                format!("One SELECT had {distinct} different parameter sets."),
                "Vary the parent count and compare query growth before batching.",
            );
        }
    }
    notes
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
        let crash = crash(root);
        let next = match &crash {
            Some(_) => {
                "Find the request that crashed it before starting it again: see \"A Server That \
                 Crashed\" in docs/conventions/diagnostics.md. Then run `cargo rahti restart`."
            }
            None => "Start the server with `cargo rahti restart`.",
        };
        let mut report = json!({
            "running": false,
            "crash": crash,
            "stale": false,
            "changedFiles": [],
            "scripts": scripts,
            "buildOutput": build_output,
            "notes": notes,
            "next": next,
        });
        judge(&mut report);
        return report;
    };

    let live = settled(&info, live);
    let (changed, patched) = unpatched(root, changed_since(root, info.started_at_ms), &live);
    let stale = !changed.is_empty();
    let manifest = read_manifest(root);
    let browser = browser_with_manifest(root, Some(&info.boot), &manifest);
    let server_errs = server_errors(root, Some(&info.boot));
    let deliberate = deliberate_note(&deliberate_errors(root, Some(&info.boot)));
    let server_notes: Vec<Value> = deliberate
        .into_iter()
        .chain(rounded_note(root, &info.boot))
        .chain(over_budget_note(root, &info.boot))
        .chain(open_streams_note(root, &info.boot))
        .collect();
    let performance = live
        .get("performance")
        .filter(|p| p.is_array())
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut performance_notes = performance_notes(&performance);
    let database = live.get("database").unwrap_or(&Value::Null);
    performance_notes.extend(database_notes(database));
    notes.extend(performance_notes.iter().cloned());
    notes.extend(browser["notes"].as_array().into_iter().flatten().cloned());
    notes.extend(server_notes.iter().cloned());
    let mut report = json!({
        "running": true,
        "url": info.url,
        "pid": info.pid,
        "boot": info.boot,
        "startedAtMs": info.started_at_ms,
        "stale": stale,
        "changedFiles": changed,
        "patchedFiles": patched,
        "build": failed_build(&live),
        "browser": browser,
        "api": api_coverage(&manifest, &live),
        "performance": performance,
        "pagePolicies":live.get("pagePolicies"),
        "database": database,
        "performanceNotes": performance_notes,
        "serverErrors": server_errs,
        "serverNotes": server_notes,
        "jobs": live.get("jobs"),
        "devSession": live.get("devSession"),
        "scripts": scripts,
        "buildOutput": build_output,
        "notes": notes,
    });
    judge(&mut report);
    let next = match report["failures"][0]["code"].as_str() {
        Some("build") => {
            "The source does not compile, and the compiler's output is in this report \
             (`build.output` in `--json`). Fix the error it names, then run `cargo rahti restart`."
        }
        Some("stale") => {
            "The server is running old code. Run `cargo rahti restart`, then load the affected routes."
        }
        Some("scripts") => {
            "The server is running the current source, but the scripts have type errors, each \
             listed in this report (`scripts` in `--json`). Fix them, then run `cargo rahti status` again."
        }
        Some("server") => {
            "The server recorded a backend error under this boot, listed in this report \
             (`serverErrors` in `--json`; full record in `.rahti/dev.log`). Fix the cause, run `cargo rahti restart`, and retry the request."
        }
        Some("browser") => {
            "The server is running the current source, and a page it served reported an error, \
             listed in this report with the `file.rs:line` it was written at when that is \
             known (`browser.problems` in `--json`). Fix the cause, run `cargo rahti restart`, and load the route again."
        }
        Some("unresolved") => {
            "The server is running the current source, but a route that reported an error \
             before the last restart has not been loaded since: each is listed in this \
             report as `unresolved` (`browser.unresolved` in `--json`). Load each such route: it passes once it loads under this boot with no error."
        }
        Some("jobs") => {
            "The server is running the current source, but its job store failed with the \
             store error in this report (`jobs.storeError` in `--json`). Apply the job migrations, then run `cargo rahti restart`."
        }
        _ if report["browser"]["coverage"]["loaded"] == 0 => {
            "The server is running the current source, and no page has been loaded under this \
             boot, so nothing shows a page working. Run `cargo rahti status --visit` to load \
             them in a headless browser, or load each affected route in a browser that is \
             shown, then run `cargo rahti status` again."
        }
        _ if report["browser"]["coverage"]["untested"]
            .as_array()
            .is_some_and(|untested| !untested.is_empty()) =>
        {
            "The server is running the current source. Load the affected routes to verify \
             them: `cargo rahti status --visit` loads the untested ones in a headless browser."
        }
        _ => "The server is running the current source. Load the affected routes to verify them.",
    };
    report["next"] = json!(next);
    if let Some(note) = crate::context::private_visit::pending(&manifest, &report) {
        if report["ok"] == true {
            report["next"] = json!(format!("{next} {}", note["next"].as_str().unwrap()));
        }
        report["notes"].as_array_mut().unwrap().push(note);
    }
    report
}

/// How long `status` waits for the check of a template patch to end.
const CHECK_WAIT: Duration = Duration::from_secs(30);

/// The server's account once the check of a template patch has ended, or
/// what it says when [`CHECK_WAIT`] has passed. `cargo rahti dev` compiles a
/// patched edit right after applying it, and a verdict read in between would
/// be about source nothing has compiled.
fn settled(info: &ServerInfo, mut live: Value) -> Value {
    let began = Instant::now();
    while live["build"] == "checking" && began.elapsed() < CHECK_WAIT {
        std::thread::sleep(Duration::from_millis(100));
        match live_status(info) {
            Some(now) => live = now,
            None => break,
        }
    }
    live
}

/// The build the server was last told of, when it failed: the compiler's
/// output, which `cargo rahti dev` and `cargo rahti restart` hand the server
/// they leave running.
fn failed_build(live: &Value) -> Value {
    if live["build"] != "failed" {
        return Value::Null;
    }
    json!({ "state": "failed", "output": live["buildOutput"] })
}

/// What the server at `info` does not run as the source reads now: `Ok` with
/// the files, none when it is current, and `Err` with the compiler's output
/// when the last build it was told of failed. `None` while a build or the
/// check of a template patch is still running, or nothing answers.
pub fn source_state(root: &Path, info: &ServerInfo) -> Option<Result<Vec<String>, String>> {
    let live = live_status(info)?;
    match live["build"].as_str() {
        Some("failed") => Some(Err(live["buildOutput"].as_str().unwrap_or("").to_string())),
        Some(_) => None,
        None => {
            let changed = changed_since(root, info.started_at_ms);
            Some(Ok(unpatched(root, changed, &live).0))
        }
    }
}

/// `changed` split in two: the files the server does not run as they read
/// now, and the files it does, because it took a template patch made from
/// exactly this text and that edit has since compiled.
fn unpatched(root: &Path, changed: Vec<String>, live: &Value) -> (Vec<String>, Vec<String>) {
    if !live["build"].is_null() {
        return (changed, Vec::new());
    }
    let mark = |file: &str| {
        fs::read_to_string(root.join(file))
            .ok()
            .map(|text| crate::hot::source_mark(&text))
    };
    // A file edited and put back as it was built is neither: the server
    // renders it as it reads.
    changed
        .into_iter()
        .filter(|file| mark(file).is_none_or(|mark| live["restored"][file] != mark.as_str()))
        .partition(|file| mark(file).is_none_or(|mark| live["patched"][file] != mark.as_str()))
}

/// The longest a backend error is quoted in a line of the report.
const MAX_SERVER_ERROR_CHARS: usize = 300;

/// One backend error as a line of the report says it: what recorded it
/// (`rpc`, `page`, `auth`) and the first line of its message.
pub fn server_error_line(error: &Value) -> String {
    let message = error["message"].as_str().unwrap_or_default();
    let message = message.lines().next().unwrap_or_default().trim();
    let message = message.strip_prefix("rahti: ").unwrap_or(message);
    let mut said: String = message.chars().take(MAX_SERVER_ERROR_CHARS).collect();
    if said.len() < message.len() {
        said.push('…');
    }
    match error["target"].as_str().filter(|target| !target.is_empty()) {
        Some(target) => format!("{target}: {said}"),
        None => said,
    }
}

/// Write the verdict into a status report: `failures`, each with a `code`
/// and a `message`, and `ok`, which is true exactly when there are none.
///
/// This is the whole exit-code contract of `cargo rahti status`. A failure is
/// no server, a server whose process aborted, source that does not compile, a server running older source,
/// a script type error, an error a
/// loaded page reported under this boot, a route that reported one before
/// the last restart and has not been loaded since, or a job store that
/// failed. A note — the size of the build output, a page that was not
/// painted, the pages nothing loaded, a page that only redirected or
/// that middleware answered for, an element closed over its content, a component's tag laid out in place of its
/// root, a 5xx answered on purpose — is never one.
pub fn judge(report: &mut Value) {
    let mut failures = Vec::new();
    let mut fail = |code: &str, message: String| {
        failures.push(json!({ "code": code, "message": message }));
    };
    if let Some(crash) = report["crash"].as_str() {
        fail(
            "crashed",
            format!("the development server crashed: {crash}"),
        );
    } else if report["running"] != true {
        fail(
            "not-running",
            "no development server is running".to_string(),
        );
    }
    if report["build"]["state"] == "failed" {
        fail("build", "the source does not compile".to_string());
    } else if report["stale"] == true {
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
    let unresolved: Vec<&str> = report["browser"]["unresolved"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|route| route["route"].as_str())
        .collect();
    if !unresolved.is_empty() {
        fail(
            "unresolved",
            format!(
                "{} route(s) reported an error before the last restart and have not been \
                 loaded since: {}",
                unresolved.len(),
                unresolved.join(", ")
            ),
        );
    }
    let server_errs = report["serverErrors"].as_array();
    if let Some(latest) = server_errs.and_then(|errors| errors.last()) {
        let count = server_errs.map_or(0, Vec::len);
        let latest = server_error_line(latest);
        fail(
            "server",
            match count {
                1 => format!("1 backend error recorded under this boot: {latest}"),
                _ => format!(
                    "{count} backend error(s) recorded under this boot, the latest: {latest}"
                ),
            },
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
