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
//! fresh id, handed to the browser over SSE and answered at
//! `/__rahti/dev/boot`. A client that loses its stream asks that address
//! several times a second, so it reloads as soon as a server with a different
//! id answers. `cargo rahti dev`, which the `cargo dev` alias in
//! `.cargo/config.toml` runs, is what rebuilds and replaces the server:
//!
//! ```text
//! cargo dev
//! ```
//!
//! A build takes seconds and can fail, and the page should say so. Whoever
//! builds tells the running server at `/__rahti/dev/build`, and the server
//! passes it to every open page as a `build` event: a badge while the build
//! runs, the compiler's errors over the page when it fails.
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

#[cfg(feature = "dev-watch")]
use std::collections::HashMap;
use std::convert::Infallible;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, OnceLock};
#[cfg(feature = "dev-watch")]
use std::time::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

#[path = "dev_database.rs"]
pub mod database;
#[path = "dev_performance.rs"]
pub(crate) mod performance;

#[path = "dev_session.rs"]
mod session;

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
const BOOT_PATH: &str = "/__rahti/dev/boot";
const BUILD_PATH: &str = "/__rahti/dev/build";
const PATCH_PATH: &str = "/__rahti/dev/patch";
const DELAY_PATH: &str = "/__rahti/dev/database-delay";
/// The longest template patch taken.
const MAX_PATCH_BODY: usize = 2 * 1024 * 1024;
/// The longest build report taken, and the longest compiler output shown.
const MAX_BUILD_BODY: usize = 256 * 1024;
const MAX_BUILD_MESSAGE: usize = 64 * 1024;
/// How long a browser waits before it opens the event stream again. Its own
/// default is seconds, which a restart would spend on a page that is ready.
const RECONNECT: Duration = Duration::from_millis(250);
const SERVER_INFO_PATH: &str = ".rahti/dev-server.json";
const TOKEN_HEADER: &str = "x-rahti-dev-token";
const MAX_LOG_BODY: usize = 128 * 1024;
const MAX_LOG_ENTRIES: usize = 50;
const MAX_LOG_FIELD: usize = 16 * 1024;
/// The most places one diagnostic names for code written in several.
const MAX_ORIGINS: usize = 5;
/// The most error records one route carries into the next boot, and the most
/// routes that carry any.
const MAX_CARRIED_PER_ROUTE: usize = 5;
const MAX_CARRIED_ROUTES: usize = 50;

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
    expect(dead_code, reason = "only the `public/` watcher sends these two")
)]
enum Signal {
    /// Stylesheets only — swap them in place.
    Css,
    /// Anything else under `public/` that is not data the application stored.
    Reload,
    /// A build of the next server started, failed or finished: show what
    /// [`BUILD`] holds.
    Build,
    /// A dev browser-session approval request or grant changed.
    Session,
}

impl Signal {
    fn name(self) -> &'static str {
        match self {
            Signal::Css => "css",
            Signal::Reload => "reload",
            Signal::Build => "build",
            Signal::Session => "session",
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
    let project = std::env::current_dir().unwrap_or_default();
    watch_public(public_dir, project, tx.clone());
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

    let builds = tx.clone();
    let patches = tx.clone();
    let session_req = tx.clone();
    let session_resp = tx.clone();
    let session_rev = tx.clone();
    Router::new()
        .route(SSE_PATH, get(move || stream(tx.subscribe())))
        .route(SCRIPT_PATH, get(script))
        .route(BOOT_PATH, get(boot))
        .route(
            BUILD_PATH,
            post(move |headers, body| build_report(builds.clone(), headers, body)),
        )
        .route(
            PATCH_PATH,
            post(move |headers, body| template_patch(patches.clone(), headers, body)),
        )
        .route(LOG_INGEST_PATH, post(browser_log))
        .route(STATUS_PATH, get(status))
        .route(SHUTDOWN_PATH, post(shutdown))
        .route(DELAY_PATH, post(database_delay))
        .route(session::STATUS_PATH, get(session::status))
        .route(
            session::REQUEST_PATH,
            post(move |headers, body| session::request(session_req.clone(), headers, body)),
        )
        .route(session::MINT_PATH, post(session::mint))
        .route(
            session::REVOKE_PATH,
            post(move |headers| session::revoke(session_rev.clone(), headers)),
        )
        .route(session::APPROVE_PAGE_PATH, get(session::approve_page))
        .route(
            session::RESPOND_PATH,
            post(move |headers, body| session::respond(session_resp.clone(), headers, body)),
        )
        .route(session::REDEEM_PATH, get(session::redeem))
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
            // What marks this session as the project's server: see
            // `carry_over`.
            append_diagnostic(json!({
                "kind": "listening",
                "receivedAtMs": now_millis(),
                "boot": boot_id(),
            }));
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

// A literal exception below a parameter may affect only some URLs. Never classify
// a whole pattern by testing a fabricated identifier against the session guard.
fn uniform_policy(
    settings: &crate::auth::AuthSettings,
    pattern: &str,
    localized: bool,
) -> Option<&'static str> {
    let path = if localized {
        ["/{locale}", "/{lang}"]
            .iter()
            .find_map(|prefix| {
                let suffix = pattern.strip_prefix(prefix)?;
                if suffix.is_empty() {
                    Some("/")
                } else {
                    suffix.starts_with('/').then_some(suffix)
                }
            })
            .unwrap_or(pattern)
    } else {
        pattern
    };
    if path.contains('{') {
        let scopes = if settings.all_private {
            &settings.public_routes
        } else {
            &settings.private_routes
        };
        for scope in settings.auth_routes.iter().chain(scopes) {
            for (rule, segment) in scope
                .trim()
                .split('/')
                .filter(|s| !s.is_empty())
                .zip(path.split('/').filter(|s| !s.is_empty()))
            {
                if rule.starts_with(['[', '{']) || segment.starts_with('{') {
                    return None;
                }
                if rule != segment {
                    break;
                }
            }
        }
    }
    Some(if settings.is_auth_route(path) {
        "sign-in"
    } else if settings.is_private_route(path) {
        "private"
    } else {
        "public"
    })
}

fn page_policies() -> Vec<Value> {
    let settings = crate::auth::settings();
    let manifest = written();
    manifest
        .routes
        .iter()
        .map(|(url, _)| url)
        .chain(manifest.apis.iter().map(|(url, _)| url))
        .filter_map(|url| {
            let policy = uniform_policy(&settings, url, manifest.localized)?;
            Some(json!({"pattern":url,"policy":policy}))
        })
        .collect()
}

async fn status(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({
        "boot": boot_id(),
        "pid": std::process::id(),
        "startedAtMs": STARTED_AT_MS.get(),
        "build": build_state(),
        "buildOutput": build_output(),
        "patched": crate::hot::patched(false),
        "restored": crate::hot::patched(true),
        "jobs": crate::jobs::status().await,
        "allocations": crate::memory::sample(),
        "devSession": session::summary(),
        "performance": performance::report(),
        "apis": performance::api_report(),
        "database": database::report(),
        "pagePolicies":page_policies(),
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

/// Put the database further away for as long as `cargo rahti profile`
/// measures, or back: the body is the milliseconds a trip takes, 0 to end.
async fn database_delay(headers: HeaderMap, body: String) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Ok(ms) = body.trim().parse() else {
        return (StatusCode::BAD_REQUEST, "expected milliseconds").into_response();
    };
    match database::simulate(ms) {
        Ok(ran) => Json(ran).into_response(),
        Err(message) => (StatusCode::BAD_REQUEST, message).into_response(),
    }
}

/// Which server this is, for a page whose event stream ended: a different
/// answer than the one it loaded under means it is stale.
async fn boot() -> Response {
    let mut response = boot_id().into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The build every open page is told about, as the `build` event's data:
/// `{"state":"building"}` or `{"state":"failed","message":"…"}`. `None` when
/// there is nothing to show.
static BUILD: Mutex<Option<String>> = Mutex::new(None);

/// What a `build` event carries when there is nothing to show.
const BUILD_CLEAR: &str = r#"{"state":"ok"}"#;

/// What a `build` event carries while a template patch this server took is
/// being compiled by the tool that sent it.
const CHECKING: &str = r#"{"state":"checking"}"#;

/// What the event for `signal` carries. A browser drops an event that
/// carries no data, so a signal with nothing to say carries its own name.
fn signal_data(signal: Signal) -> String {
    match signal {
        Signal::Build => build_data().unwrap_or_else(|| BUILD_CLEAR.to_string()),
        Signal::Session => session::sse_data(),
        Signal::Css | Signal::Reload => signal.name().to_string(),
    }
}

/// What the compiler said of a build that failed.
fn build_output() -> Option<String> {
    let report: Value = serde_json::from_str(&build_data()?).ok()?;
    Some(report["message"].as_str()?.to_string())
}

/// `building`, `checking` or `failed`, or `None` when no build is reported.
fn build_state() -> Option<String> {
    let report: Value = serde_json::from_str(&build_data()?).ok()?;
    Some(report["state"].as_str()?.to_string())
}

/// The event data for a build report, `None` for one that clears the page.
///
/// A report is `{"state": "building" | "checking" | "failed" | "ok", "message": "…"}`,
/// and the message is the compiler's output, shown as text.
fn build_event(body: &[u8]) -> Result<Option<String>, &'static str> {
    let report: Value =
        serde_json::from_slice(body).map_err(|_| "rahti dev: build report is not JSON")?;
    let message = report.get("message").and_then(Value::as_str).unwrap_or("");
    match report.get("state").and_then(Value::as_str) {
        Some("ok") => Ok(None),
        Some("building") => Ok(Some(json!({ "state": "building" }).to_string())),
        Some("checking") => Ok(Some(CHECKING.to_string())),
        Some("failed") => Ok(Some(
            json!({ "state": "failed", "message": limit(message, MAX_BUILD_MESSAGE) }).to_string(),
        )),
        _ => Err("rahti dev: build state must be building, checking, failed or ok"),
    }
}

/// Take a build report from the tool that is building, and show it on every
/// open page. Only a caller that can read `.rahti/dev-server.json` is heard.
async fn build_report(tx: broadcast::Sender<Signal>, headers: HeaderMap, body: Bytes) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if body.len() > MAX_BUILD_BODY {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let event = match build_event(&body) {
        Ok(event) => event,
        Err(message) => return (StatusCode::BAD_REQUEST, message).into_response(),
    };
    if let Ok(mut build) = BUILD.lock() {
        *build = event;
    }
    // Fails only when no page is open, which is not an error.
    let _ = tx.send(Signal::Build);
    StatusCode::NO_CONTENT.into_response()
}

/// Take an edit to one file's templates from the development tool and
/// reload every open page: see [`crate::hot`]. A patch that does not fit what
/// was compiled changes nothing and is answered `409` with the reason, and
/// the tool builds instead. `205` says pages render differently now and the
/// tool owes the edit a compile; `204` says the edit changed nothing a page
/// renders.
async fn template_patch(
    tx: broadcast::Sender<Signal>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if body.len() > MAX_PATCH_BODY {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Ok(patch) = serde_json::from_slice::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "rahti dev: patch is not JSON").into_response();
    };
    match crate::hot::apply(&patch) {
        Ok(false) => StatusCode::NO_CONTENT.into_response(),
        Ok(true) => {
            // Nothing has compiled the edit yet: the tool does that next and
            // reports how it went.
            if let Ok(mut build) = BUILD.lock() {
                *build = Some(CHECKING.to_string());
            }
            // What a page showed before this is not what it shows now: the
            // record is where the evidence of a status report starts again.
            // `routes` is the pages a template of the file has rendered for,
            // and `null` when that is not known, which is every page.
            append_diagnostic(json!({
                "kind": "patch",
                "receivedAtMs": now_millis(),
                "boot": boot_id(),
                "file": patch["file"],
                "routes": patch["file"].as_str().and_then(crate::hot::routes_rendering),
            }));
            performance::clear();
            database::clear();
            let _ = tx.send(Signal::Reload);
            StatusCode::RESET_CONTENT.into_response()
        }
        Err(why) => (StatusCode::CONFLICT, why).into_response(),
    }
}

/// The data of a `build` event sent now.
fn build_data() -> Option<String> {
    BUILD.lock().ok().and_then(|build| build.clone())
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

        // The line the failing code was written on says more than the file.
        let file = match entry["at"][0].as_str() {
            Some(at) => format!(" ({at})"),
            None => entry
                .get("file")
                .and_then(Value::as_str)
                .map(|file| format!(" ({file})"))
                .unwrap_or_default(),
        };

        // A page load, the animation frame that follows one, and a page left
        // before that frame are evidence for tooling, not a problem to report.
        if !matches!(level, "load" | "frame" | "left") {
            eprintln!(
                "rahti browser {level}: {}{component}{file}{url}{source}",
                limit(message, 1000)
            );
            if let Some(calls) = entry.get("calledFrom").and_then(Value::as_array) {
                for site in calls.iter().filter_map(Value::as_str) {
                    eprintln!("  called from {site}");
                }
            }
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
            "block",
            "focused",
            "expression",
            "timestamp",
            "visibility",
            "element",
            "tag",
            "container",
            "property",
            "cause",
            "surface",
            "color",
            "background",
            "scheme",
            "viewport",
        ] {
            if let Some(text) = input.get(field).and_then(Value::as_str) {
                entry.insert(field.into(), Value::String(limit(text, MAX_LOG_FIELD)));
            }
        }
        for field in [
            "line",
            "column",
            "afterMs",
            "height",
            "contentHeight",
            "containerHeight",
            "count",
        ] {
            if let Some(number) = input.get(field).and_then(Value::as_u64) {
                entry.insert(field.into(), json!(number));
            }
        }
        if let Some(ratio) = input.get("ratio").and_then(Value::as_f64) {
            entry.insert("ratio".into(), json!(ratio));
        }

        // The runtime can hand over its own handle for a boundary, a counter
        // that names nothing in the source. The key it wrote says which.
        if named_key(text_of(&entry, "component")).is_none()
            && let Some(key) = reported_component(&entry)
        {
            entry.insert("component".into(), Value::String(key));
        }
        if let Some(file) = source_file(&entry) {
            entry.insert("file".into(), Value::String(file));
        }
        crate::client::Origins::with_current(|origins| {
            locate(&mut entry, origins, written());
        });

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

/// The application file a browser diagnostic came from, when it names the
/// component that failed: the file its description key starts with, so
/// whoever reads `.rahti/dev.log` (very often a coding agent) opens the
/// right file.
fn source_file(entry: &Map<String, Value>) -> Option<String> {
    reported_component(entry).map(|key| key_file(&key).to_string())
}

/// The file a description key names: a route file's path, or the part of a
/// client component's `file#Function` before the `#`.
fn key_file(key: &str) -> &str {
    key.split('#').next().unwrap_or(key)
}

/// Name the Rust lines the failing client code of a browser diagnostic was
/// written on, as `at`, and the code itself, as `expression`.
///
/// `html!` records where it compiled each binding, handler and script, so
/// three things in a record find the place, tried in this order:
///
/// 1. a stack frame in the client registry (`/_rahti/client.js:373:6`), in
///    `message`, then `stack`, then an `uncaught` record's `source` and
///    `line` — the code that threw, and inside a script the line it threw on;
/// 2. `expression`, the failing code's source as the runtime reported it;
/// 3. the source the runtime quotes in its message: `Template Expression
///    Failed: "…"` and `Failed to eval "…"`.
///
/// One source written in several templates has several places, and only one
/// of them ran. They are narrowed, by each of these that leaves any:
///
/// 1. the block the runtime named — `block`, the id as the server wrote it,
///    else `component`, else `component "…"` in its message — which `html!`
///    recorded with each place, a block of exactly that name before an
///    instance of one;
/// 2. when no place is that block's, the code was handed to it: written in
///    one block and placed in another, as fragment-rooted children and a
///    template built in a `let` are. The places the page's render handed to
///    that block, then the files of the route the page was on — its
///    `page.rs` and the layouts around it — then the files the block is
///    written in;
/// 3. when places are that block's, the files it is written in, then the
///    route's.
///
/// Places still more than one are all written, in file and line order, with
/// `atAmbiguous`: nothing says which one ran. A `file` is named only when
/// they are all in it.
///
/// A frame inside a script names the line that threw. When the runtime also
/// reported the binding or handler that called into the script, its places
/// are `calledFrom`.
fn locate(entry: &mut Map<String, Value>, origins: &crate::client::Origins, written: &Written) {
    let text = |field: &str| entry.get(field).and_then(Value::as_str).unwrap_or("");
    let framed = [text("message"), text("stack")]
        .iter()
        .flat_map(|text| text.lines())
        .find_map(registry_line)
        .or_else(|| {
            text("source")
                .contains(crate::client::PATH)
                .then(|| entry.get("line").and_then(Value::as_u64))
                .flatten()
                .and_then(|line| usize::try_from(line).ok())
        })
        .and_then(|line| origins.of_module_line(line));
    let reported = (!text("expression").is_empty())
        .then(|| text("expression").to_string())
        .or_else(|| quoted_source(text("message"), origins));
    let of_reported = |reported: &Option<String>| {
        reported
            .as_deref()
            .map(|source| origins.of_source(source))
            .unwrap_or_default()
    };
    let (expression, mut places, mut called_from) = match framed {
        // The frame is the reported code itself.
        Some((Some(source), places)) => (Some(source.to_string()), places, Vec::new()),
        // The frame is a line of a script the reported code called into.
        Some((None, places)) => (reported.clone(), places, of_reported(&reported)),
        None => (reported.clone(), of_reported(&reported), Vec::new()),
    };

    let component = reported_component(entry);
    let mut component_files: Vec<String> = component
        .iter()
        .flat_map(|id| origins.files_of_component(id))
        .map(str::to_string)
        .collect();
    if let Some(file) = component.as_deref().map(key_file)
        && !component_files.iter().any(|known| known == file)
    {
        component_files.push(file.to_string());
    }
    let route_files = written.files_of_route(route_of(text("url")));
    for places in [&mut places, &mut called_from] {
        let own = component
            .as_deref()
            .is_some_and(|id| narrow(places, |place| crate::client::names(id, place.component)));
        if own {
            if !narrow(places, |place| within(&component_files, place)) {
                narrow(places, |place| within(route_files, place));
            }
        } else if !narrow(places, |place| within(route_files, place)) {
            narrow(places, |place| within(&component_files, place));
        }
    }
    // One line can hold the same code for two blocks: one place to open.
    let lines = |places: Vec<crate::client::Place>| {
        let mut lines: Vec<String> = places.iter().map(ToString::to_string).collect();
        lines.dedup();
        lines
    };
    let files_differ = places.iter().any(|place| place.file != places[0].file);
    let (mut places, mut called_from) = (lines(places), lines(called_from));
    called_from.retain(|place| !places.contains(place));

    if let Some(expression) = expression {
        entry.insert("expression".into(), Value::String(expression));
    }
    let file = match files_differ {
        false => places.first().map(|place| file_of(place).to_string()),
        true => None,
    }
    .or_else(|| component_files.first().cloned());
    if let Some(file) = file {
        entry.insert("file".into(), Value::String(file));
    } else if files_differ {
        // A file named before the places were known is one guess among them.
        entry.remove("file");
    }
    if places.len() > 1 {
        entry.insert("atAmbiguous".into(), json!(true));
    }
    if places.len() > MAX_ORIGINS {
        entry.insert("atOthers".into(), json!(places.len() - MAX_ORIGINS));
        places.truncate(MAX_ORIGINS);
    }
    // A report about a list's keys names no code, and the block's
    // `key={…}` bindings are what it is about.
    if places.is_empty()
        && text_of(entry, "message").contains(DUPLICATE_KEYS)
        && let Some(id) = component.as_deref()
    {
        places = lines(origins.keys_of_block(id));
        if places.len() > 1 {
            entry.insert("atAmbiguous".into(), json!(true));
        }
    }
    if !places.is_empty() {
        entry.insert("at".into(), json!(places));
    } else if let Some(start) = component
        .as_deref()
        .and_then(|id| origins.start_of_block(id))
    {
        // No code is named, as in a report about a list's keys: the block
        // the runtime named is still a place to open.
        entry.insert("blockAt".into(), json!(start));
    }
    called_from.truncate(MAX_ORIGINS);
    if !called_from.is_empty() {
        entry.insert("calledFrom".into(), json!(called_from));
    }
    if text_of(entry, "message").contains(" was not rendered:") {
        locate_render(entry);
    }
}

/// A component may be unable to place children written several levels up.
/// Resolve each edge against its own author, keeping repeated sites distinct.
fn locate_render(entry: &mut Map<String, Value>) {
    let message = text_of(entry, "message");
    let tag_and_key = |prefix: &str| {
        let (_, rest) = message.rsplit_once(prefix)?;
        let (tag, rest) = rest.split_once("> (")?;
        let (key, _) = rest.split_once(')')?;
        Some((tag, key))
    };
    let Some((tag, component)) = tag_and_key("[PP-ERROR] Component <") else {
        return;
    };
    let parent = tag_and_key(" Parent <");
    let caller = tag_and_key(" Called from <");
    let writer = tag_and_key(" Writer <").map_or(component, |(_, key)| key);
    let expression = text_of(entry, "expression");
    let patched = crate::hot::client_origins();
    let sites = |owner: &str, tag: Option<&str>, expression: Option<&str>| {
        let mut positions = inventory::iter::<crate::client::RenderSite>()
            .filter(|s| s.owner == owner && s.tag == tag && s.expression == expression)
            .filter(|s| !patched.iter().any(|(file, _)| file == s.file))
            .map(|s| (s.file, s.line, s.column))
            .collect::<Vec<_>>();
        positions.sort_unstable();
        positions.dedup();
        positions
            .into_iter()
            .map(|(file, line, column)| format!("{file}:{line}:{column}"))
            .collect::<Vec<_>>()
    };
    let mut at = sites(writer, None, Some(expression));
    let mut calls = Vec::new();
    if let Some((parent_tag, owner)) = parent {
        let nested = sites(owner, Some(tag), None);
        if at.is_empty() && expression.is_empty() {
            at = nested;
        } else {
            calls = nested;
        }
        if let Some((_, outer)) = caller {
            calls.extend(sites(outer, Some(parent_tag), None));
        }
    }
    if let Some(first) = at.first() {
        let file = file_of(file_of(first)).to_owned();
        entry.insert("file".into(), json!(file));
        entry.remove("blockAt");
        entry.remove("atAmbiguous");
        entry.remove("atOthers");
        if at.len() > 1 {
            entry.insert("atAmbiguous".into(), json!(true));
        }
        if at.len() > MAX_ORIGINS {
            entry.insert("atOthers".into(), json!(at.len() - MAX_ORIGINS));
            at.truncate(MAX_ORIGINS);
        }
        entry.insert("at".into(), json!(at));
    }
    if !calls.is_empty() {
        calls.truncate(MAX_ORIGINS);
        entry.insert("calledFrom".into(), json!(calls));
    }
}

/// What the runtime's report about two rows with one key says.
const DUPLICATE_KEYS: &str = "Duplicate key values detected";

/// A text field of a record, or nothing.
fn text_of<'a>(entry: &'a Map<String, Value>, field: &str) -> &'a str {
    entry.get(field).and_then(Value::as_str).unwrap_or("")
}

/// Whether `place` is written in one of `files`.
fn within(files: &[String], place: &crate::client::Place) -> bool {
    files.iter().any(|file| file == place.file)
}

/// Keep the places `keep` holds, when it holds any. Answers whether it
/// narrowed.
fn narrow(
    places: &mut Vec<crate::client::Place>,
    keep: impl Fn(&crate::client::Place) -> bool,
) -> bool {
    if !places.iter().any(&keep) {
        return false;
    }
    places.retain(keep);
    true
}

/// The file of a `file.rs:line` place.
fn file_of(place: &str) -> &str {
    place.rsplit_once(':').map_or(place, |(file, _)| file)
}

/// The line of the client registry a stack frame is on:
/// `at team.name (http://localhost:3000/_rahti/client.js:373:6)` is 373.
fn registry_line(frame: &str) -> Option<usize> {
    let (_, after) = frame.split_once(crate::client::PATH)?;
    let after = after.strip_prefix(':').or_else(|| {
        // A query the page added to the module's address.
        after
            .strip_prefix('?')
            .and_then(|query| query.split_once(':'))
            .map(|(_, rest)| rest)
    })?;
    let digits = after
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after.len());
    after[..digits].parse().ok()
}

/// The source the runtime quotes in a failure's message. The quoted code can
/// hold quotes of its own, so the longest candidate that is registered code
/// wins, and the first closing quote is the fallback.
fn quoted_source(message: &str, origins: &crate::client::Origins) -> Option<String> {
    for marker in ["Template Expression Failed: \"", "Failed to eval \""] {
        let Some((_, rest)) = message.split_once(marker) else {
            continue;
        };
        let ends: Vec<usize> = rest.match_indices('"').map(|(at, _)| at).collect();
        return ends
            .iter()
            .rev()
            .map(|end| &rest[..*end])
            .find(|candidate| origins.knows(candidate))
            .or_else(|| ends.first().map(|end| &rest[..*end]))
            .map(str::to_string);
    }
    None
}

/// The component the runtime named for a failure, by the key its route's
/// description gave it: a route file's path, or a client component's
/// `file#Function`. The runtime writes it after the tag, `<x-card>
/// (src/components/card.rs#Card)`, in its message; a record's `component`
/// or `block` field may carry the key as well.
fn reported_component(entry: &Map<String, Value>) -> Option<String> {
    let text = |field: &str| entry.get(field).and_then(Value::as_str).unwrap_or("");
    ["message", "component", "block"]
        .iter()
        .find_map(|field| named_key(text(field)))
}

/// The first description key `text` names: one in parentheses after a tag,
/// or `text` itself when it is one.
fn named_key(text: &str) -> Option<String> {
    let is_key = |key: &str| {
        !key.is_empty()
            && !key.contains(char::is_whitespace)
            && key
                .split('#')
                .next()
                .is_some_and(|file| file.ends_with(".rs"))
    };
    for (at, _) in text.match_indices("> (") {
        if let Some(key) = text[at + 3..].split(')').next()
            && is_key(key)
        {
            return Some(key.to_string());
        }
    }
    let text = text.trim();
    is_key(text).then(|| text.to_string())
}

/// What the build manifest says was written where: the files a page URL is
/// rendered from.
#[derive(Debug, Default)]
struct Written {
    /// Each API route's URL pattern and the methods it answers.
    apis: Vec<(String, Vec<String>)>,
    localized: bool,
    /// Each page's URL pattern, with its `page.rs` and then its layouts.
    routes: Vec<(String, Vec<String>)>,
}

impl Written {
    /// The files the page at `path` is rendered from: the route with the
    /// most specific matching segments wins, as the router decides.
    fn files_of_route(&self, path: &str) -> &[String] {
        self.page(path).map_or(&[], |(_, files)| files.as_slice())
    }

    fn page(&self, path: &str) -> Option<&(String, Vec<String>)> {
        self.routes
            .iter()
            .find(|(pattern, _)| route_matches(pattern, path))
    }

    /// The API route the router answers `method path` with: its pattern and
    /// method. `None` where a page's pattern fits the path more closely.
    fn api(&self, method: &str, path: &str) -> Option<(&str, &str)> {
        let (pattern, methods) = self
            .apis
            .iter()
            .find(|(pattern, _)| route_matches(pattern, path))?;
        if let Some((page, _)) = self.page(path)
            && specificity(page) < specificity(pattern)
        {
            return None;
        }
        let method = methods.iter().find(|known| *known == method)?;
        Some((pattern, method))
    }
}

/// How closely a URL pattern names a path, least first, as the router ranks
/// them: a literal segment, then a parameter, then the rest of the path.
fn specificity(pattern: &str) -> Vec<u8> {
    pattern
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| match segment {
            _ if segment.starts_with("{*") => 2,
            _ if segment.starts_with('{') => 1,
            _ => 0,
        })
        .collect()
}

/// The build manifest in `.rahti/manifest.json`, read once. Empty when
/// there is none (a test, a binary run outside its project).
fn written() -> &'static Written {
    static WRITTEN: OnceLock<Written> = OnceLock::new();
    WRITTEN.get_or_init(|| {
        std::fs::read_to_string(Path::new(".rahti").join("manifest.json"))
            .map(|json| written_from_manifest(&json))
            .unwrap_or_default()
    })
}

/// The files of each page in a build manifest: its `page.rs`, then the
/// layouts that wrap it.
fn written_from_manifest(json: &str) -> Written {
    let mut written = Written::default();
    let Ok(manifest) = serde_json::from_str::<Value>(json) else {
        return written;
    };
    let items = |section: &str| {
        manifest
            .get(section)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    written.localized = manifest["i18n"].is_object();
    for route in items("routes") {
        if route["kind"] == "route"
            && let Some(url) = route["url"].as_str()
        {
            let methods = route["methods"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|method| method.as_str().map(str::to_owned))
                .collect();
            written.apis.push((url.to_owned(), methods));
        }
        let (Some("page"), Some(url), Some(file)) = (
            route.get("kind").and_then(Value::as_str),
            route.get("url").and_then(Value::as_str),
            route.get("file").and_then(Value::as_str),
        ) else {
            continue;
        };
        let mut files = vec![file.to_string()];
        for layout in items("layouts") {
            let wraps = layout
                .get("wraps")
                .and_then(Value::as_array)
                .is_some_and(|wraps| wraps.iter().any(|wrapped| wrapped == url));
            if let (true, Some(file)) = (wraps, layout.get("file").and_then(Value::as_str)) {
                files.push(file.to_string());
            }
        }
        written.routes.push((url.to_string(), files));
    }
    // Match dev_server::best_page. Sort once so requests do not allocate
    // ranking keys and a catch-all never wins over a parameter.
    written
        .routes
        .sort_by_cached_key(|(pattern, _)| specificity(pattern));
    written
        .apis
        .sort_by_cached_key(|(pattern, _)| specificity(pattern));
    written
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
    write_server(level, target, message, false);
}

/// [`record_server`] for a 5xx the application answered on purpose, with
/// `Error::public`. It is an error to a log reader as any other is, and its
/// record says `deliberate`, so that `cargo rahti status` can tell it from a
/// failure.
pub(crate) fn record_deliberate(target: &str, message: &str) {
    write_server("error", target, message, true);
}

fn write_server(level: &str, target: &str, message: &str, deliberate: bool) {
    if !DIAGNOSTICS_ACTIVE.load(Ordering::Acquire) {
        if crate::observability::enabled() {
            crate::observability::record(level, target, message);
        } else {
            eprintln!("{message}");
        }
        return;
    }
    eprintln!("{message}");
    append_diagnostic(server_entry(level, target, message, deliberate));
}

/// The record of one backend diagnostic. `deliberate` is written only when
/// it is true.
fn server_entry(level: &str, target: &str, message: &str, deliberate: bool) -> Value {
    let mut entry = json!({
        "kind": "server",
        "receivedAtMs": now_millis(),
        "boot": boot_id(),
        "level": level,
        "target": target,
        "message": limit(message, MAX_LOG_FIELD),
    });
    if deliberate {
        entry["deliberate"] = json!(true);
    }
    entry
}

/// Record that the server answered a page's URL with a redirect, once per
/// path and destination.
///
/// A page that always redirects is never sent, so no browser can load it
/// and `cargo rahti status` would list it as untested for ever. With this
/// record the report says where it went instead.
pub(crate) fn record_redirect(path: &str, to: &str) {
    static SEEN: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    /// The most distinct redirects a process writes down.
    const MAX_REDIRECTS: usize = 512;
    if !DIAGNOSTICS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    {
        let Ok(mut seen) = SEEN.lock() else {
            return;
        };
        if seen.len() >= MAX_REDIRECTS || seen.iter().any(|(from, at)| from == path && at == to) {
            return;
        }
        seen.push((path.to_string(), to.to_string()));
    }
    append_diagnostic(json!({
        "kind": "redirect",
        "receivedAtMs": now_millis(),
        "boot": boot_id(),
        "url": limit(path, MAX_LOG_FIELD),
        "to": limit(to, MAX_LOG_FIELD),
    }));
}

/// Record a page whose scripts made more calls in a minute than production's
/// default budget admits. The caller writes each page once.
pub(crate) fn record_over_budget(path: &str, budget: u32) {
    append_diagnostic(json!({
        "kind": "over-budget",
        "receivedAtMs": now_millis(),
        "boot": boot_id(),
        "url": limit(path, MAX_LOG_FIELD),
        "budget": budget,
    }));
}

/// Record a page whose streams leave its browser no connection to call on.
/// The caller writes each page once.
pub(crate) fn record_open_streams(path: &str, held: usize) {
    append_diagnostic(json!({
        "kind": "open-streams",
        "receivedAtMs": now_millis(),
        "boot": boot_id(),
        "url": limit(path, MAX_LOG_FIELD),
        "held": held,
    }));
}

/// Record an integer that a browser rounds. The caller writes each place once.
pub(crate) fn record_rounded(sent: &str, rust_type: &str, field: &str, number: &str) {
    append_diagnostic(json!({
        "kind": "rounded-integer",
        "receivedAtMs": now_millis(),
        "boot": boot_id(),
        "sent": sent,
        "rustType": limit(rust_type, MAX_LOG_FIELD),
        "field": limit(field, MAX_LOG_FIELD),
        "number": limit(number, MAX_LOG_FIELD),
    }));
}

/// Whether development records are being written.
pub(crate) fn recording() -> bool {
    DIAGNOSTICS_ACTIVE.load(Ordering::Acquire)
}

/// Record that application middleware answered a page's URL itself, once per
/// path and status.
///
/// The page behind it is not sent, so loading the URL proves nothing about
/// it. A redirect is recorded as one by [`record_redirect`].
pub(crate) fn record_answered(path: &str, status: axum::http::StatusCode) {
    static SEEN: Mutex<Vec<(String, u16)>> = Mutex::new(Vec::new());
    /// The most distinct answers a process writes down.
    const MAX_ANSWERED: usize = 512;
    if !recording() || status.is_redirection() {
        return;
    }
    let status = status.as_u16();
    {
        let Ok(mut seen) = SEEN.lock() else {
            return;
        };
        if seen.len() >= MAX_ANSWERED || seen.iter().any(|(from, at)| from == path && *at == status)
        {
            return;
        }
        seen.push((path.to_string(), status));
    }
    append_diagnostic(json!({
        "kind": "answered",
        "receivedAtMs": now_millis(),
        "boot": boot_id(),
        "url": limit(path, MAX_LOG_FIELD),
        "status": status,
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

        // Resolve route patterns once, outside the request path.
        let _ = written();
        let session = json!({
            "kind": "session",
            "receivedAtMs": now_millis(),
            "boot": boot_id(),
            "message": "Rahti development diagnostics started",
        });
        let mut contents = format!("{session}\n");
        // What the last session left unanswered goes into this one.
        let pages = std::fs::read_to_string(Path::new(".rahti").join("manifest.json"))
            .ok()
            .and_then(|json| pages_from_manifest(&json));
        let earlier = std::fs::read_to_string(LOG_PATH).unwrap_or_default();
        for record in carry_over(&earlier, pages.as_deref(), boot_id()) {
            contents.push_str(&format!("{record}\n"));
        }
        if let Err(error) = std::fs::write(LOG_PATH, contents) {
            eprintln!("rahti dev: cannot initialize {LOG_PATH}: {error}");
        }
    });
}

/// The errors a new session inherits from the log of the one before it, as
/// `carried` records.
///
/// A restart truncates the log, and an error a page reported would vanish
/// with it although nothing showed the page working since. So each route
/// that reported an error under the earlier boot is carried forward with its
/// first few error records, and a route that was carried into that boot and
/// never loaded under it is carried again. A route that loaded under the
/// earlier boot answers for itself: its carried records are dropped, and
/// only the errors that boot recorded count. `status` holds a carried route
/// as a failure until the route loads under the new boot.
///
/// A route that is no longer a page of the application (`pages`, the
/// manifest's page URLs) is dropped: nothing can load it again.
///
/// Only a session of the project's server, which leaves a `listening` record,
/// says anything about a route. A test suite that drives the router with no
/// server running writes this log too, and breaks pages on purpose: what it
/// reported is not carried, a page it loaded answers for nothing, and what
/// was carried into it is carried on.
fn carry_over(earlier: &str, pages: Option<&[String]>, boot: &str) -> Vec<Value> {
    let served = earlier.lines().any(|line| {
        serde_json::from_str::<Value>(line).is_ok_and(|record| record["kind"] == "listening")
    });
    let mut loaded: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut order: Vec<String> = Vec::new();
    let mut reported: std::collections::HashMap<String, Vec<Value>> = Default::default();
    let mut inherited: std::collections::HashMap<String, Vec<Value>> = Default::default();
    for line in earlier.lines() {
        let Ok(Value::Object(mut entry)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("");
        let level = entry.get("level").and_then(Value::as_str).unwrap_or("");
        let route = entry
            .get("route")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                route_of(entry.get("url").and_then(Value::as_str).unwrap_or("")).to_string()
            });
        // A template edit applied without a build: what its routes reported
        // before it waits for a load after it, as `status` reads it live,
        // and a load from before it no longer answers for them.
        if kind == "patch" {
            let named: Option<Vec<&str>> = entry
                .get("routes")
                .and_then(Value::as_array)
                .map(|routes| routes.iter().filter_map(Value::as_str).collect());
            let reached = |route: &str| named.as_ref().is_none_or(|named| named.contains(&route));
            let edited: Vec<String> = reported
                .keys()
                .filter(|route| reached(route))
                .cloned()
                .collect();
            for route in edited {
                if let Some(records) = reported.remove(&route) {
                    inherited.entry(route).or_default().extend(records);
                }
            }
            loaded.retain(|route| !reached(route));
            continue;
        }
        let records = match (kind, level) {
            ("browser", _) if !served => continue,
            ("browser", "load") => {
                loaded.insert(route);
                continue;
            }
            (
                "browser",
                "frame" | "left" | "warn" | "native" | "collapsed" | "component-box" | "unreadable",
            ) => {
                continue;
            }
            ("browser", _) => {
                let from = entry.remove("boot").unwrap_or(Value::Null);
                entry.insert("fromBoot".into(), from);
                entry.insert("kind".into(), json!("carried"));
                // The message says what failed; the console's call stack
                // would only grow the file each restart.
                entry.remove("stack");
                &mut reported
            }
            ("carried", _) => &mut inherited,
            _ => continue,
        };
        entry.insert("route".into(), json!(route));
        entry.insert("boot".into(), json!(boot));
        if !order.contains(&route) {
            order.push(route.clone());
        }
        let records = records.entry(route).or_default();
        // One error reported several times is carried once, with how often
        // and in the words of its latest report, as `status` lists it live.
        let shape = failure_shape(&entry);
        let times = |record: &Value| record.get("count").and_then(Value::as_u64).unwrap_or(1);
        let known = records.iter_mut().find(|known| {
            known
                .as_object()
                .is_some_and(|known| failure_shape(known) == shape)
        });
        if let Some(known) = known {
            let count = times(known) + times(&Value::Object(entry.clone()));
            *known = Value::Object(entry);
            known["count"] = json!(count);
        } else if records.len() < MAX_CARRIED_PER_ROUTE {
            records.push(Value::Object(entry));
        }
    }

    order
        .into_iter()
        .filter(|route| {
            pages.is_none_or(|pages| pages.iter().any(|page| route_matches(page, route)))
        })
        .filter_map(|route| match reported.remove(&route) {
            Some(records) => Some(records),
            None if loaded.contains(&route) => None,
            None => inherited.remove(&route),
        })
        .take(MAX_CARRIED_ROUTES)
        .flatten()
        .collect()
}

/// What two reports of one failure share: the level, the place, and the
/// message ahead of its stack with every run of digits written as one `0`.
/// The stack names minified frames and the message quotes values and
/// numbered component instances, all of which differ between reports of one
/// failure.
fn failure_shape(entry: &Map<String, Value>) -> (Option<&Value>, Option<&Value>, String) {
    let message = entry.get("message").and_then(Value::as_str).unwrap_or("");
    let mut shape = String::new();
    for line in message.lines().map(str::trim) {
        if line.starts_with("at ") {
            break;
        }
        let mut in_number = false;
        for c in line.chars() {
            if !c.is_ascii_digit() {
                shape.push(c);
            } else if !in_number {
                shape.push('0');
            }
            in_number = c.is_ascii_digit();
        }
        shape.push('\n');
    }
    (entry.get("level"), entry.get("at"), shape)
}

/// `http://localhost:3000/todo?x=1#y` to `/todo`.
fn route_of(url: &str) -> &str {
    let path = url
        .split_once("://")
        .map(|(_, rest)| rest.find('/').map_or("/", |at| &rest[at..]))
        .unwrap_or(url);
    path.split(['?', '#']).next().unwrap_or(path)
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

/// The URL pattern of every page in a build manifest, or `None` when it
/// cannot be read as one.
fn pages_from_manifest(json: &str) -> Option<Vec<String>> {
    let manifest = serde_json::from_str::<Value>(json).ok()?;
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

fn append_diagnostic(value: Value) {
    if !DIAGNOSTICS_ACTIVE.load(Ordering::Acquire) {
        return;
    }
    let Ok(_guard) = LOG_WRITE.lock() else {
        return;
    };
    let mut file = match OpenOptions::new().create(true).append(true).open(LOG_PATH) {
        Ok(file) => file,
        // A debug package on a phone has no project directory to write in.
        // Its records still reach whoever reads the output, `logcat` there.
        Err(error) => {
            static SAID: Once = Once::new();
            SAID.call_once(|| {
                eprintln!(
                    "rahti dev: cannot open {LOG_PATH}: {error}. Its records are printed here."
                );
            });
            eprintln!("rahti dev: {value}");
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
    let boot = tokio_stream::once(Ok(Event::default()
        .event("boot")
        .data(boot_id())
        .retry(RECONNECT)));
    // A page opened while a build is failing shows the failure too.
    let building = tokio_stream::iter(
        build_data().map(|data| Ok(Event::default().event(Signal::Build.name()).data(data))),
    );
    // A page opened while a session prompt or grant is active shows it too.
    let session_init = tokio_stream::iter(
        session::initial_sse_data()
            .map(|data| Ok(Event::default().event(Signal::Session.name()).data(data))),
    );

    let updates = BroadcastStream::new(rx)
        .filter_map(Result::ok)
        .map(|signal| {
            Ok(Event::default()
                .event(signal.name())
                .data(signal_data(signal)))
        });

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
        .chain(building)
        .chain(session_init)
        .chain(updates)
        .map(Some)
        .merge(stop)
        .map_while(|event| event);

    // Keep-alive comments stop an idle proxy, or the browser, from deciding
    // the connection died.
    Sse::new(events).keep_alive(KeepAlive::default())
}

/// Watch `public/` on a plain thread. A file Git ignores is one the
/// application stored, and no edit: see [`Ignored`].
///
/// `notify` hands events to a blocking `std` channel, and the loop below is
/// what keeps the watcher alive — dropping it stops the watch.
#[cfg(feature = "dev-watch")]
fn watch_public(dir: PathBuf, project: PathBuf, tx: broadcast::Sender<Signal>) {
    std::thread::spawn(move || {
        use notify::event::ModifyKind;
        use notify::{EventKind, RecursiveMode, Watcher};

        // One spelling for both, so that an event's path is under the
        // project's: macOS reports a path with its symbolic links resolved.
        let dir = dir.canonicalize().unwrap_or(dir);
        let mut ignored = Ignored::new(&project);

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
            // Windows reports a directory as modified when a file in it
            // changes, beside the event for the file.
            let changed_inside = match event.kind {
                EventKind::Modify(ModifyKind::Name(_)) => false,
                EventKind::Modify(_) => true,
                _ => false,
            };
            let edits: Vec<&PathBuf> = event
                .paths
                .iter()
                .filter(|path| !(changed_inside && path.is_dir()) && !ignored.holds(path))
                .collect();
            // Before the clock is set, so that a stored file never hides the
            // edit that follows it.
            if edits.is_empty() && !event.paths.is_empty() {
                continue;
            }
            last = Some(Instant::now());

            let css_only = !edits.is_empty() && edits.iter().all(|path| is_css(path));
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
fn is_css(path: &Path) -> bool {
    has_extension(path, &["css"])
}

#[cfg(feature = "dev-watch")]
fn has_extension(path: &Path, any: &[&str]) -> bool {
    path.extension()
        .is_some_and(|ext| any.iter().any(|one| ext.eq_ignore_ascii_case(one)))
}

/// Which changes under `public/` are the application's own data.
///
/// An application stores uploads there and links them by their plain path,
/// and a page that reloaded for each would lose its state and the answer it
/// waits for. Git's rules already say which files are not source, so they say
/// it here: every `.gitignore` from the file's directory up to the
/// repository's, or the project's outside one, the nearest first. A
/// stylesheet or a script is an edit whatever they say, since a build tool
/// writes those and projects leave its output out of Git.
#[cfg(feature = "dev-watch")]
struct Ignored {
    /// Where the rules end: the repository's directory, or the project's.
    top: PathBuf,
    /// Each file of rules read so far, or `None` for a directory without
    /// one, by directory and with the change they were read at.
    rules: HashMap<PathBuf, (Option<Stamp>, Option<ignore::gitignore::Gitignore>)>,
}

/// When a file was last written, and how long it was.
#[cfg(feature = "dev-watch")]
type Stamp = (Option<SystemTime>, u64);

#[cfg(feature = "dev-watch")]
impl Ignored {
    fn new(project: &Path) -> Self {
        let project = project
            .canonicalize()
            .unwrap_or_else(|_| project.to_path_buf());
        let top = project
            .ancestors()
            .find(|dir| dir.join(".git").exists())
            .unwrap_or(&project)
            .to_path_buf();
        Ignored {
            top,
            rules: HashMap::new(),
        }
    }

    /// Whether `path` is data. The rules are read again when their file
    /// changed, so an edit to them needs no restart.
    fn holds(&mut self, path: &Path) -> bool {
        use ignore::Match;

        if has_extension(path, &["css", "js", "mjs"]) {
            return false;
        }
        let is_dir = path.is_dir();
        let top = self.top.clone();
        for dir in path.ancestors().skip(1) {
            if !dir.starts_with(&top) {
                break;
            }
            let found = self
                .rules_in(dir)
                .map(|rules| rules.matched_path_or_any_parents(path, is_dir));
            match found {
                Some(Match::Ignore(_)) => return true,
                Some(Match::Whitelist(_)) => return false,
                Some(Match::None) | None => {}
            }
        }
        false
    }

    fn rules_in(&mut self, dir: &Path) -> Option<&ignore::gitignore::Gitignore> {
        let file = dir.join(".gitignore");
        let stamp = std::fs::metadata(&file)
            .ok()
            .map(|meta| (meta.modified().ok(), meta.len()));
        let known = self.rules.get(dir).is_some_and(|(read, _)| *read == stamp);
        if !known {
            let rules = stamp.map(|_| {
                let mut rules = ignore::gitignore::GitignoreBuilder::new(dir);
                // A line that is not a pattern is left out, as Git does.
                let _ = rules.add(&file);
                rules
                    .build()
                    .unwrap_or_else(|_| ignore::gitignore::Gitignore::empty())
            });
            self.rules.insert(dir.to_path_buf(), (stamp, rules));
        }
        self.rules.get(dir)?.1.as_ref()
    }
}

/// Without the watcher, the boot-id half of live reload is the whole of it.
///
/// A packaged native application is the case this exists for: its assets were
/// staged into internal storage at install time and nothing is going to edit
/// them, so there is nothing to watch and `notify` is a dependency it does not
/// need to compile. The reload stream and the diagnostics endpoint are
/// unaffected — only the filesystem push is gone.
#[cfg(not(feature = "dev-watch"))]
fn watch_public(_dir: PathBuf, _project: PathBuf, _tx: broadcast::Sender<Signal>) {}
