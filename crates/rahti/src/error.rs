//! Error boundaries.
//!
//! An `error.rs` catches failures from every page in its subtree, the way
//! Next.js nests `error.tsx`. The nearest boundary above a page wins, and the
//! rendered error takes the page's place *inside* the layouts above that
//! boundary — layouts deeper than the boundary are skipped, because the
//! subtree that owns them is what failed.
//!
//! Two things reach a boundary:
//!
//! - a page returning [`Err`], via [`Error`];
//! - a page panicking, via [`panic_response`] and `tower_http`'s
//!   `CatchPanicLayer`, which `src/routes.rs` mounts closest to the handler.

use std::any::Any;
use std::fmt::Display;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use super::html::{Html, PageBody};

pub(crate) const UNEXPECTED_ERROR: &str = "An unexpected error occurred.";

#[cfg(test)]
#[path = "tests/error.rs"]
mod tests;

/// Carried on a failed response so the boundary layer can tell a real error
/// from an ordinary 5xx a handler chose to return.
#[derive(Debug, Clone)]
pub struct ErrorSource(pub String);

/// A page failure.
///
/// Deliberately does not implement [`std::error::Error`], so that
/// `From<E: Error>` stays available for `?`. It does implement [`Display`],
/// which writes [`Error::message`]: the diagnostic, private text of a 5xx
/// included. That is what a log line or a job's failure wants, and never an
/// answer to a client.
///
/// The fields live behind one allocation, so the value is a single pointer:
/// a `rahti::Result<T>` stays small, and Clippy's `result_large_err` has
/// nothing to report on an application's handlers.
#[derive(Debug, Clone)]
pub struct Error(Box<ErrorInner>);

#[derive(Debug, Clone)]
struct ErrorInner {
    status: StatusCode,
    message: String,
    public_message: Option<String>,
    details: Option<serde_json::Value>,
    /// Built by [`Error::public`]: an answer the application chose to give,
    /// rather than something that went wrong.
    deliberate: bool,
}

impl Error {
    /// An expected failure. Messages on 4xx statuses are public; messages on
    /// 5xx statuses remain private unless explicitly replaced or exposed.
    pub fn new(status: StatusCode, message: impl Display) -> Self {
        let message = message.to_string();
        Error(Box::new(ErrorInner {
            status,
            public_message: (!status.is_server_error()).then(|| message.clone()),
            message,
            details: None,
            deliberate: false,
        }))
    }

    /// A private 500 — the usual case for `.map_err(Error::internal)?`.
    ///
    /// The diagnostic is visible in development and server logs, but a
    /// production client receives only a generic message.
    pub fn internal(message: impl Display) -> Self {
        Error::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    /// An error whose message is intentionally safe for every client.
    ///
    /// Prefer [`Error::new`] for expected 4xx failures and [`Error::internal`]
    /// for unexpected failures. This constructor is for deliberate public
    /// 5xx explanations such as a maintenance response, and `cargo rahti
    /// status` reports one as a note rather than a failure.
    pub fn public(status: StatusCode, message: impl Display) -> Self {
        let message = message.to_string();
        Error(Box::new(ErrorInner {
            status,
            public_message: Some(message.clone()),
            message,
            details: None,
            deliberate: true,
        }))
    }

    pub fn status(&self) -> StatusCode {
        self.0.status
    }

    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// The diagnostic, moved out.
    pub(crate) fn into_message(self) -> String {
        self.0.message
    }

    /// Replace the client-facing text while retaining the original diagnostic
    /// for server logs.
    pub fn with_public_message(mut self, message: impl Display) -> Self {
        self.0.public_message = Some(message.to_string());
        self
    }

    /// Structured error context for an RPC response. Object fields are merged
    /// beside the wire's `error` message; page boundaries continue to receive
    /// only status and message. Unexpected production failures suppress these
    /// details with their diagnostic message.
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.0.details = Some(details);
        self
    }

    pub fn details(&self) -> Option<&serde_json::Value> {
        self.0.details.as_ref()
    }

    pub(crate) fn client_message(&self, development: bool) -> &str {
        if development {
            &self.0.message
        } else {
            self.0.public_message.as_deref().unwrap_or(UNEXPECTED_ERROR)
        }
    }

    pub(crate) fn client_details(&self, development: bool) -> Option<&serde_json::Value> {
        (development || self.0.public_message.is_some())
            .then_some(self.0.details.as_ref())
            .flatten()
    }

    pub(crate) fn record(&self, target: &str) {
        let message = format!("rahti: {} — {}", self.0.status, self.0.message);
        if !self.0.status.is_server_error() {
            super::dev::record_server("warn", target, &message);
        } else if self.0.deliberate {
            super::dev::record_deliberate(target, &message);
        } else {
            super::dev::record_server("error", target, &message);
        }
    }
}

impl Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl<E: std::error::Error + Send + Sync + 'static> From<E> for Error {
    fn from(err: E) -> Self {
        Error::internal(err)
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        self.record("page");
        let client_message = self.client_message(super::dev::enabled()).to_string();
        problem_response(self.0.status, client_message)
    }
}

/// What `error.rs` receives.
///
/// `message` is safe client text. In development it contains the originating
/// diagnostic; unexpected production failures carry only a generic or
/// explicitly supplied public message. The full diagnostic is recorded before
/// this value is built.
#[derive(Debug, Clone)]
pub struct ErrorInfo {
    status: StatusCode,
    message: String,
    request_id: Option<super::observability::RequestId>,
}

impl ErrorInfo {
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// The HTTP status as a number, for display.
    pub fn code(&self) -> u16 {
        self.status.as_u16()
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// Correlation id for a support reference when production observability is
    /// enabled. It is not a credential and may be shown to the user.
    pub fn request_id(&self) -> Option<&super::observability::RequestId> {
        self.request_id.as_ref()
    }

    /// `"Internal Server Error"` and the like — safe to show anyone.
    pub fn reason(&self) -> &'static str {
        self.status.canonical_reason().unwrap_or("Error")
    }
}

/// The page result type. `pub async fn page() -> rahti::Result` is the
/// fallible form of `-> Html`.
pub type Result<T = Html> = std::result::Result<T, Error>;

/// Turn a panic into a response a boundary can render.
///
/// Handed to `CatchPanicLayer::custom` by generated code.
pub fn panic_response(err: Box<dyn Any + Send + 'static>) -> Response {
    let message = if let Some(s) = err.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = err.downcast_ref::<String>() {
        s.clone()
    } else {
        "panicked".to_string()
    };

    let error = Error::internal(message);
    error.record("page-panic");
    let client_message = error.client_message(super::dev::enabled()).to_string();
    problem_response(StatusCode::INTERNAL_SERVER_ERROR, client_message)
}

/// Whether the client asked for JSON and not for a page: an `Accept` that
/// names `application/json` or an `application/…+json` type, and no HTML.
/// A browser names HTML, and `*/*` alone asks for nothing in particular, so
/// both keep the HTML answer. An rpc has a JSON shape of its own.
pub(crate) fn wants_problem(headers: &HeaderMap) -> bool {
    if headers.contains_key(super::rate_limit::RPC_HEADER) {
        return false;
    }
    let mut json = false;
    let ranges = headers
        .get_all(axum::http::header::ACCEPT)
        .into_iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','));
    for range in ranges {
        let mut parts = range.split(';');
        let media = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
        let refused = parts.any(|parameter| {
            parameter
                .trim()
                .strip_prefix("q=")
                .and_then(|quality| quality.parse::<f32>().ok())
                == Some(0.0)
        });
        if refused {
            continue;
        }
        if matches!(media.as_str(), "text/html" | "application/xhtml+xml") {
            return false;
        }
        json |= media
            .strip_prefix("application/")
            .is_some_and(|kind| kind == "json" || kind.ends_with("+json"));
    }
    json
}

/// What a `route.rs` answers for a method it does not export: 405, with the
/// methods it has in `Allow`, which the router writes.
pub async fn method_not_allowed(headers: HeaderMap) -> Response {
    let status = StatusCode::METHOD_NOT_ALLOWED;
    if wants_problem(&headers) {
        problem_response(status, "This path does not answer this method.".into())
    } else {
        status.into_response()
    }
}

pub(crate) fn problem_response(status: StatusCode, detail: String) -> Response {
    let mut body = serde_json::Map::new();
    body.insert(
        "type".into(),
        serde_json::Value::String("about:blank".into()),
    );
    body.insert(
        "title".into(),
        serde_json::Value::String(status.canonical_reason().unwrap_or("Error").into()),
    );
    body.insert("status".into(), status.as_u16().into());
    body.insert("detail".into(), serde_json::Value::String(detail.clone()));
    if let Some(request_id) = super::observability::request_id() {
        body.insert(
            "requestId".into(),
            serde_json::Value::String(request_id.to_string()),
        );
    }

    let mut response = (status, serde_json::to_vec(&body).unwrap_or_default()).into_response();
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/problem+json"),
    );
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response.extensions_mut().insert(ErrorSource(detail));
    response
}

/// Render a failed response through one error boundary.
///
/// Anything that is not a failure passes through untouched, so this layer is
/// inert on every successful request.
pub async fn apply_error(
    boundary: impl crate::convention::ErrorFunction,
    res: Response,
) -> Response {
    // An rpc answers the page's own URL, so it passes under this layer on its
    // way out. The caller is `fetch`, and a page rendered in place of the JSON
    // it asked for is not something it can read.
    if res.extensions().get::<super::rpc::RpcBody>().is_some() {
        return res;
    }

    let status = res.status();

    let message = match res.extensions().get::<ErrorSource>() {
        Some(source) => source.0.clone(),
        // A handler that returned a bare 5xx never went through `Error`, so
        // there is nothing to report beyond the status itself.
        None if status.is_server_error() => {
            status.canonical_reason().unwrap_or("Error").to_string()
        }
        None => return res,
    };

    let (mut parts, _) = res.into_parts();
    let body = boundary(ErrorInfo {
        status,
        message,
        request_id: super::observability::request_id(),
    });

    // Hand back a page: outer layouts wrap this exactly as they would have
    // wrapped the page that failed.
    // The route files below the boundary are what failed: the error page
    // takes their place in the route.
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    parts.extensions.remove::<ErrorSource>();
    parts.extensions.remove::<super::layout::Route>();
    parts.extensions.insert(PageBody);
    // A development error page shows without the runtime: a server error
    // can be what stopped it.
    if super::dev::enabled() && status.is_server_error() {
        parts.extensions.insert(super::layout::PlainDocument);
    }
    let (body, template) = super::html::Template::split(body);
    parts.extensions.insert(template);

    let mut res = axum::response::Response::from_parts(parts, body);
    res.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    res
}
