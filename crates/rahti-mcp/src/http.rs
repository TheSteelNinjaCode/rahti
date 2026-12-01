use std::{env, sync::Arc};

use axum::{
    Json, Router,
    extract::Request,
    http::{HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{any, get},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use serde_json::json;
use subtle::ConstantTimeEq;

use crate::{Project, RahtiMcp};

/// The bearer credential the endpoint accepts.
pub const TOKEN_ENV: &str = "RAHTI_MCP_TOKEN";
/// Full origins admitted for browser-based clients, in place of `APP_URL`.
pub const ALLOWED_ORIGINS_ENV: &str = "RAHTI_MCP_ALLOWED_ORIGINS";
/// The flag that overrides profile-based development mode, as `rahti` reads it.
const DEV_ENV: &str = "RAHTI_DEV";

/// The discovery document and the bearer-protected `/mcp/` endpoint.
///
/// `app_url` is the application's public origin as `rahti::app_url()` reads
/// and validates it; the generated router passes exactly that, so this crate
/// never parses `APP_URL` itself. It names the one host the endpoint answers
/// to besides the loopback in development, and the one browser origin it
/// admits unless `RAHTI_MCP_ALLOWED_ORIGINS` names others.
pub fn routes(app_url: Option<String>) -> Router {
    let project = Project::open_http(".");
    let factory = move || {
        project
            .clone()
            .map(RahtiMcp::new)
            .map_err(std::io::Error::other)
    };
    let development = development_mode(env::var(DEV_ENV).ok().as_deref(), cfg!(debug_assertions));
    let (hosts, origins) = allowed(
        app_url.as_deref(),
        csv_env(ALLOWED_ORIGINS_ENV),
        development,
    );
    // Origin validation is always on: with no origin admitted, a request
    // carrying `Origin` is refused, and a client that sends none — every
    // non-browser MCP client — is unaffected.
    let config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(hosts)
        .with_allowed_origins(origins)
        .enforce_origin_validation();
    let service: StreamableHttpService<RahtiMcp, LocalSessionManager> =
        StreamableHttpService::new(factory, Arc::default(), config);
    let protected = Router::new()
        .nest_service("/mcp/", service)
        .layer(middleware::from_fn(authorize));

    Router::new()
        .route("/mcp", any(canonical_redirect))
        .route("/.well-known/mcp.json", get(discovery))
        .merge(protected)
}

async fn canonical_redirect() -> Redirect {
    // Relative on purpose: an edge proxy that does not forward the original
    // scheme must never turn an HTTPS MCP request into an HTTP redirect.
    Redirect::temporary("/mcp/")
}

async fn discovery() -> Json<serde_json::Value> {
    Json(json!({
        "name": "rahti",
        "transport": "streamable-http",
        "endpoint": "/mcp/",
        "authentication": { "type": "bearer", "environment": TOKEN_ENV },
        "siteInfo": "/llms.txt",
    }))
}

async fn authorize(request: Request, next: Next) -> Response {
    if request.method() == Method::OPTIONS {
        return next.run(request).await;
    }
    let configured = env::var(TOKEN_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let provided = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));

    match configured.as_deref() {
        Some(expected) if token_matches(provided, expected) => next.run(request).await,
        Some(_) => unauthorized(),
        None if development_mode(env::var(DEV_ENV).ok().as_deref(), cfg!(debug_assertions)) => {
            next.run(request).await
        }
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": format!("{TOKEN_ENV} is not configured") })),
        )
            .into_response(),
    }
}

/// Rahti's development-mode rule: `RAHTI_DEV` decides when it is set, and the
/// build profile decides when it is not. Anything that is not an "on" word is
/// off, so a missing token is refused wherever development mode is off.
fn development_mode(flag: Option<&str>, debug_build: bool) -> bool {
    match flag {
        Some(value) => matches!(value.trim(), "1" | "true" | "on" | "yes"),
        None => debug_build,
    }
}

fn token_matches(provided: Option<&str>, expected: &str) -> bool {
    provided.is_some_and(|value| bool::from(value.as_bytes().ct_eq(expected.as_bytes())))
}

fn unauthorized() -> Response {
    let mut response = (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "A valid bearer token is required" })),
    )
        .into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Bearer realm=\"Rahti MCP\""),
    );
    response
}

/// The hosts and browser origins the endpoint admits.
///
/// `app_url` is already a validated origin, or `None` when the application
/// has none — unset, or a value `rahti` refused. Its host is admitted, and
/// development mode keeps the loopback beside it; without one only the
/// loopback answers. The browser origin admitted is `app_url`'s, with its
/// port stated, unless explicit origins replace it; without either, none is,
/// so a browser request fails closed.
fn allowed(
    app_url: Option<&str>,
    origins: Option<Vec<String>>,
    development: bool,
) -> (Vec<String>, Vec<String>) {
    let origin = app_url
        .and_then(|url| url.parse::<Uri>().ok())
        .and_then(|uri| {
            let scheme = uri.scheme_str()?.to_owned();
            let authority = uri.authority()?.clone();
            let port = authority
                .port_u16()
                .unwrap_or(if scheme == "https" { 443 } else { 80 });
            let origin = format!("{scheme}://{}:{port}", authority.host());
            Some((authority, origin))
        });
    let mut hosts = Vec::new();
    if let Some((authority, _)) = &origin {
        hosts.push(authority.as_str().to_owned());
    }
    if development || origin.is_none() {
        hosts.extend(["localhost", "127.0.0.1", "::1"].map(str::to_owned));
    }
    let origins = origins
        .or_else(|| origin.map(|(_, origin)| vec![origin]))
        .unwrap_or_default();
    (hosts, origins)
}

fn csv_env(name: &str) -> Option<Vec<String>> {
    let values = env::var(name)
        .ok()?
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    (!values.is_empty()).then_some(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    #[test]
    fn bearer_tokens_are_compared_exactly() {
        assert!(token_matches(Some("secret"), "secret"));
        assert!(!token_matches(Some("wrong"), "secret"));
        assert!(!token_matches(None, "secret"));
    }

    #[test]
    fn a_missing_token_is_open_only_in_development_mode() {
        // Unset: the build profile decides.
        assert!(development_mode(None, true));
        assert!(!development_mode(None, false));
        // Set: the flag decides, in either profile.
        assert!(development_mode(Some("1"), false));
        assert!(development_mode(Some(" true "), false));
        assert!(!development_mode(Some("0"), true));
        assert!(!development_mode(Some("false"), true));
        // Anything unrecognized is off: fail closed.
        assert!(!development_mode(Some(""), true));
        assert!(!development_mode(Some("maybe"), true));
    }

    #[test]
    fn the_application_origin_names_the_admitted_host_and_origin() {
        let (hosts, origins) = allowed(Some("https://app.example.test"), None, false);
        assert_eq!(hosts, ["app.example.test"]);
        // The port is stated, so the origin matches the default port alone.
        assert_eq!(origins, ["https://app.example.test:443"]);

        // Development keeps the loopback beside the public host.
        let (hosts, origins) = allowed(Some("https://app.example.test:8443"), None, true);
        assert_eq!(
            hosts,
            ["app.example.test:8443", "localhost", "127.0.0.1", "::1"]
        );
        assert_eq!(origins, ["https://app.example.test:8443"]);

        // Explicit origins replace the default; the host is still APP_URL's.
        let explicit = vec!["https://tool.example.test".to_owned()];
        let (hosts, origins) = allowed(Some("https://app.example.test"), Some(explicit), false);
        assert_eq!(hosts, ["app.example.test"]);
        assert_eq!(origins, ["https://tool.example.test"]);
    }

    #[test]
    fn without_an_application_origin_only_the_loopback_answers() {
        let (hosts, origins) = allowed(None, None, false);
        assert_eq!(hosts, ["localhost", "127.0.0.1", "::1"]);
        assert!(origins.is_empty());

        // Explicit origins still admit a browser client.
        let explicit = vec!["http://localhost:6274".to_owned()];
        let (_, origins) = allowed(None, Some(explicit), true);
        assert_eq!(origins, ["http://localhost:6274"]);
    }

    /// A request to the real endpoint, as a browser on `origin` would send it.
    async fn browser_request(
        app_url: Option<&str>,
        host: &str,
        origin: Option<&str>,
    ) -> StatusCode {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/mcp/")
            .header(header::HOST, host)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream");
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        routes(app_url.map(str::to_owned))
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn a_browser_origin_is_refused_without_an_application_origin() {
        // Test builds are development mode, so no token is needed to reach
        // the transport's own host and origin checks.
        assert_eq!(
            browser_request(None, "localhost", Some("https://evil.example.test")).await,
            StatusCode::FORBIDDEN
        );
        // A client that sends no Origin, as every non-browser client does,
        // is past the check.
        assert_ne!(
            browser_request(None, "localhost", None).await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn the_application_origin_is_the_one_browser_origin_admitted() {
        let app = Some("https://app.example.test");
        assert_ne!(
            browser_request(app, "app.example.test", Some("https://app.example.test")).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            browser_request(app, "app.example.test", Some("https://evil.example.test")).await,
            StatusCode::FORBIDDEN
        );
        // Another port on the same host is another origin.
        assert_eq!(
            browser_request(
                app,
                "app.example.test",
                Some("https://app.example.test:8443")
            )
            .await,
            StatusCode::FORBIDDEN
        );
        // A host APP_URL does not name is refused.
        assert_eq!(
            browser_request(app, "evil.example.test", None).await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn canonical_redirect_is_relative_and_preserves_the_method() {
        let response = Router::new()
            .route("/mcp", any(canonical_redirect))
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/mcp")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(response.headers()[header::LOCATION], "/mcp/");
    }

    #[test]
    fn unauthorized_responses_advertise_bearer_authentication() {
        let response = unauthorized();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers()[header::WWW_AUTHENTICATE],
            "Bearer realm=\"Rahti MCP\""
        );
    }
}
