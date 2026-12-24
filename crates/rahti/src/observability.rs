//! Production request correlation, structured lifecycle logs, health probes,
//! and bounded-cardinality process metrics.

use std::cell::Cell;
use std::fmt;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, RwLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Json;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use futures_util::future::join_all;
use serde::Serialize;
use serde_json::{Map, Value, json};
use tower::{Layer, Service};

#[cfg(test)]
#[path = "tests/observability.rs"]
mod tests;

const REQUEST_ID_HEADER: &str = "x-request-id";
const REQUEST_ID: HeaderName = HeaderName::from_static(REQUEST_ID_HEADER);
const HEALTH_PATH: &str = "/health";
const READY_PATH: &str = "/ready";
const MAX_REQUEST_ID_LEN: usize = 128;
const MAX_EVENT_TEXT: usize = 16 * 1024;
/// The check `/ready` runs for the installed job queue's store.
const JOB_STORE_CHECK: &str = "job-store";

type CheckFuture = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'static>>;
type CheckFn = dyn Fn() -> CheckFuture + Send + Sync + 'static;

#[derive(Clone)]
struct ReadinessCheck {
    name: String,
    run: Arc<CheckFn>,
}

/// Production observability policy installed before the generated router is
/// built.
#[derive(Clone)]
pub struct Observability {
    enabled: bool,
    service_name: String,
    request_logs: bool,
    log_health_checks: bool,
    accept_request_ids: bool,
    slow_request: Duration,
    readiness_timeout: Duration,
    checks: Arc<[ReadinessCheck]>,
}

impl Observability {
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Override the Cargo package name used in records and probe responses.
    pub fn service_name(mut self, name: impl Into<String>) -> Self {
        self.service_name = name.into();
        self
    }

    pub fn request_logs(mut self, enabled: bool) -> Self {
        self.request_logs = enabled;
        self
    }

    /// Include `/health` and `/ready` in request lifecycle logs and metrics.
    pub fn log_health_checks(mut self, enabled: bool) -> Self {
        self.log_health_checks = enabled;
        self
    }

    /// Accept a valid caller-provided `X-Request-Id`; otherwise replace it.
    pub fn accept_request_ids(mut self, accept: bool) -> Self {
        self.accept_request_ids = accept;
        self
    }

    pub fn slow_request(mut self, threshold: Duration) -> Self {
        assert!(
            !threshold.is_zero(),
            "rahti: observability slow-request threshold must be greater than zero"
        );
        self.slow_request = threshold;
        self
    }

    pub fn readiness_timeout(mut self, timeout: Duration) -> Self {
        assert!(
            !timeout.is_zero(),
            "rahti: observability readiness timeout must be greater than zero"
        );
        self.readiness_timeout = timeout;
        self
    }

    /// Add one named asynchronous readiness dependency check.
    pub fn with_readiness<F, Fut, E>(self, name: impl Into<String>, check: F) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), E>> + Send + 'static,
        E: fmt::Display + Send + 'static,
    {
        let name = name.into();
        validate_check_name(&name, &self.checks);
        let mut checks = self.checks.iter().cloned().collect::<Vec<_>>();
        checks.push(ReadinessCheck {
            name,
            run: Arc::new(move || {
                let future = check();
                Box::pin(async move { future.await.map_err(|error| error.to_string()) })
            }),
        });
        Self {
            checks: checks.into(),
            ..self
        }
    }
}

impl Default for Observability {
    fn default() -> Self {
        Self {
            enabled: !crate::dev::enabled(),
            service_name: String::new(),
            request_logs: true,
            log_health_checks: false,
            accept_request_ids: true,
            slow_request: Duration::from_secs(1),
            readiness_timeout: Duration::from_secs(2),
            checks: Arc::new([]),
        }
    }
}

impl fmt::Debug for Observability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Observability")
            .field("enabled", &self.enabled)
            .field("service_name", &self.service_name)
            .field("request_logs", &self.request_logs)
            .field("log_health_checks", &self.log_health_checks)
            .field("accept_request_ids", &self.accept_request_ids)
            .field("slow_request", &self.slow_request)
            .field("readiness_timeout", &self.readiness_timeout)
            .field("readiness_checks", &self.checks.len())
            .finish()
    }
}

fn validate_check_name(name: &str, existing: &[ReadinessCheck]) {
    assert!(
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "rahti: readiness check names use 1-64 ASCII letters, numbers, '-' or '_'"
    );
    assert!(
        !existing.iter().any(|check| check.name == name),
        "rahti: duplicate readiness check `{name}`"
    );
    assert!(
        name != JOB_STORE_CHECK,
        "rahti: the readiness check `{JOB_STORE_CHECK}` is Rahti's own: it runs whenever \
         the installed job queue was given a store"
    );
}

fn installed() -> &'static RwLock<Observability> {
    static INSTALLED: OnceLock<RwLock<Observability>> = OnceLock::new();
    INSTALLED.get_or_init(|| RwLock::new(Observability::default()))
}

fn default_service() -> &'static OnceLock<String> {
    static SERVICE: OnceLock<String> = OnceLock::new();
    &SERVICE
}

/// Install the complete policy. Build the generated router afterwards.
pub fn configure(policy: Observability) {
    assert!(
        policy.service_name.len() <= 128,
        "rahti: observability service name is limited to 128 bytes"
    );
    match installed().write() {
        Ok(mut current) => *current = policy,
        Err(poisoned) => *poisoned.into_inner() = policy,
    }
}

/// A validated correlation identifier available in request extensions and
/// through [`request_id`].
///
/// Held as the header value it travels in, which is shared rather than
/// copied: one request hands the same text to its own headers, its
/// extensions, the task-local scope, the log record and the response.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(HeaderValue);

impl RequestId {
    pub fn as_str(&self) -> &str {
        // Every id is checked or written as visible ASCII before it is held.
        self.0.to_str().unwrap_or_default()
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

tokio::task_local! {
    static CURRENT_REQUEST_ID: RequestId;
}

/// The current request's correlation id, including inside ordinary pages and
/// RPCs that take no request parameter.
pub fn request_id() -> Option<RequestId> {
    CURRENT_REQUEST_ID.try_with(Clone::clone).ok()
}

/// What the request layer reads, fixed when the router is built.
#[derive(Debug)]
struct Snapshot {
    policy: Observability,
    public_dir: PathBuf,
}

/// The policy a router was built with.
///
/// A router serves for the life of its process, so the snapshot is never
/// freed, and handing it to each request copies a pointer: no allocation and
/// no shared counter on the request path.
#[derive(Clone, Copy, Debug)]
pub struct ObservabilityState(&'static Snapshot);

impl ObservabilityState {
    fn new(policy: Observability, public_dir: PathBuf) -> Self {
        Self(Box::leak(Box::new(Snapshot { policy, public_dir })))
    }
}

/// Snapshot startup configuration for the generated router.
#[doc(hidden)]
pub fn state(default_service_name: &str, public_dir: PathBuf) -> ObservabilityState {
    let _ = default_service().set(default_service_name.to_string());
    let mut policy = installed()
        .read()
        .map(|policy| policy.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
    if policy.service_name.trim().is_empty() {
        policy.service_name = default_service_name.to_string();
    }
    ObservabilityState::new(
        policy,
        std::fs::canonicalize(&public_dir).unwrap_or(public_dir),
    )
}

/// Framework-owned liveness and readiness endpoints.
#[doc(hidden)]
pub fn routes(state: ObservabilityState) -> Router {
    Router::new()
        .route(HEALTH_PATH, get(health))
        .route(READY_PATH, get(ready))
        .with_state(state)
}

async fn health(State(state): State<ObservabilityState>) -> Response {
    probe_response(
        StatusCode::OK,
        json!({ "status": "ok", "service": state.0.policy.service_name }),
    )
}

async fn ready(State(state): State<ObservabilityState>) -> Response {
    let policy = &state.0.policy;
    let timeout = policy.readiness_timeout;
    let mut checks = policy
        .checks
        .iter()
        .map(|check| (check.name.clone(), (check.run)()))
        .collect::<Vec<_>>();
    if let Some(check) = crate::jobs::store_readiness() {
        checks.push((JOB_STORE_CHECK.to_string(), Box::pin(check)));
    }
    let results = join_all(checks.into_iter().map(|(name, check)| async move {
        let result = tokio::time::timeout(timeout, check).await;
        let (status, detail) = match result {
            Ok(Ok(())) => ("ok", None),
            Ok(Err(error)) => ("failed", Some(error)),
            Err(_) => (
                "timeout",
                Some(format!("exceeded {} ms", timeout.as_millis())),
            ),
        };
        (name, status, detail)
    }))
    .await;

    let mut healthy = true;
    let checks = results
        .into_iter()
        .map(|(name, status, detail)| {
            if status != "ok" {
                healthy = false;
                record_with(
                    "warn",
                    "readiness",
                    "readiness check did not pass",
                    json!({ "check": name, "status": status, "detail": detail }),
                );
            }
            json!({ "name": name, "status": status })
        })
        .collect::<Vec<_>>();

    let status = if healthy {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    probe_response(
        status,
        json!({
            "status": if healthy { "ready" } else { "not_ready" },
            "service": policy.service_name,
            "checks": checks,
        }),
    )
}

fn probe_response(status: StatusCode, body: Value) -> Response {
    let mut response = (status, Json(body)).into_response();
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    response
}

/// The generated router's outermost layer: correlation, lifecycle timing and
/// the request record.
#[doc(hidden)]
pub fn layer(state: ObservabilityState) -> ObservabilityLayer {
    ObservabilityLayer(state)
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct ObservabilityLayer(ObservabilityState);

impl<S> Layer<S> for ObservabilityLayer {
    type Service = ObservabilityService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ObservabilityService {
            inner,
            state: self.0,
        }
    }
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct ObservabilityService<S> {
    inner: S,
    state: ObservabilityState,
}

impl<S, B> Service<Request> for ObservabilityService<S>
where
    S: Service<Request, Response = Response<B>>,
    S::Future: Send + 'static,
{
    type Response = Response<B>;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Response<B>, S::Error>> + Send>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        #[cfg(debug_assertions)]
        let database = crate::database_metrics::request(&request);
        let spa_nav = crate::ssr::is_navigation_request(request.headers());
        let plans = if spa_nav {
            crate::ssr::known_plans(request.headers())
        } else {
            None
        };
        let state = self.state;
        let policy = &state.0.policy;
        if !policy.enabled {
            // Development keeps page timing, redirects and API calls for status.
            if crate::dev::enabled() {
                let method = request.method().clone();
                let uri = request.uri().clone();
                let started = Instant::now();
                let response = self.inner.call(request);
                #[cfg(debug_assertions)]
                let response = crate::database_metrics::observe(database, response);
                return Box::pin(async move {
                    let response = if spa_nav {
                        crate::ssr::scope_navigation(plans, response).await?
                    } else {
                        response.await?
                    };
                    note_answer(&method, &uri, &response, spa_nav, started.elapsed());
                    Ok(response)
                });
            }
            let response = self.inner.call(request);
            #[cfg(debug_assertions)]
            let response = crate::database_metrics::observe(database, response);
            if spa_nav {
                return Box::pin(crate::ssr::scope_navigation(plans, response));
            }
            return Box::pin(response);
        }

        let request_id = choose_request_id(request.headers().get(REQUEST_ID), policy);
        request
            .headers_mut()
            .insert(REQUEST_ID, request_id.0.clone());
        request.extensions_mut().insert(request_id.clone());

        let observed = should_observe(state, &mut request);
        // The record names the request, which the inner service consumes.
        // A method and a URI are small or reference-counted, so keeping them
        // copies no text.
        let log = observed && policy.request_logs;
        let track = crate::dev::enabled();
        let named = (log || track).then(|| (request.method().clone(), request.uri().clone()));
        let started = Instant::now();
        let active = observed.then(ActiveRequest::start);
        let response = self.inner.call(request);
        #[cfg(debug_assertions)]
        let response = crate::database_metrics::observe(database, response);

        let response = CURRENT_REQUEST_ID.scope(request_id.clone(), response);
        let observed_response = async move {
            let _active = active;
            let mut response = response.await?;
            let elapsed = started.elapsed();

            if track && let Some((method, uri)) = &named {
                note_answer(method, uri, &response, spa_nav, elapsed);
            }
            if observed {
                METRICS.finish(response.status(), elapsed, policy.slow_request);
            }
            if log && let Some((method, uri)) = named {
                request_record(
                    policy,
                    &request_id,
                    &method,
                    &uri,
                    response.status(),
                    elapsed,
                );
            }
            response.headers_mut().insert(REQUEST_ID, request_id.0);
            Ok(response)
        };

        // Only navigation needs storage for the negotiated plan header.
        if spa_nav {
            Box::pin(crate::ssr::scope_navigation(plans, observed_response))
        } else {
            Box::pin(observed_response)
        }
    }
}

/// What `cargo rahti status` reports about an answer: a page's redirect or
/// timing, or a call to an API route.
fn note_answer<B>(
    method: &Method,
    uri: &Uri,
    response: &Response<B>,
    navigation: bool,
    elapsed: Duration,
) {
    crate::dev::performance::record_api(method, uri.path(), response.status(), elapsed);
    if method != Method::GET {
        return;
    }
    if let Some(to) = redirect_target(response) {
        crate::dev::record_redirect(uri.path(), to);
    } else if response.status() == StatusCode::OK {
        crate::dev::performance::record(uri.path(), navigation, elapsed, response);
    }
}

/// Where a response sends the browser: the `Location` of a 3xx that has
/// one. `304 Not Modified` is a 3xx and sends it nowhere.
fn redirect_target<B>(response: &Response<B>) -> Option<&str> {
    if !response.status().is_redirection() {
        return None;
    }
    response
        .headers()
        .get(axum::http::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .filter(|to| !to.is_empty())
}

fn should_observe(state: ObservabilityState, request: &mut Request) -> bool {
    let path = request.uri().path();
    if !state.0.policy.log_health_checks && matches!(path, HEALTH_PATH | READY_PATH) {
        return false;
    }
    if !matches!(request.method(), &Method::GET | &Method::HEAD) {
        return true;
    }
    // A route answers a routed path, so it is never a public file, and the
    // rate limiter inside this layer can tell that as cheaply as this did.
    if crate::rate_limit::routed(request) {
        return true;
    }
    // Otherwise the file system is asked, once: the rate limiter needs the
    // same answer and reads it from the request.
    let public = crate::rate_limit::public_path(&state.0.public_dir, path);
    request.extensions_mut().insert(public);
    public != crate::rate_limit::PublicPath::File
}

fn choose_request_id(value: Option<&HeaderValue>, policy: &Observability) -> RequestId {
    if policy.accept_request_ids
        && let Some(value) = value.filter(|value| value.to_str().is_ok_and(valid_request_id))
    {
        return RequestId(value.clone());
    }
    generated_request_id()
}

fn valid_request_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_REQUEST_ID_LEN
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

/// How many random bytes one thread asks the operating system for at a time:
/// enough for 64 request ids.
const RANDOM_POOL: usize = 1024;

thread_local! {
    /// Random bytes not yet handed out, and how many of them are used. Asking
    /// the operating system for 16 bytes on every request is a call per
    /// request; asking for a thousand is one call per 64.
    static RANDOM: std::cell::RefCell<([u8; RANDOM_POOL], usize)> =
        const { std::cell::RefCell::new(([0; RANDOM_POOL], RANDOM_POOL)) };
}

/// Sixteen bytes from the operating system's generator, none handed out
/// twice. `None` when it has nothing to give.
fn random_bytes() -> Option<[u8; 16]> {
    RANDOM.with_borrow_mut(|(pool, used)| {
        if *used + 16 > RANDOM_POOL {
            getrandom::fill(pool).ok()?;
            *used = 0;
        }
        let mut bytes = [0_u8; 16];
        bytes.copy_from_slice(&pool[*used..*used + 16]);
        // Bytes that were handed out are not kept.
        pool[*used..*used + 16].fill(0);
        *used += 16;
        Some(bytes)
    })
}

fn generated_request_id() -> RequestId {
    if let Some(bytes) = random_bytes() {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut id = [0_u8; 32];
        for (at, byte) in bytes.into_iter().enumerate() {
            id[at * 2] = HEX[usize::from(byte >> 4)];
            id[at * 2 + 1] = HEX[usize::from(byte & 0x0f)];
        }
        // One allocation, shared by the request's header, its extension and
        // the response's header. A value copied out of the array is
        // allocated a second time when the first of them takes its share.
        if let Ok(value) = HeaderValue::from_maybe_shared(axum::body::Bytes::from_owner(id)) {
            return RequestId(value);
        }
    }

    static FALLBACK: AtomicU64 = AtomicU64::new(0);
    let sequence = FALLBACK.fetch_add(1, Ordering::Relaxed);
    let id = format!("{:x}-{sequence:x}", now_ms());
    RequestId(HeaderValue::from_str(&id).unwrap_or_else(|_| HeaderValue::from_static("0")))
}

struct ActiveRequest;

impl ActiveRequest {
    fn start() -> Self {
        METRICS.active.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for ActiveRequest {
    fn drop(&mut self) {
        METRICS.active.fetch_sub(1, Ordering::Relaxed);
    }
}

struct MetricCounters {
    total: AtomicU64,
    active: AtomicU64,
    client_errors: AtomicU64,
    server_errors: AtomicU64,
    slow: AtomicU64,
    duration_micros: AtomicU64,
    max_duration_micros: AtomicU64,
}

static METRICS: MetricCounters = MetricCounters {
    total: AtomicU64::new(0),
    active: AtomicU64::new(0),
    client_errors: AtomicU64::new(0),
    server_errors: AtomicU64::new(0),
    slow: AtomicU64::new(0),
    duration_micros: AtomicU64::new(0),
    max_duration_micros: AtomicU64::new(0),
};

impl MetricCounters {
    fn finish(&self, status: StatusCode, elapsed: Duration, slow: Duration) {
        self.total.fetch_add(1, Ordering::Relaxed);
        if status.is_client_error() {
            self.client_errors.fetch_add(1, Ordering::Relaxed);
        }
        if status.is_server_error() {
            self.server_errors.fetch_add(1, Ordering::Relaxed);
        }
        if elapsed >= slow {
            self.slow.fetch_add(1, Ordering::Relaxed);
        }
        let micros = elapsed.as_micros().min(u64::MAX as u128) as u64;
        self.duration_micros.fetch_add(micros, Ordering::Relaxed);
        // Almost no request is the slowest so far, and a read leaves the
        // counter's cache line shared between the worker threads.
        if micros > self.max_duration_micros.load(Ordering::Relaxed) {
            self.max_duration_micros
                .fetch_max(micros, Ordering::Relaxed);
        }
    }
}

/// Aggregate, label-free process metrics. Values reset when the process exits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsSnapshot {
    pub requests: u64,
    pub active_requests: u64,
    pub client_errors: u64,
    pub server_errors: u64,
    pub slow_requests: u64,
    pub duration_micros: u64,
    pub max_duration_micros: u64,
}

pub fn metrics() -> MetricsSnapshot {
    MetricsSnapshot {
        requests: METRICS.total.load(Ordering::Relaxed),
        active_requests: METRICS.active.load(Ordering::Relaxed),
        client_errors: METRICS.client_errors.load(Ordering::Relaxed),
        server_errors: METRICS.server_errors.load(Ordering::Relaxed),
        slow_requests: METRICS.slow.load(Ordering::Relaxed),
        duration_micros: METRICS.duration_micros.load(Ordering::Relaxed),
        max_duration_micros: METRICS.max_duration_micros.load(Ordering::Relaxed),
    }
}

/// One request record. The fields are declared in the order they are
/// written, which is alphabetical: the order every other record's keys take.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RequestRecord<'a> {
    duration_ms: f64,
    kind: &'static str,
    level: &'static str,
    method: &'a str,
    path: &'a str,
    request_id: &'a str,
    service: &'a str,
    slow: bool,
    status: u16,
    timestamp_ms: u64,
}

fn request_record(
    policy: &Observability,
    request_id: &RequestId,
    method: &Method,
    uri: &Uri,
    status: StatusCode,
    elapsed: Duration,
) {
    // A static export asks the router for every page it writes. Those are
    // not visitors, and its report already names each page; a failure is
    // still said.
    if !status.is_server_error() && crate::assets::is_exporting() {
        return;
    }
    let slow = elapsed >= policy.slow_request;
    let level = if status.is_server_error() {
        "error"
    } else if status.is_client_error() || slow {
        "warn"
    } else {
        "info"
    };
    // A failed request is written before this returns; the rest are handed
    // to the writer, so answering a request does not wait on stderr.
    let urgent = status.is_server_error();
    write_record(
        urgent,
        &RequestRecord {
            duration_ms: elapsed.as_secs_f64() * 1000.0,
            kind: "request",
            level,
            method: method.as_str(),
            path: uri.path(),
            request_id: request_id.as_str(),
            service: &policy.service_name,
            slow,
            status: status.as_u16(),
            timestamp_ms: now_ms(),
        },
    );
}

/// Write one application event to the same JSONL stream as request records.
pub fn record(level: &str, target: &str, message: &str) {
    record_with(level, target, message, Value::Null);
}

/// Write one application event with structured fields nested under `fields`.
pub fn record_with(level: &str, target: &str, message: &str, fields: Value) {
    let policy = installed()
        .read()
        .map(|policy| policy.clone())
        .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
    if !policy.enabled {
        return;
    }

    let mut record = Map::new();
    record.insert("kind".into(), Value::String("event".into()));
    record.insert("timestampMs".into(), now_ms().into());
    record.insert("level".into(), Value::String(limit(level)));
    let service = if policy.service_name.trim().is_empty() {
        default_service()
            .get()
            .cloned()
            .unwrap_or_else(|| "rahti-app".to_string())
    } else {
        policy.service_name
    };
    record.insert("service".into(), Value::String(service));
    record.insert("target".into(), Value::String(limit(target)));
    record.insert("message".into(), Value::String(limit(message)));
    if let Some(request_id) = request_id() {
        record.insert("requestId".into(), Value::String(request_id.to_string()));
    }
    if !fields.is_null() {
        record.insert("fields".into(), fields);
    }
    write_record(level == "error", &Value::Object(record));
}

pub(crate) fn enabled() -> bool {
    installed()
        .read()
        .map(|policy| policy.enabled)
        .unwrap_or_else(|poisoned| poisoned.into_inner().enabled)
}

fn limit(value: &str) -> String {
    if value.len() <= MAX_EVENT_TEXT {
        return value.to_string();
    }
    let mut end = MAX_EVENT_TEXT;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &value[..end])
}

/// Write one record as one complete JSONL line, newline included, onto the
/// end of `line`.
///
/// Serialized up front because stderr is unbuffered: formatting a record
/// straight into it issues one `write` per JSON token, and a log collector
/// reading the pipe between those writes splits the record across several
/// lines it can no longer parse.
fn encode_record<T: Serialize + ?Sized>(record: &T, line: &mut Vec<u8>) {
    let start = line.len();
    if serde_json::to_writer(&mut *line, record).is_err() {
        line.truncate(start);
        line.extend_from_slice(b"{}");
    }
    line.push(b'\n');
}

/// Records waiting for the writer before a request has to wait with them.
const QUEUED_LINES: usize = 8192;

/// The records that make the writer write at once instead of gathering more.
const BATCH_LINES: usize = 1024;

/// How long the writer lets records gather before it writes them.
const GATHER: Duration = Duration::from_millis(2);

/// How long a flush waits for a stderr that has stopped accepting writes.
const FLUSH_WAIT: Duration = Duration::from_secs(5);

/// The records on their way to stderr.
///
/// A request appends its record to one buffer and goes on. Only the first
/// record of a batch wakes the writer, which then waits [`GATHER`] for the
/// records behind it and writes them all in one call: a busy server makes a
/// few hundred wake-ups and writes a second instead of one of each per
/// request, and each record still reaches stderr whole.
struct LogQueue {
    pending: Mutex<Pending>,
    /// The writer waits here for a record, a full batch or a flush.
    ready: Condvar,
    /// A request waits here while [`QUEUED_LINES`] records are unwritten.
    room: Condvar,
}

struct Pending {
    /// Whole records, end to end.
    batch: Vec<u8>,
    lines: usize,
    /// Answered once everything queued ahead of them has reached stderr.
    flushes: Vec<mpsc::Sender<()>>,
    /// Ends the writer once it has written what is queued.
    closed: bool,
}

impl Pending {
    /// Whether the writer should wait for more records before it writes. A
    /// flush is somebody waiting, and a full batch is enough to write.
    fn gathering(&self) -> bool {
        self.flushes.is_empty() && self.lines < BATCH_LINES && !self.closed
    }
}

impl LogQueue {
    const fn new() -> Self {
        Self {
            pending: Mutex::new(Pending {
                batch: Vec::new(),
                lines: 0,
                flushes: Vec::new(),
                closed: false,
            }),
            ready: Condvar::new(),
            room: Condvar::new(),
        }
    }

    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Queue one encoded record. When the queue is full the caller waits for
    /// room, which is the backpressure a direct write had.
    fn push(&self, line: &[u8]) {
        let mut pending = self.pending();
        while pending.lines >= QUEUED_LINES && !pending.closed {
            pending = self
                .room
                .wait(pending)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        pending.batch.extend_from_slice(line);
        pending.lines += 1;
        let wake = pending.lines == 1 || pending.lines == BATCH_LINES;
        drop(pending);
        if wake {
            self.ready.notify_one();
        }
    }

    /// Ask to be told once everything queued so far has reached stderr.
    fn flush(&self) -> mpsc::Receiver<()> {
        let (done, finished) = mpsc::channel();
        self.pending().flushes.push(done);
        self.ready.notify_one();
        finished
    }

    #[cfg(test)]
    fn close(&self) {
        self.pending().closed = true;
        self.ready.notify_one();
    }

    /// The writer thread.
    fn write_to(&self, mut out: impl std::io::Write) {
        let mut batch = Vec::new();
        loop {
            let mut pending = self.pending();
            while pending.lines == 0 && pending.flushes.is_empty() {
                if pending.closed {
                    return;
                }
                pending = self
                    .ready
                    .wait(pending)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
            if pending.gathering() {
                pending = self
                    .ready
                    .wait_timeout_while(pending, GATHER, |pending| pending.gathering())
                    .map(|(pending, _)| pending)
                    .unwrap_or_else(|poisoned| poisoned.into_inner().0);
            }

            // The emptied buffer goes back in place of the full one, so
            // neither is allocated again.
            std::mem::swap(&mut batch, &mut pending.batch);
            pending.lines = 0;
            let flushes = std::mem::take(&mut pending.flushes);
            drop(pending);
            self.room.notify_all();

            if !batch.is_empty() {
                // One `write_all` on stderr holds its lock for the whole batch.
                let _ = out.write_all(&batch);
                let _ = out.flush();
                batch.clear();
            }
            for done in flushes {
                let _ = done.send(());
            }
        }
    }
}

/// The writer thread's queue, or `None` when the thread could not start and
/// every record is written by its caller.
fn writer() -> Option<&'static LogQueue> {
    static QUEUE: LogQueue = LogQueue::new();
    static STARTED: OnceLock<bool> = OnceLock::new();
    STARTED
        .get_or_init(|| {
            std::thread::Builder::new()
                .name("rahti-log".to_string())
                .spawn(|| QUEUE.write_to(std::io::stderr()))
                .is_ok()
        })
        .then_some(&QUEUE)
}

thread_local! {
    /// The buffer a record is encoded in before it is queued, kept so that
    /// writing a record allocates nothing.
    static LINE: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

/// Write one record.
///
/// An `urgent` record has reached stderr when this returns, in order behind
/// everything recorded before it: it is the record that explains a failure,
/// and the process may not live to write it later. Any other record is
/// queued for the writer thread.
fn write_record<T: Serialize + ?Sized>(urgent: bool, record: &T) {
    let mut line = LINE.take();
    line.clear();
    encode_record(record, &mut line);
    match writer() {
        Some(queue) => {
            queue.push(&line);
            if urgent {
                flush();
            }
        }
        None => write_now(&line),
    }
    LINE.set(line);
}

fn write_now(line: &[u8]) {
    use std::io::Write;

    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(line);
    let _ = stderr.flush();
}

/// Wait until every record written so far has reached stderr.
///
/// Request records are written by a background thread. A host calls this
/// before the process ends — `rahti::jobs::finish_shutdown()` does — so the
/// last requests served are in the log.
pub fn flush() {
    if let Some(queue) = writer() {
        let _ = queue.flush().recv_timeout(FLUSH_WAIT);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

#[cfg(test)]
fn reset_metrics() {
    METRICS.total.store(0, Ordering::Relaxed);
    METRICS.active.store(0, Ordering::Relaxed);
    METRICS.client_errors.store(0, Ordering::Relaxed);
    METRICS.server_errors.store(0, Ordering::Relaxed);
    METRICS.slow.store(0, Ordering::Relaxed);
    METRICS.duration_micros.store(0, Ordering::Relaxed);
    METRICS.max_duration_micros.store(0, Ordering::Relaxed);
}
