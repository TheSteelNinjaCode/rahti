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
/// The application's public origin, as `rahti` reads it: the host the
/// endpoint answers to, and the one browser origin it admits by default.
pub const APP_URL_ENV: &str = "APP_URL";
/// Full origins admitted for browser-based clients, in place of `APP_URL`.
pub const ALLOWED_ORIGINS_ENV: &str = "RAHTI_MCP_ALLOWED_ORIGINS";
/// The flag that overrides profile-based development mode, as `rahti` reads it.
const DEV_ENV: &str = "RAHTI_DEV";

pub fn routes() -> Router {
    let project = Project::open_http(".");
    let factory = move || {
        project
            .clone()
            .map(RahtiMcp::new)
            .map_err(std::io::Error::other)
    };
    let mut config = StreamableHttpServerConfig::default();
    let app_url = env::var(APP_URL_ENV).ok();
    let development = development_mode(env::var(DEV_ENV).ok().as_deref(), cfg!(debug_assertions));
    let (hosts, origins) = allowed(
        app_url.as_deref(),
        csv_env(ALLOWED_ORIGINS_ENV),
        development,
    );
    if let Some(hosts) = hosts {
        config = config.with_allowed_hosts(hosts);
    }
    if let Some(origins) = origins {
        config = config.with_allowed_origins(origins);
    }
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

/// The hosts and browser origins the endpoint admits, or `None` for the MCP
/// SDK's own default: loopback hosts, and no origin restriction.
///
/// The host is the one `APP_URL` names, so a deployment states its address
/// once. Development mode keeps the loopback beside it. An `APP_URL` that is
/// not an origin names no host, which leaves the loopback default: a
/// misconfigured deployment refuses rather than admitting every host.
fn allowed(
    app_url: Option<&str>,
    origins: Option<Vec<String>>,
    development: bool,
) -> (Option<Vec<String>>, Option<Vec<String>>) {
    let origin = app_url
        .map(|url| url.trim().trim_end_matches('/'))
        .filter(|url| {
            url.parse::<Uri>().is_ok_and(|uri| {
                uri.authority().is_some()
                    && matches!(uri.scheme_str(), Some("https" | "http"))
                    && matches!(uri.path(), "" | "/")
                    && uri.query().is_none()
            })
        });
    let hosts = origin.and_then(|origin| {
        let authority = origin.split_once("://")?.1;
        let mut hosts = vec![authority.to_owned()];
        if development {
            hosts.extend(["localhost", "127.0.0.1", "::1"].map(str::to_owned));
        }
        Some(hosts)
    });
    let origins = origins.or_else(|| origin.map(|origin| vec![origin.to_owned()]));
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
        let (hosts, origins) = allowed(Some("https://app.example.test/"), None, false);
        assert_eq!(hosts.unwrap(), ["app.example.test"]);
        assert_eq!(origins.unwrap(), ["https://app.example.test"]);

        // Development keeps the loopback beside the public host.
        let (hosts, _) = allowed(Some("https://app.example.test:8443"), None, true);
        assert_eq!(
            hosts.unwrap(),
            ["app.example.test:8443", "localhost", "127.0.0.1", "::1"]
        );

        // Explicit origins replace the default; the host is still APP_URL's.
        let explicit = vec!["https://tool.example.test".to_owned()];
        let (hosts, origins) = allowed(Some("https://app.example.test"), Some(explicit), false);
        assert_eq!(hosts.unwrap(), ["app.example.test"]);
        assert_eq!(origins.unwrap(), ["https://tool.example.test"]);
    }

    #[test]
    fn without_a_usable_origin_the_sdk_default_stands() {
        assert_eq!(allowed(None, None, false), (None, None));
        assert_eq!(allowed(Some("app.example.test"), None, false), (None, None));
        assert_eq!(
            allowed(Some("https://app.example.test/path"), None, true),
            (None, None)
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
