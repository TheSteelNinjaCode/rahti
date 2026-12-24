//! Application-wide per-client request rate limiting.
//!
//! The generated router installs [`layer`] outside all application work
//! and inside the security-header layer. Real public files, health checks,
//! development tooling, and CORS preflight requests do not consume the
//! dynamic-request budget.

use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, MatchedPath, Request};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;
use tower::Service;

use crate::middleware::{Answer, Around, AroundLayer, answered, passed};

#[cfg(test)]
#[path = "tests/rate_limit.rs"]
mod tests;

const LIMIT_HEADER: &str = "ratelimit-limit";
const REMAINING_HEADER: &str = "ratelimit-remaining";
const RESET_HEADER: &str = "ratelimit-reset";
pub(crate) const RPC_HEADER: &str = "x-pp-function";

/// The default budget per client and minute in production.
pub const PRODUCTION_REQUESTS: u32 = 200;

/// The default budget per client and minute in development mode. Everything
/// on a developer's machine — the browser, an editor's preview pane polling
/// the server, test scripts, coding agents — is one client, `127.0.0.1`, and
/// the production budget is spent by the tooling alone.
pub const DEVELOPMENT_REQUESTS: u32 = 2_000;

/// The application-wide request budget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateLimit {
    /// Requests admitted for one client during `window`.
    pub requests: u32,
    pub window: Duration,
    /// Maximum client buckets retained in process memory.
    pub max_clients: usize,
    /// Honor the first `X-Forwarded-For` address. Enable only behind a trusted
    /// proxy that replaces client-supplied forwarding headers.
    pub trust_forwarded_headers: bool,
    /// Exempt route subtrees. `/` matches only `/`, like auth route policies.
    pub exempt_paths: Vec<String>,
}

impl RateLimit {
    pub fn per_second(requests: u32) -> Self {
        Self {
            requests,
            window: Duration::from_secs(1),
            ..Self::default()
        }
    }

    pub fn per_minute(requests: u32) -> Self {
        Self {
            requests,
            window: Duration::from_secs(60),
            ..Self::default()
        }
    }

    pub fn per_hour(requests: u32) -> Self {
        Self {
            requests,
            window: Duration::from_secs(60 * 60),
            ..Self::default()
        }
    }

    /// Exempt one more route subtree, keeping the exemptions already there.
    ///
    /// Prefer this to assigning `exempt_paths`: assigning replaces the
    /// defaults, and the development tooling starts spending the budget.
    /// `/health` and `/ready` are exempt regardless and are not on the list.
    ///
    /// ```
    /// let policy = rahti::rate_limit::RateLimit::default().exempt("/api/hooks");
    /// assert!(policy.exempt_paths.iter().any(|p| p == "/api/hooks"));
    /// ```
    pub fn exempt(mut self, path: impl Into<String>) -> Self {
        let path = path.into();
        if !self.exempt_paths.contains(&path) {
            self.exempt_paths.push(path);
        }
        self
    }

    /// No request limiting. Public-file detection and bucket allocation are
    /// skipped too.
    pub fn disabled() -> Self {
        Self {
            requests: 0,
            ..Self::default()
        }
    }
}

impl Default for RateLimit {
    /// [`PRODUCTION_REQUESTS`] per minute, or [`DEVELOPMENT_REQUESTS`] in
    /// development mode.
    fn default() -> Self {
        Self {
            requests: if crate::dev::enabled() {
                DEVELOPMENT_REQUESTS
            } else {
                PRODUCTION_REQUESTS
            },
            window: Duration::from_secs(60),
            max_clients: 10_000,
            trust_forwarded_headers: false,
            // The development subtree exists only in development mode.
            // Outside it `/__rahti/...` is an ordinary 404 and is limited
            // like one.
            exempt_paths: if crate::dev::enabled() {
                vec!["/__rahti".to_string()]
            } else {
                Vec::new()
            },
        }
    }
}

#[derive(Debug)]
struct Bucket {
    requests: VecDeque<Instant>,
}

#[derive(Debug)]
struct Store {
    clients: BTreeMap<IpAddr, Bucket>,
    last_cleanup: Instant,
}

#[derive(Debug)]
struct Limiter {
    policy: RateLimit,
    store: Mutex<Store>,
}

impl Limiter {
    fn new(policy: RateLimit) -> Self {
        validate(&policy);
        Self {
            policy,
            store: Mutex::new(Store {
                clients: BTreeMap::new(),
                last_cleanup: Instant::now(),
            }),
        }
    }

    fn check(&self, client: IpAddr, now: Instant) -> Outcome {
        let mut store = self
            .store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cleanup(&mut store, &self.policy, now);

        if !store.clients.contains_key(&client) && store.clients.len() >= self.policy.max_clients {
            // Avoid an LRU scan: a spoofed new address must not turn into
            // O(max_clients) CPU. BTreeMap removes one bucket in logarithmic
            // time while preserving the hard memory bound.
            store.clients.pop_first();
        }

        let bucket = store.clients.entry(client).or_insert_with(|| Bucket {
            requests: VecDeque::new(),
        });
        expire(&mut bucket.requests, self.policy.window, now);

        let limit = self.policy.requests;
        if bucket.requests.len() >= limit as usize {
            return Outcome {
                allowed: false,
                limit,
                remaining: 0,
                reset: reset_after(bucket.requests.front(), self.policy.window, now),
            };
        }

        bucket.requests.push_back(now);
        Outcome {
            allowed: true,
            limit,
            remaining: limit - bucket.requests.len() as u32,
            reset: reset_after(bucket.requests.front(), self.policy.window, now),
        }
    }
}

fn validate(policy: &RateLimit) {
    if policy.requests == 0 {
        return;
    }
    assert!(
        !policy.window.is_zero(),
        "rahti: rate-limit window must be greater than zero"
    );
    assert!(
        policy.max_clients > 0,
        "rahti: rate-limit max_clients must be greater than zero"
    );
    for path in &policy.exempt_paths {
        assert!(
            path.starts_with('/')
                && !path.contains('?')
                && !path.contains('#')
                && !path.chars().any(char::is_whitespace),
            "rahti: rate-limit exempt path `{path}` must be an absolute URL path"
        );
    }
}

fn cleanup(store: &mut Store, policy: &RateLimit, now: Instant) {
    let interval = policy.window.min(Duration::from_secs(60));
    if now.saturating_duration_since(store.last_cleanup) < interval {
        return;
    }
    store.last_cleanup = now;
    store.clients.retain(|_, bucket| {
        expire(&mut bucket.requests, policy.window, now);
        !bucket.requests.is_empty()
    });
}

fn expire(requests: &mut VecDeque<Instant>, window: Duration, now: Instant) {
    while requests
        .front()
        .is_some_and(|seen| now.saturating_duration_since(*seen) >= window)
    {
        requests.pop_front();
    }
}

fn reset_after(leaves: Option<&Instant>, window: Duration, now: Instant) -> u64 {
    leaves
        .map(|leaves| {
            window
                .saturating_sub(now.saturating_duration_since(*leaves))
                .as_secs_f64()
                .ceil()
                .max(1.0) as u64
        })
        .unwrap_or_else(|| window.as_secs_f64().ceil().max(1.0) as u64)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Outcome {
    allowed: bool,
    limit: u32,
    remaining: u32,
    reset: u64,
}

fn configured() -> &'static RwLock<Arc<Limiter>> {
    static CONFIGURED: OnceLock<RwLock<Arc<Limiter>>> = OnceLock::new();
    CONFIGURED.get_or_init(|| RwLock::new(Arc::new(Limiter::new(RateLimit::default()))))
}

/// Whether the installed policy limits anything. Read first by every
/// request, so an application that turned the limiter off pays one load of
/// a flag nothing writes.
static LIMITING: AtomicBool = AtomicBool::new(true);

/// Install the complete policy and reset all process-local buckets.
pub fn configure(policy: RateLimit) {
    let limiter = Arc::new(Limiter::new(policy));
    LIMITING.store(limiter.policy.requests != 0, Ordering::Relaxed);
    match configured().write() {
        Ok(mut installed) => *installed = limiter,
        Err(poisoned) => *poisoned.into_inner() = limiter,
    }
}

fn limiter() -> Arc<Limiter> {
    configured()
        .read()
        .map(|limiter| limiter.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
}

/// State generated beside the public-file fallback.
///
/// The public root is kept for the life of the process, as the router that
/// reads it is, so a request copies a pointer to it rather than the path.
#[derive(Clone, Copy, Debug)]
pub struct RateLimitState {
    public_dir: &'static Path,
}

pub fn state(public_dir: PathBuf) -> RateLimitState {
    let public_dir = std::fs::canonicalize(&public_dir).unwrap_or(public_dir);
    RateLimitState {
        public_dir: Box::leak(public_dir.into_boxed_path()),
    }
}

/// The generated router's request-budget layer.
pub fn layer(state: RateLimitState) -> AroundLayer<RateLimitState> {
    AroundLayer(state)
}

impl Around for RateLimitState {
    fn around<S>(&self, request: Request, inner: &mut S) -> Answer
    where
        S: Service<Request, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        S::Future: Send + 'static,
    {
        if !LIMITING.load(Ordering::Relaxed) {
            return passed(inner.call(request));
        }
        let limiter = limiter();
        if limiter.policy.requests == 0 || exempt(&limiter.policy, self, &request) {
            return passed(inner.call(request));
        }

        let Some(client) = client_ip(&request, limiter.policy.trust_forwarded_headers) else {
            // In-process router tests and custom hosts may have no transport
            // peer. The scaffolded server always supplies ConnectInfo.
            return passed(inner.call(request));
        };
        let now = Instant::now();
        if cfg!(debug_assertions) && crate::dev::recording() {
            notice_production(&limiter.policy, &request, now);
        }
        let outcome = limiter.check(client, now);
        if !outcome.allowed {
            return answered(rejected(outcome, request.headers()));
        }

        let response = inner.call(request);
        Box::pin(async move {
            let mut response = response.await?;
            apply_headers(response.headers_mut(), outcome);
            Ok(response)
        })
    }
}

/// Say in `cargo rahti status` (`note[over-budget]`) that a page's scripts
/// call more often than production admits.
///
/// Development's default budget is ten times production's, because tools spend
/// it too, so a page that calls 300 times a minute works here and is refused
/// there. Only what a browser's scripts call on one page is counted, and only
/// while the application has set no budget of its own: that one is the same in
/// both.
fn notice_production(policy: &RateLimit, request: &Request, now: Instant) {
    /// The most pages whose calls are held.
    const MAX_PAGES: usize = 256;
    /// Each page's calls in the last minute; `None` once it was reported.
    static CALLS: Mutex<BTreeMap<String, Option<VecDeque<Instant>>>> = Mutex::new(BTreeMap::new());

    let headers = request.headers();
    if !headers.contains_key(RPC_HEADER)
        || !crate::open_streams::from_browser(headers)
        || *policy != RateLimit::default()
    {
        return;
    }
    let path = request.uri().path();
    {
        let mut pages = CALLS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if pages.len() >= MAX_PAGES && !pages.contains_key(path) {
            return;
        }
        let page = pages
            .entry(path.to_string())
            .or_insert_with(|| Some(VecDeque::new()));
        let Some(calls) = page else { return };
        expire(calls, policy.window, now);
        calls.push_back(now);
        if calls.len() <= PRODUCTION_REQUESTS as usize {
            return;
        }
        *page = None;
    }
    crate::dev::record_over_budget(path, PRODUCTION_REQUESTS);
}

fn exempt(policy: &RateLimit, state: &RateLimitState, request: &Request) -> bool {
    if request.method() == Method::OPTIONS {
        return true;
    }
    let path = request.uri().path();
    // Probes must remain reachable whatever list an application configures.
    // Only the two routed paths: `/health/anything` is a 404 the application
    // renders, and is limited like any other.
    if path == "/health" || path == "/ready" {
        return true;
    }
    if policy
        .exempt_paths
        .iter()
        .any(|candidate| path_matches(candidate, path))
    {
        return true;
    }
    matches!(request.method(), &Method::GET | &Method::HEAD)
        && request
            .extensions()
            .get::<PublicPath>()
            // Observability sits outside this layer and has usually asked
            // already; the answer costs a file-system lookup, so it is kept.
            .map_or_else(
                || request_for_public_file(state.public_dir, request),
                |known| *known == PublicPath::File,
            )
}

fn path_matches(configured: &str, request: &str) -> bool {
    if configured == "/" {
        return request == "/";
    }
    let configured = configured.trim_end_matches('/');
    request == configured
        || request
            .strip_prefix(configured)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// What a request's path is beneath the public directory, as the first
/// layer to ask found it. Carried on the request so the layers after it, and
/// the public-file service, do not ask the file system again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PublicPath {
    /// A file the public directory serves.
    File,
    /// Nothing there: the file server would answer 404.
    Missing,
    /// A directory, or a path the file system could not answer for.
    Other,
}

/// Whether `request` is for a real public file.
///
/// A request that matched a route is answered by that route, never by the
/// public directory behind the router's fallback, so the file system is asked
/// only about a path no route claimed and about the versioned-asset route,
/// which serves that directory under a prefix. Asking costs a file-system
/// call, which on a busy server was the most expensive step of a whole request.
pub(crate) fn request_for_public_file(root: &Path, request: &Request) -> bool {
    !routed(request) && public_file(root, request.uri().path())
}

/// Whether a route other than the versioned-asset route claimed `request`.
pub(crate) fn routed(request: &Request) -> bool {
    request
        .extensions()
        .get::<MatchedPath>()
        .is_some_and(|matched| !matched.as_str().starts_with(crate::assets::PREFIX))
}

pub(crate) fn public_file(root: &Path, uri_path: &str) -> bool {
    public_path(root, uri_path) == PublicPath::File
}

pub(crate) fn public_path(root: &Path, uri_path: &str) -> PublicPath {
    // A versioned asset URL is the same file under a prefix, and the client
    // registry it can also name is served from memory.
    if crate::assets::is_client_registry(uri_path) {
        return PublicPath::File;
    }
    let uri_path = crate::assets::unversioned(uri_path).unwrap_or(uri_path);
    // A path the file server refuses to resolve is a 404 there too.
    let Ok(decoded) = percent_decode_str(uri_path).decode_utf8() else {
        return PublicPath::Missing;
    };
    let relative = Path::new(decoded.trim_start_matches('/'));
    if relative
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return PublicPath::Missing;
    }
    // Every component is a plain name, so the path cannot leave `root`, and
    // one `metadata` call answers what the file server will: on Windows a
    // `canonicalize` opens the file and asks for its final path, several
    // times the cost.
    match std::fs::metadata(root.join(relative)) {
        Ok(metadata) if metadata.is_file() => PublicPath::File,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => PublicPath::Missing,
        _ => PublicPath::Other,
    }
}

fn client_ip(request: &Request, trust_forwarded: bool) -> Option<IpAddr> {
    if trust_forwarded
        && let Some(client) = request
            .headers()
            .get("x-forwarded-for")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(',').next())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .and_then(|value| value.parse::<IpAddr>().ok())
    {
        return Some(client);
    }
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect| connect.0.ip())
}

fn apply_headers(headers: &mut HeaderMap, outcome: Outcome) {
    insert_number(headers, LIMIT_HEADER, outcome.limit.into());
    insert_number(headers, REMAINING_HEADER, outcome.remaining.into());
    insert_number(headers, RESET_HEADER, outcome.reset);
}

fn insert_number(headers: &mut HeaderMap, name: &'static str, value: u64) {
    if !headers.contains_key(name) {
        headers.insert(name, HeaderValue::from_str(&value.to_string()).unwrap());
    }
}

// ------------------------------------------------------------------ budgets

/// A named budget an application spends by key, from its own handler.
///
/// The router-wide limit counts every dynamic request from one address, so it
/// cannot tell a sign-in attempt from a page view, and it cannot follow an
/// attacker who rotates addresses against one account. A `Budget` is spent
/// where the handler decides — once per sign-in attempt, keyed by the account
/// it names — and refuses with HTTP 429 once that key has spent its requests
/// in the window:
///
/// ```
/// use std::time::Duration;
/// use rahti::rate_limit::Budget;
///
/// static SIGN_IN: Budget = Budget::new(5, Duration::from_secs(15 * 60));
///
/// # fn check(email: &str) -> rahti::Result<()> {
/// SIGN_IN.spend(&email.trim().to_lowercase())?;
/// # Ok(())
/// # }
/// ```
///
/// A `const` constructor, so a budget is a `static` beside the handler that
/// spends it, with no startup call. Keys are held in process memory, at most
/// [`Budget::MAX_KEYS`] of them; a restart forgets them, and two processes
/// keep two budgets.
#[derive(Debug)]
pub struct Budget {
    requests: u32,
    window: Duration,
    keys: Mutex<KeyStore>,
}

#[derive(Debug)]
struct KeyStore {
    keys: BTreeMap<String, VecDeque<Instant>>,
    last_cleanup: Option<Instant>,
}

/// What [`Budget::spend`] answers when a key has nothing left: HTTP 429, with
/// a message safe for every client and the seconds until the key may try
/// again in its details (`retryAfter`).
const BUDGET_SPENT: &str = "Too many attempts. Please wait and try again.";

impl Budget {
    /// The most keys one budget remembers. A new key past it evicts another,
    /// so an attacker who invents keys cannot grow the table, only reset some
    /// other key's count — the same trade the router-wide limit makes.
    pub const MAX_KEYS: usize = 10_000;

    /// `requests` per key in any `window`.
    ///
    /// # Panics
    ///
    /// When `requests` is zero or `window` is zero: a budget that admits
    /// nothing, or forgets at once, is a mistake to report where it is made.
    pub const fn new(requests: u32, window: Duration) -> Self {
        assert!(requests > 0, "rahti: a budget admits at least one request");
        assert!(
            !window.is_zero(),
            "rahti: a budget window is greater than zero"
        );
        Self {
            requests,
            window,
            keys: Mutex::new(KeyStore {
                keys: BTreeMap::new(),
                last_cleanup: None,
            }),
        }
    }

    /// Count one request against `key`, or refuse it with HTTP 429.
    ///
    /// The refusal's message is public and names no key; its details carry
    /// `retryAfter`, the seconds until `key` has a request again. A refused
    /// request is not counted, so waiting is always enough.
    pub fn spend(&self, key: &str) -> crate::Result<()> {
        self.spend_at(key, self.requests, Instant::now())
    }

    /// [`spend`](Self::spend), with the key's own number of requests in place
    /// of the budget's: the rate of an API key or a plan, read from its row.
    pub fn spend_within(&self, key: &str, requests: u32) -> crate::Result<()> {
        self.spend_at(key, requests, Instant::now())
    }

    /// Forget what `key` has spent — after a successful sign-in, say, so the
    /// failures before it do not count against the next attempt.
    pub fn forgive(&self, key: &str) {
        self.store().keys.remove(key);
    }

    /// Requests `key` still has in the current window.
    pub fn remaining(&self, key: &str) -> u32 {
        let now = Instant::now();
        let mut store = self.store();
        let Some(seen) = store.keys.get_mut(key) else {
            return self.requests;
        };
        expire(seen, self.window, now);
        self.requests.saturating_sub(seen.len() as u32)
    }

    fn spend_at(&self, key: &str, requests: u32, now: Instant) -> crate::Result<()> {
        let mut store = self.store();
        let interval = self.window.min(Duration::from_secs(60));
        if store
            .last_cleanup
            .is_none_or(|last| now.saturating_duration_since(last) >= interval)
        {
            store.last_cleanup = Some(now);
            store.keys.retain(|_, seen| {
                expire(seen, self.window, now);
                !seen.is_empty()
            });
        }
        if !store.keys.contains_key(key) && store.keys.len() >= Self::MAX_KEYS {
            store.keys.pop_first();
        }
        let seen = store.keys.entry(key.to_string()).or_default();
        expire(seen, self.window, now);
        if seen.len() >= requests as usize {
            // The one whose passing leaves room, not always the oldest: a rate
            // may have been lowered.
            let frees = seen.len() - requests as usize;
            let retry_after = reset_after(seen.get(frees), self.window, now);
            return Err(
                crate::Error::new(StatusCode::TOO_MANY_REQUESTS, BUDGET_SPENT)
                    .with_details(serde_json::json!({ "retryAfter": retry_after })),
            );
        }
        seen.push_back(now);
        Ok(())
    }

    fn store(&self) -> std::sync::MutexGuard<'_, KeyStore> {
        self.keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

const REJECTED: &str = "Too many requests. Please slow down and try again shortly.";

fn rejected(outcome: Outcome, headers: &HeaderMap) -> Response {
    let mut response = if headers.contains_key(RPC_HEADER) {
        let body = serde_json::json!({ "error": REJECTED });
        let mut response = (StatusCode::TOO_MANY_REQUESTS, body.to_string()).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        response
    } else if crate::error::wants_problem(headers) {
        crate::error::problem_response(StatusCode::TOO_MANY_REQUESTS, REJECTED.into())
    } else {
        Response::builder()
            .status(StatusCode::TOO_MANY_REQUESTS)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from(
                "<h1>429 - Too Many Requests</h1><p>Please slow down and try again shortly.</p>",
            ))
            .unwrap()
    };
    apply_headers(response.headers_mut(), outcome);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::RETRY_AFTER,
        HeaderValue::from_str(&outcome.reset.to_string()).unwrap(),
    );
    response
}
