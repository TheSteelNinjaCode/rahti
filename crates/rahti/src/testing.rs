//! A browser for router tests: requests in, responses out, cookies kept.
//!
//! An application test drives the generated router in process, with no
//! server and no port. A signed-in test needs what a browser does between
//! requests — keep the session cookie a sign-in handed out, keep the CSRF
//! cookie a page handed out, and send the token back with every `pp.rpc` —
//! and [`Client`] is that, in one value:
//!
//! ```ignore
//! let mut browser = rahti::testing::Client::new(crate::routes::router());
//!
//! let signed_in = browser
//!     .rpc("/signin", "sign_in", r#"{"email":"ada@example.test","password":"…"}"#)
//!     .await;
//! assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.body);
//!
//! let account = browser.get("/account").await;
//! assert!(account.body.contains("Ada"), "{}", account.body);
//! ```
//!
//! Nothing here is compiled into an application that does not name it.

use std::collections::BTreeMap;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use tower::ServiceExt;

#[cfg(test)]
#[path = "tests/testing.rs"]
mod tests;

/// The `Host` every request carries unless [`Client::host`] names another.
/// The CSRF cookie's development name follows its port, as it does for a
/// browser on the scaffold's address.
pub const HOST: &str = "127.0.0.1:3000";

/// An error Rahti found while rendering a page, in a build with debug
/// assertions: a binding rendered in a block whose `<script>` does not
/// declare the name it reads (`RAHTI_UNSCOPED_BINDING`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderError {
    /// The path of the request that rendered the page; empty outside one.
    pub route: String,
    /// The `file.rs:line` the binding is written at.
    pub at: String,
    pub message: String,
}

/// Every error Rahti has found while rendering in this process, each
/// distinct one once. Tests share a process, so look for the route asked
/// for:
///
/// ```ignore
/// browser.get("/orders").await;
/// let errors = rahti::testing::render_errors();
/// assert!(errors.iter().all(|error| error.route != "/orders"), "{errors:?}");
/// ```
///
/// Empty in a release build, which looks for none.
pub fn render_errors() -> Vec<RenderError> {
    crate::dev::render_errors()
}

/// One browser: a router, the cookies it has been handed, and the `Host` it
/// sends.
#[derive(Clone)]
pub struct Client {
    router: Router,
    cookies: BTreeMap<String, String>,
    host: String,
}

/// What the router answered, with the body read as text.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
}

impl Response {
    /// The `Location` a redirect names.
    pub fn location(&self) -> Option<&str> {
        self.headers
            .get(header::LOCATION)
            .and_then(|value| value.to_str().ok())
    }

    /// The body parsed as JSON, panicking with the body when it is not.
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("the body is not JSON ({error}):\n{}", self.body))
    }
}

impl Client {
    pub fn new(router: Router) -> Self {
        Self {
            router,
            cookies: BTreeMap::new(),
            host: HOST.to_string(),
        }
    }

    /// Send another `Host` from now on.
    pub fn host(mut self, host: impl Into<String>) -> Self {
        self.host = host.into();
        self
    }

    /// A cookie this browser holds.
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies.get(name).map(String::as_str)
    }

    /// Hold `value` under `name`, as though a response had set it — a tampered
    /// session, a cookie copied before signing out.
    pub fn set_cookie(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.cookies.insert(name.into(), value.into());
    }

    /// Drop a cookie, as clearing it in a browser would.
    pub fn remove_cookie(&mut self, name: &str) {
        self.cookies.remove(name);
    }

    /// `GET url`.
    pub async fn get(&mut self, url: &str) -> Response {
        self.send(Request::get(url).body(Body::empty()).expect("a request"))
            .await
    }

    /// `pp.rpc(name, payload)` from the page at `url`, with `payload` the JSON
    /// object the browser would send.
    ///
    /// The call carries the CSRF token this browser holds. With none yet it
    /// loads `url` first, as the browser loaded the page the call is made
    /// from; a page that answers with a redirect hands out no token, so a
    /// test of a signed-out call to a private page loads a public page first.
    pub async fn rpc(&mut self, url: &str, name: &str, payload: &str) -> Response {
        if self.csrf().is_none() {
            self.get(url).await;
        }
        let token = self.csrf().unwrap_or_default().to_string();
        self.send(
            Request::builder()
                .method(Method::POST)
                .uri(url)
                .header("x-pp-function", name)
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-csrf-token", token)
                .body(Body::from(payload.to_string()))
                .expect("a request"),
        )
        .await
    }

    /// Any request, with this browser's `Host` and cookies added and the
    /// cookies of the answer kept.
    pub async fn send(&mut self, mut request: Request<Body>) -> Response {
        let headers = request.headers_mut();
        if !headers.contains_key(header::HOST) {
            headers.insert(
                header::HOST,
                self.host.parse().expect("a Host header value"),
            );
        }
        if !self.cookies.is_empty() && !headers.contains_key(header::COOKIE) {
            let line = self
                .cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect::<Vec<_>>()
                .join("; ");
            headers.insert(header::COOKIE, line.parse().expect("a Cookie header value"));
        }

        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("the router answers every request");
        self.remember(response.headers());
        let (parts, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX)
            .await
            .expect("a readable body");
        Response {
            status: parts.status,
            headers: parts.headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    /// The CSRF token, under whichever name this response's mode gave it.
    fn csrf(&self) -> Option<&str> {
        self.cookies
            .iter()
            .find(|(name, _)| name.starts_with("pp_csrf") || name.starts_with("__Host-pp_csrf"))
            .map(|(_, value)| value.as_str())
    }

    /// Keep every cookie a response set, and drop every one it cleared.
    fn remember(&mut self, headers: &HeaderMap) {
        for line in headers.get_all(header::SET_COOKIE) {
            let Ok(line) = line.to_str() else { continue };
            let mut attributes = line.split(';');
            let Some((name, value)) = attributes.next().and_then(|pair| pair.split_once('='))
            else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            let expired = attributes.any(|attribute| {
                let attribute = attribute.trim().to_ascii_lowercase();
                attribute == "max-age=0" || attribute.starts_with("max-age=-")
            });
            if value.is_empty() || expired {
                self.cookies.remove(name);
            } else {
                self.cookies.insert(name.to_string(), value.to_string());
            }
        }
    }
}
