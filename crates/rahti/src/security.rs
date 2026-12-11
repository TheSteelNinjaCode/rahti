//! Baseline browser security headers for every HTTP response.
//!
//! The generated router installs [`layer`] once, outside pages, RPCs,
//! development routes, and public files. Applications get safe defaults and
//! may replace them during startup with [`configure`]. A response's own header
//! always wins, which permits a route to apply a stricter policy.

use std::sync::atomic::{AtomicPtr, Ordering};
use std::task::{Context, Poll};

use axum::extract::Request;
use axum::http::header::Entry;
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::response::Response;
use futures_util::FutureExt;
use futures_util::future::Map;
use tower::{Layer, Service};

#[cfg(test)]
#[path = "tests/security.rs"]
mod tests;

const CONTENT_SECURITY_POLICY: &str = "content-security-policy";
const PERMISSIONS_POLICY: &str = "permissions-policy";
const REFERRER_POLICY: &str = "referrer-policy";
const X_CONTENT_TYPE_OPTIONS: &str = "x-content-type-options";
const X_FRAME_OPTIONS: &str = "x-frame-options";
const STRICT_TRANSPORT_SECURITY: &str = "strict-transport-security";
const CROSS_ORIGIN_OPENER_POLICY: &str = "cross-origin-opener-policy";
const CROSS_ORIGIN_EMBEDDER_POLICY: &str = "cross-origin-embedder-policy";
const CROSS_ORIGIN_RESOURCE_POLICY: &str = "cross-origin-resource-policy";

/// Application-wide browser security-header policy.
///
/// Set a field to `None` to omit that header. Configuration is validated when
/// installed, before a request can observe it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityHeaders {
    pub content_security_policy: Option<String>,
    pub permissions_policy: Option<String>,
    pub referrer_policy: Option<String>,
    pub x_content_type_options: Option<String>,
    pub x_frame_options: Option<String>,
    /// Written only outside Rahti development mode. TLS normally terminates at
    /// a reverse proxy, but browsers still consume HSTS from this response.
    pub strict_transport_security: Option<String>,
    /// `Cross-Origin-Opener-Policy`. With `same-origin` and an embedder
    /// policy, a page is cross-origin isolated: `SharedArrayBuffer` and
    /// high-resolution timers. Off by default.
    pub cross_origin_opener_policy: Option<String>,
    /// `Cross-Origin-Embedder-Policy`: `require-corp` or `credentialless`.
    /// Written on every response, so a worker served from `public/` carries
    /// it too. Off by default.
    pub cross_origin_embedder_policy: Option<String>,
    /// `Cross-Origin-Resource-Policy`: which origins may embed this
    /// application's responses. Off by default.
    pub cross_origin_resource_policy: Option<String>,
}

impl Default for SecurityHeaders {
    fn default() -> Self {
        baseline(!crate::dev::enabled())
    }
}

fn baseline(production: bool) -> SecurityHeaders {
    let mut connect = "'self' ws: wss: https: blob:".to_string();
    let mut media = "'self' data: blob: https:".to_string();
    let mut frames = "'self' https:".to_string();
    if !production {
        connect.push_str(" http://localhost:* http://127.0.0.1:*");
        media.push_str(" http:");
        frames.push_str(" http:");
    }

    SecurityHeaders {
        content_security_policy: Some(format!(
            "default-src 'self'; \
             script-src 'self'; \
             worker-src 'self' blob:; \
             style-src 'self' 'unsafe-inline' https:; \
             img-src {media}; media-src {media}; \
             font-src 'self' data: https:; \
             connect-src {connect}; frame-src {frames}; \
             object-src 'none'; base-uri 'self'; form-action 'self'; \
             frame-ancestors 'self'; \
             require-trusted-types-for 'script'; trusted-types pulsepoint"
        )),
        permissions_policy: Some(
            "camera=(self), geolocation=(self), microphone=(self), payment=(self), usb=(self)"
                .to_string(),
        ),
        referrer_policy: Some("strict-origin-when-cross-origin".to_string()),
        x_content_type_options: Some("nosniff".to_string()),
        x_frame_options: Some("SAMEORIGIN".to_string()),
        // This host only: `includeSubDomains` would bind every subdomain of
        // the site, which the application cannot know are all HTTPS.
        strict_transport_security: Some("max-age=31536000".to_string()),
        cross_origin_opener_policy: None,
        cross_origin_embedder_policy: None,
        cross_origin_resource_policy: None,
    }
}

/// A policy as the response layer writes it: each header parsed once.
///
/// The values are static text, so writing one into a response copies a
/// pointer rather than taking a share of a counted buffer every worker
/// thread would then contend for.
#[derive(Debug)]
struct Installed {
    always: Vec<(HeaderName, HeaderValue)>,
    production: Vec<(HeaderName, HeaderValue)>,
}

impl Installed {
    fn compile(settings: SecurityHeaders) -> Self {
        let mut always = Vec::new();
        optional_header(
            &mut always,
            CONTENT_SECURITY_POLICY,
            settings.content_security_policy,
        );
        optional_header(&mut always, PERMISSIONS_POLICY, settings.permissions_policy);
        optional_header(&mut always, REFERRER_POLICY, settings.referrer_policy);
        optional_header(
            &mut always,
            X_CONTENT_TYPE_OPTIONS,
            settings.x_content_type_options,
        );
        optional_header(&mut always, X_FRAME_OPTIONS, settings.x_frame_options);
        optional_header(
            &mut always,
            CROSS_ORIGIN_OPENER_POLICY,
            settings.cross_origin_opener_policy,
        );
        optional_header(
            &mut always,
            CROSS_ORIGIN_EMBEDDER_POLICY,
            settings.cross_origin_embedder_policy,
        );
        optional_header(
            &mut always,
            CROSS_ORIGIN_RESOURCE_POLICY,
            settings.cross_origin_resource_policy,
        );

        let mut production = Vec::new();
        optional_header(
            &mut production,
            STRICT_TRANSPORT_SECURITY,
            settings.strict_transport_security,
        );
        Self { always, production }
    }
}

fn optional_header(
    headers: &mut Vec<(HeaderName, HeaderValue)>,
    name: &'static str,
    value: Option<String>,
) {
    let Some(value) = value else {
        return;
    };
    if let Err(error) = HeaderValue::from_str(&value) {
        panic!("rahti: security header `{name}` is invalid: {error}");
    }
    // A policy is installed at startup and read by every response until the
    // process ends, so its text is kept for that long.
    let value = HeaderValue::from_static(Box::leak(value.into_boxed_str()));
    headers.push((HeaderName::from_static(name), value));
}

/// The installed policy. Null until the first response or [`configure`].
static CONFIGURED: AtomicPtr<Installed> = AtomicPtr::new(std::ptr::null_mut());

fn install(settings: SecurityHeaders) -> &'static Installed {
    let installed: &'static mut Installed = Box::leak(Box::new(Installed::compile(settings)));
    CONFIGURED.store(installed, Ordering::Release);
    installed
}

/// Replace the complete application security-header policy.
///
/// Call during application initialization before building the router. Later
/// calls replace it so in-process integration tests can install their policy.
pub fn configure(settings: SecurityHeaders) {
    install(settings);
}

/// The policy in force: one read of a pointer that changes only when an
/// application configures a policy.
fn installed() -> &'static Installed {
    let current = CONFIGURED.load(Ordering::Acquire);
    // SAFETY: the pointer is null or came from `Box::leak` in `install`, and
    // a policy that was installed is never freed or written again.
    match unsafe { current.as_ref() } {
        Some(installed) => installed,
        None => install(SecurityHeaders::default()),
    }
}

/// The generated router's response layer. Existing response headers win.
pub fn layer() -> SecurityHeadersLayer {
    SecurityHeadersLayer
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct SecurityHeadersLayer;

impl<S> Layer<S> for SecurityHeadersLayer {
    type Service = SecurityHeadersService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        SecurityHeadersService { inner }
    }
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct SecurityHeadersService<S> {
    inner: S,
}

/// What the inner service answers with, on its way out through [`secure`].
type Answer<B, E> = Result<Response<B>, E>;

impl<S, B> Service<Request> for SecurityHeadersService<S>
where
    S: Service<Request, Response = Response<B>>,
{
    type Response = Response<B>;
    type Error = S::Error;
    type Future = Map<S::Future, fn(Answer<B, S::Error>) -> Answer<B, S::Error>>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        self.inner.call(request).map(secure)
    }
}

fn secure<B, E>(answer: Answer<B, E>) -> Answer<B, E> {
    answer.map(|mut response| {
        apply(response.headers_mut(), installed(), !crate::dev::enabled());
        response
    })
}

fn apply(headers: &mut HeaderMap, settings: &Installed, production: bool) {
    // Room for these and for what the layers outside this one add — the
    // request id, an encoding — so the map grows once.
    headers.reserve(settings.always.len() + settings.production.len() + 2);
    insert_missing(headers, &settings.always);
    if production {
        insert_missing(headers, &settings.production);
    }
}

fn insert_missing(target: &mut HeaderMap, source: &[(HeaderName, HeaderValue)]) {
    for (name, value) in source {
        if let Entry::Vacant(slot) = target.entry(name) {
            slot.insert(value.clone());
        }
    }
}
