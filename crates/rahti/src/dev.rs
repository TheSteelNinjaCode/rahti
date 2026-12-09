//! Live reload.
//!
//! Two different things change while you work, and they need two different
//! answers:
//!
//! - `public/` is read at runtime, so a stylesheet edit needs no rebuild.
//!   The server watches that directory itself and pushes an event.
//! - `src/app/` and `src/components/` are compiled into the binary by
//!   `rahti-build`, so a page edit needs a rebuild *and* a restart.
//!   Nothing inside a running process can observe that.
//!
//! The second case is handled by not trying to survive it. Every boot gets a
//! fresh id, handed to the browser over SSE. `EventSource` reconnects on its
//! own, so when the watcher respawns the server the client sees a different
//! id and reloads. That means the watcher has to *run* the server, not just
//! check it — plain `cargo watch` type-checks and leaves nothing listening.
//! The alias in `.cargo/config.toml` is the one to use:
//!
//! ```text
//! cargo dev
//! ```
//!
//! A coding agent cannot press Ctrl+C or watch a tab, so a dev server also
//! describes itself. [`announce`] writes `.rahti/dev-server.json` with its
//! address, boot id and a one-run token, and `/__rahti/dev/status` and
//! `/__rahti/dev/shutdown` answer whoever can read that file. `cargo rahti
//! restart`, `cargo rahti status` and the MCP tools are the callers.
//!
//! All of this is off in release builds, and `RAHTI_DEV` overrides either
//! way. When it is off, [`routes`] is an empty `Router` and [`inject`] is a
//! move, so the generated router can wire it in unconditionally.

use std::convert::Infallible;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
#[cfg(feature = "dev-watch")]
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Map, Value, json};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

use crate::document::Insertion;

#[cfg(test)]
#[path = "tests/dev.rs"]
mod tests;

/// Forces dev mode on (`1`, `true`, `on`) or off (`0`, `false`, `off`),
/// whichever way the build profile leans.
pub const DEV_ENV: &str = "RAHTI_DEV";

const SSE_PATH: &str = "/__rahti/dev";
const SCRIPT_PATH: &str = "/__rahti/dev.js";
const LOG_PATH: &str = ".rahti/dev.log";
const LOG_INGEST_PATH: &str = "/__rahti/dev/log";
const STATUS_PATH: &str = "/__rahti/dev/status";
const SHUTDOWN_PATH: &str = "/__rahti/dev/shutdown";
const SERVER_INFO_PATH: &str = ".rahti/dev-server.json";
const TOKEN_HEADER: &str = "x-rahti-dev-token";
const MAX_LOG_BODY: usize = 128 * 1024;
const MAX_LOG_ENTRIES: usize = 50;
const MAX_LOG_FIELD: usize = 16 * 1024;

static LOG_WRITE: Mutex<()> = Mutex::new(());
/// Whether this process writes `.rahti/dev.log`.
static DIAGNOSTICS_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether this process built the dev routes, and so may take the log over
/// once it announces itself as the project's server.
static DEV_ROUTES: AtomicBool = AtomicBool::new(false);
static ANNOUNCED: AtomicBool = AtomicBool::new(false);
static STARTED_AT_MS: OnceLock<u128> = OnceLock::new();

/// Marks a document as already carrying the client.
///
/// `apply_layout` runs once per layout in the chain, so a page with nested
/// layouts passes through injection more than once.
const MARKER: &str = "id=\"rahti-dev\"";

/// A burst of filesystem events for one save collapses into one message.
#[cfg(feature = "dev-watch")]
const DEBOUNCE: Duration = Duration::from_millis(150);

/// Whether live reload is wired up at all.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| match std::env::var(DEV_ENV) {
        Ok(value) => flag(&value),
        Err(_) => cfg!(debug_assertions),
    })
}

/// How `RAHTI_DEV` reads. Anything that is not an "on" word is off, so
/// `RAHTI_DEV=0` in a debug build turns live reload off.
fn flag(value: &str) -> bool {
    matches!(value.trim(), "1" | "true" | "on" | "yes")
}

/// Identifies this process to the browser. Any new value means "you are
/// looking at output from a server that no longer exists".
fn boot_id() -> &'static str {
    static BOOT_ID: OnceLock<String> = OnceLock::new();
    BOOT_ID.get_or_init(|| {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        format!("{nanos:x}-{:x}", std::process::id())
    })
}

/// What the client should do about a change.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(
    all(not(feature = "dev-watch"), not(test)),
    expect(dead_code, reason = "only the `public/` watcher sends a signal")
)]
enum Signal {
    /// Stylesheets only — swap them in place.
    Css,
    /// Anything else under `public/`.
    Reload,
}

impl Signal {
    fn name(self) -> &'static str {
        match self {
            Signal::Css => "css",
            Signal::Reload => "reload",
        }
    }
}

/// The dev routes, or an empty `Router` outside dev mode.
///
/// `public_dir` is the directory to watch — the same path the router serves
/// static files from.
pub fn routes(public_dir: PathBuf) -> Router {
    if !enabled() {
        return Router::new();
    }

    // Capacity is generous because a client that falls behind gets lagged
    // off the channel, and a dropped reload is a change you never see.
    let (tx, _) = broadcast::channel::<Signal>(64);
    watch_public(public_dir, tx.clone());
    if !cfg!(test) {
        DEV_ROUTES.store(true, Ordering::Release);
        // A test binary builds this router too, and must neither wipe nor
        // write the log of a server that is running. An announced server owns
        // the file, so a process that finds one stays out of it until its own
        // `announce` — which only a process serving on a listener makes —
        // takes the file over. A test suite never announces, so it never
        // appends to the running server's diagnostics.
        if !Path::new(SERVER_INFO_PATH).exists() {
            init_diagnostics();
            DIAGNOSTICS_ACTIVE.store(true, Ordering::Release);
        }
    }

    println!(
        "Rahti dev: live reload and diagnostics on, boot {}",
        boot_id()
    );
    println!("Rahti dev: browser/backend diagnostics -> {LOG_PATH}");

    Router::new()
        .route(SSE_PATH, get(move || stream(tx.subscribe())))
        .route(SCRIPT_PATH, get(script))
        .route(LOG_INGEST_PATH, post(browser_log))
        .route(STATUS_PATH, get(status))
        .route(SHUTDOWN_PATH, post(shutdown))
}

/// The credential tooling proves it can read `.rahti/dev-server.json` with.
///
/// A dev server listens on every interface by default, and these routes
/// expose job errors and stop the process, so being on the network is not
/// enough. Random per process, and never logged or written anywhere else.
fn token() -> &'static str {
    static TOKEN: OnceLock<String> = OnceLock::new();
    TOKEN.get_or_init(|| {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).expect("the operating system's random source");
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    })
}

fn authorized(headers: &HeaderMap) -> bool {
    let Some(given) = headers.get(TOKEN_HEADER) else {
        return false;
    };
    let (given, expected) = (given.as_bytes(), token().as_bytes());
    given.len() == expected.len()
        && given
            .iter()
            .zip(expected)
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// What tooling needs to find this process, written once it can be reached.
///
/// Only with the dev routes installed, so a test binary that binds a listener
/// for its own reasons does not claim to be the project's server.
pub(crate) fn announce(listener: &tokio::net::TcpListener) {
    if !DEV_ROUTES.load(Ordering::Acquire) {
        return;
    }
    let Ok(address) = listener.local_addr() else {
        return;
    };
    init_diagnostics();
    let started = *STARTED_AT_MS.get_or_init(now_millis);
    let info = json!({
        "pid": std::process::id(),
        "url": crate::local_url(listener),
        "address": crate::listen::local_address(address),
        "boot": boot_id(),
        "token": token(),
        "startedAtMs": started,
    });
    match std::fs::write(SERVER_INFO_PATH, format!("{info}\n")) {
        Ok(()) => {
            ANNOUNCED.store(true, Ordering::Release);
            DIAGNOSTICS_ACTIVE.store(true, Ordering::Release);
        }
        Err(error) => eprintln!("rahti dev: cannot write {SERVER_INFO_PATH}: {error}"),
    }
}

/// Take the announcement back on a clean exit. A file left by a crash is told
/// apart by asking the address it names.
pub(crate) fn retire() {
    if ANNOUNCED.swap(false, Ordering::AcqRel) {
        let _ = std::fs::remove_file(SERVER_INFO_PATH);
    }
}

async fn status(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({
        "boot": boot_id(),
        "pid": std::process::id(),
        "startedAtMs": STARTED_AT_MS.get(),
        "jobs": crate::jobs::status().await,
    }))
    .into_response()
}

/// The same graceful path as Ctrl+C: requests drain, then jobs.
async fn shutdown(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    crate::shutdown::begin();
    StatusCode::ACCEPTED.into_response()
}

/// Make the browser revalidate instead of trusting its own cache.
///
/// `ServeDir` sends `Last-Modified` and no `Cache-Control`, and a response
/// with no explicit freshness is one a browser may cache *heuristically* —
/// RFC 9111 §4.2.2, in practice a tenth of the file's age. A stylesheet that
/// has sat unmodified for a day is thus good for hours, so a rebuild does not
/// reach the page: the reload fires, the request is made, and the cache
/// answers it. Nothing looks broken, the CSS is simply old.
///
/// `no-cache` does not mean "do not store" — it means "ask first". The
/// conditional request still gets a 304 when nothing changed, so this costs
/// a header and buys a stylesheet that is never stale.
///
/// Dev only: a production build wants those heuristics. An explicit response
/// policy such as a probe's `no-store` is stricter and remains authoritative.
pub fn revalidate() -> RevalidateLayer {
    RevalidateLayer
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct RevalidateLayer;

impl<S> tower::Layer<S> for RevalidateLayer {
    type Service = RevalidateService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RevalidateService { inner }
    }
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct RevalidateService<S> {
    inner: S,
}

/// What the inner service answers with, on its way out through [`ask_first`].
type Answer<B, E> = Result<Response<B>, E>;

impl<S, B> tower::Service<axum::extract::Request> for RevalidateService<S>
where
    S: tower::Service<axum::extract::Request, Response = Response<B>>,
{
    type Response = Response<B>;
    type Error = S::Error;
    type Future =
        futures_util::future::Map<S::Future, fn(Answer<B, S::Error>) -> Answer<B, S::Error>>;

    fn poll_ready(
        &mut self,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: axum::extract::Request) -> Self::Future {
        futures_util::FutureExt::map(self.inner.call(request), ask_first)
    }
}

fn ask_first<B, E>(answer: Answer<B, E>) -> Answer<B, E> {
    answer.map(|mut response| {
        if enabled() && !response.headers().contains_key(header::CACHE_CONTROL) {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        }
        response
    })
}

/// The client, for a document that does not have it yet.
///
/// Asked by the root layout's wrap and the generated 404 document, which are
/// what own `</body>`; the marker leaves a document that already carries it
/// alone.
pub(crate) fn insertion(html: &str) -> Option<Insertion> {
    (enabled() && !crate::document::contains(html, MARKER)).then(|| client_insertion(html))
}

/// Where the client goes in a document.
fn client_insertion(html: &str) -> Insertion {
    // A classic script at the end of the parsed body executes before deferred
    // module scripts from the document head. That lets it wrap `console` and
    // install global error listeners before PulsePoint's `mount()` can report
    // its first warning or failure.
    let tag = format!("<script {MARKER} src=\"{SCRIPT_PATH}\"></script>");

    // Last `</body>`, so a literal one inside page content cannot capture
    // the tag. `</html>` covers documents that omit the body close tag, and a
    // fragment gets it appended.
    let at = html
        .rfind("</body>")
        .or_else(|| html.rfind("</html>"))
        .unwrap_or(html.len());
    Insertion::before(at, tag)
}

/// The client written into a document, the way a layout does it.
#[cfg(test)]
fn insert_client(html: String) -> String {
    let insertion = client_insertion(&html);
    crate::document::assemble(html, vec![insertion])
}

/// A whole pass: nothing when the document already has the client.
#[cfg(test)]
fn inject(html: String) -> String {
    let plan = insertion(&html).into_iter().collect();
    crate::document::assemble(html, plan)
}

/// The native bridge's allowlist, as the simulated bridge offers it:
/// `(command, capability, the one platform that has it)`.
///
/// A copy of `rahti_native::capabilities::commands()`, which is the
/// authority: `rahti` does not depend on the packaging crate, because a
/// project that never packages must not compile it. A command added there is
/// added here in the same release, or the simulator answers `has(...)` with
/// `false` for it and a page takes its web fallback in the browser.
const NATIVE_COMMANDS: &[(&str, &str, Option<&str>)] = &[
    ("platform", "platform", None),
    ("app_version", "app-version", None),
    ("app_data_dir", "app-data-dir", None),
    ("open_external", "open-external", None),
    ("choose_file", "choose-file", None),
    ("alert", "alert", None),
    ("confirm", "confirm", None),
    ("notification_permission", "notification-permission", None),
    ("notify", "notify", None),
    ("haptic", "haptic", Some("android")),
    ("toast", "toast", Some("android")),
    ("share", "share", Some("android")),
    ("push_token", "push-token", Some("android")),
];

/// Where `dev.js` takes the command list.
const NATIVE_COMMANDS_SLOT: &str = "[/* rahti:native-commands */]";

/// The dev client, with the native command list written into it.
fn client_script() -> &'static str {
    static SCRIPT: OnceLock<String> = OnceLock::new();
    SCRIPT.get_or_init(|| {
        let commands: Vec<Value> = NATIVE_COMMANDS
            .iter()
            .map(|(name, capability, only)| {
                json!({ "name": name, "capability": capability, "only": only })
            })
            .collect();
        include_str!("dev.js").replace(NATIVE_COMMANDS_SLOT, &Value::Array(commands).to_string())
    })
}

async fn script() -> Response {
    let mut res = client_script().into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/javascript; charset=utf-8"),
    );
    // The file is compiled in, so a stale copy would outlive a rebuild.
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// Receive warnings and errors captured by the injected browser client.
///
/// This route exists only when dev mode does. The body and each field are
/// bounded because a malformed page must not be able to grow a developer's
/// disk without limit.
async fn browser_log(body: Bytes) -> Response {
    if body.len() > MAX_LOG_BODY {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }

    let entries = match browser_entries(&body) {
        Ok(entries) => entries,
        Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
    };

    for entry in entries {
        let level = entry
            .get("level")
            .and_then(Value::as_str)
            .unwrap_or("error");
        let message = entry
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("browser diagnostic");
        let url = entry.get("url").and_then(Value::as_str).unwrap_or("");
        let source = source_of(&entry);
        let component = entry
            .get("component")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(|value| format!(" [{value}]"))
            .unwrap_or_default();
        let url = if url.is_empty() {
            String::new()
        } else {
            format!(" — {url}")
        };

        let file = entry
            .get("file")
            .and_then(Value::as_str)
            .map(|file| format!(" ({file})"))
            .unwrap_or_default();

        // A page load, and the animation frame that follows one, are evidence
        // for tooling, not a problem to report.
        if level != "load" && level != "frame" {
            eprintln!(
                "rahti browser {level}: {}{component}{file}{url}{source}",
                limit(message, 1000)
            );
        }
        append_diagnostic(entry);
    }

    StatusCode::NO_CONTENT.into_response()
}

fn browser_entries(body: &[u8]) -> Result<Vec<Value>, &'static str> {
    let value: Value =
        serde_json::from_slice(body).map_err(|_| "rahti dev: diagnostic body is not JSON")?;
    let values = value
        .as_array()
        .ok_or("rahti dev: diagnostic body must be an array")?;

    let mut entries = Vec::with_capacity(values.len().min(MAX_LOG_ENTRIES));
    for value in values.iter().take(MAX_LOG_ENTRIES) {
        let Some(input) = value.as_object() else {
            continue;
        };

        let mut entry = Map::new();
        entry.insert("kind".into(), Value::String("browser".into()));
        entry.insert("receivedAtMs".into(), json!(now_millis()));
        entry.insert("boot".into(), Value::String(boot_id().to_string()));

        for field in [
            "level",
            "message",
            "stack",
            "url",
            "source",
            "component",
            "timestamp",
            "visibility",
        ] {
            if let Some(text) = input.get(field).and_then(Value::as_str) {
                entry.insert(field.into(), Value::String(limit(text, MAX_LOG_FIELD)));
            }
        }
        for field in ["line", "column"] {
            if let Some(number) = input.get(field).and_then(Value::as_u64) {
                entry.insert(field.into(), json!(number));
            }
        }

        if let Some(file) = source_file(&entry, component_files()) {
            entry.insert("file".into(), Value::String(file));
        }

        entry
            .entry("level")
            .or_insert_with(|| Value::String("error".into()));
        entry
            .entry("message")
            .or_insert_with(|| Value::String("browser diagnostic".into()));
        entries.push(Value::Object(entry));
    }
    Ok(entries)
}

/// The application file a browser diagnostic came from, when it names a
/// component the build manifest knows — so whoever reads `.rahti/dev.log`
/// (very often a coding agent) opens the right file without decoding hashed
/// boundary names.
///
/// A component is named by the runtime's `component` field (`page_33bf1147
/// (main)`), or by a stack frame in the client registry —
/// `at page_33bf1147 (…/_rahti/client.js:12:5)` — whose function `html!`
/// names after the component's boundary.
fn source_file(
    entry: &Map<String, Value>,
    files: &std::collections::HashMap<String, String>,
) -> Option<String> {
    if files.is_empty() {
        return None;
    }
    let named = entry
        .get("component")
        .and_then(Value::as_str)
        .and_then(|component| component.split_whitespace().next())
        .and_then(|id| files.get(id));
    if let Some(file) = named {
        return Some(file.clone());
    }
    ["stack", "message", "source"]
        .iter()
        .filter_map(|field| entry.get(*field).and_then(Value::as_str))
        .flat_map(str::lines)
        .filter(|line| line.contains(crate::client::PATH))
        .filter_map(|line| line.trim().strip_prefix("at "))
        .filter_map(|frame| frame.split(" (").next())
        .find_map(|id| files.get(id).cloned())
}

/// Boundary id → source file, from `.rahti/manifest.json`, read once. Empty
/// when there is no manifest (a test, a binary run outside its project).
fn component_files() -> &'static std::collections::HashMap<String, String> {
    static FILES: OnceLock<std::collections::HashMap<String, String>> = OnceLock::new();
    FILES.get_or_init(|| {
        std::fs::read_to_string(Path::new(".rahti").join("manifest.json"))
            .map(|json| files_from_manifest(&json))
            .unwrap_or_default()
    })
}

/// The `component` → `file` pairs of every route, layout, error boundary and
/// loading region in a build manifest.
fn files_from_manifest(json: &str) -> std::collections::HashMap<String, String> {
    let mut files = std::collections::HashMap::new();
    let Ok(manifest) = serde_json::from_str::<Value>(json) else {
        return files;
    };
    for section in ["routes", "layouts", "errors", "loading"] {
        for item in manifest
            .get(section)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(component), Some(file)) = (
                item.get("component").and_then(Value::as_str),
                item.get("file").and_then(Value::as_str),
            ) {
                files.insert(component.to_string(), file.to_string());
            }
        }
    }
    files
}

fn source_of(entry: &Value) -> String {
    let source = entry.get("source").and_then(Value::as_str).unwrap_or("");
    let line = entry.get("line").and_then(Value::as_u64);
    let column = entry.get("column").and_then(Value::as_u64);

    match (source.is_empty(), line, column) {
        (false, Some(line), Some(column)) => format!(" — {source}:{line}:{column}"),
        (false, Some(line), None) => format!(" — {source}:{line}"),
        (false, None, _) => format!(" — {source}"),
        _ => String::new(),
    }
}

fn limit(value: &str, max: usize) -> String {
    if value.len() <= max {
        return value.to_string();
    }
    let mut end = max;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…[truncated]", &value[..end])
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0)
}

/// Mirror one framework-handled backend diagnostic into the same file the
/// browser bridge uses. Application logging remains the application's choice;
/// this covers the failures Rahti itself turns into page or RPC responses.
pub(crate) fn record_server(level: &str, target: &str, message: &str) {
    if !DIAGNOSTICS_ACTIVE.load(Ordering::Acquire) {
        if crate::observability::enabled() {
            crate::observability::record(level, target, message);
        } else {
            eprintln!("{message}");
        }
        return;
    }
    eprintln!("{message}");
    append_diagnostic(json!({
        "kind": "server",
        "receivedAtMs": now_millis(),
        "boot": boot_id(),
        "level": level,
        "target": target,
        "message": limit(message, MAX_LOG_FIELD),
    }));
}

fn init_diagnostics() {
    if cfg!(test) {
        return;
    }
    static INITIALIZED: OnceLock<()> = OnceLock::new();
    INITIALIZED.get_or_init(|| {
        if let Some(parent) = Path::new(LOG_PATH).parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            eprintln!("rahti dev: cannot create {}: {error}", parent.display());
            return;
        }

        let session = json!({
            "kind": "session",
            "receivedAtMs": now_millis(),
            "boot": boot_id(),
            "message": "Rahti development diagnostics started",
        });
        let contents = format!("{session}\n");
        if let Err(error) = std::fs::write(LOG_PATH, contents) {
            eprintln!("rahti dev: cannot initialize {LOG_PATH}: {error}");
        }
    });
}

fn append_diagnostic(value: Value) {
    if !DIAGNOSTICS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let Ok(_guard) = LOG_WRITE.lock() else {
        return;
    };
    let mut file = match OpenOptions::new().create(true).append(true).open(LOG_PATH) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("rahti dev: cannot open {LOG_PATH}: {error}");
            return;
        }
    };
    if let Err(error) = writeln!(file, "{value}") {
        eprintln!("rahti dev: cannot write {LOG_PATH}: {error}");
    }
}

async fn stream(
    rx: broadcast::Receiver<Signal>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    // The boot id goes out first so a client that reconnects after a
    // restart learns about it immediately rather than on the next edit.
    let boot = tokio_stream::once(Ok(Event::default().event("boot").data(boot_id())));

    let updates = BroadcastStream::new(rx)
        .filter_map(Result::ok)
        .map(|signal| Ok(Event::default().event(signal.name()).data("")));

    // A stream that stays pending until shutdown, then yields one `None`.
    //
    // `watch` runs now, while the request is being set up, rather than at
    // first poll — a broadcast receiver only hears what is sent after it
    // subscribes, so a later subscription could miss the signal entirely.
    let stop = tokio_stream::once(crate::shutdown::watch()).then(|shutdown| async {
        shutdown.fired().await;
        None
    });

    // The events above have no natural end: they run for as long as the page
    // is open. `axum::serve` shuts down by waiting for open connections, so
    // without an end of its own this one response would hold Ctrl+C forever.
    // Wrapping every event in `Some` and merging the `None` gives the stream
    // a terminator, and `map_while` stops the moment it arrives.
    let events = boot
        .chain(updates)
        .map(Some)
        .merge(stop)
        .map_while(|event| event);

    // Keep-alive comments stop an idle proxy, or the browser, from deciding
    // the connection died.
    Sse::new(events).keep_alive(KeepAlive::default())
}

/// Watch `public/` on a plain thread.
///
/// `notify` hands events to a blocking `std` channel, and the loop below is
/// what keeps the watcher alive — dropping it stops the watch.
#[cfg(feature = "dev-watch")]
fn watch_public(dir: PathBuf, tx: broadcast::Sender<Signal>) {
    std::thread::spawn(move || {
        use notify::{EventKind, RecursiveMode, Watcher};

        let (raw_tx, raw_rx) = std::sync::mpsc::channel();
        let mut watcher = match notify::recommended_watcher(raw_tx) {
            Ok(watcher) => watcher,
            Err(e) => {
                eprintln!("rahti dev: cannot start the file watcher: {e}");
                return;
            }
        };

        if let Err(e) = watcher.watch(&dir, RecursiveMode::Recursive) {
            // Not fatal: the boot-id half of live reload still works, and
            // that is the half that covers Rust changes.
            eprintln!("rahti dev: cannot watch {}: {e}", dir.display());
            return;
        }

        let mut last: Option<Instant> = None;
        for event in raw_rx {
            let Ok(event) = event else { continue };
            if !matches!(
                event.kind,
                EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
            ) {
                continue;
            }
            if last.is_some_and(|at| at.elapsed() < DEBOUNCE) {
                continue;
            }
            last = Some(Instant::now());

            let css_only = !event.paths.is_empty() && event.paths.iter().all(is_css);
            // Fails only when nothing is connected, which is not an error.
            let _ = tx.send(if css_only {
                Signal::Css
            } else {
                Signal::Reload
            });
        }
    });
}

#[cfg(feature = "dev-watch")]
fn is_css(path: &PathBuf) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("css"))
}

/// Without the watcher, the boot-id half of live reload is the whole of it.
///
/// A packaged native application is the case this exists for: its assets were
/// staged into internal storage at install time and nothing is going to edit
/// them, so there is nothing to watch and `notify` is a dependency it does not
/// need to compile. The reload stream and the diagnostics endpoint are
/// unaffected — only the filesystem push is gone.
#[cfg(not(feature = "dev-watch"))]
fn watch_public(_dir: PathBuf, _tx: broadcast::Sender<Signal>) {}
