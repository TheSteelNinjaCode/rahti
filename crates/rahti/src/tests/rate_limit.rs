use std::fs;
use std::net::{IpAddr, Ipv4Addr};

use axum::Router;
use axum::body::to_bytes;
use axum::middleware::Next;
use axum::routing::get;
use tower::ServiceExt;

use super::*;

fn ip(last: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
}

#[test]
fn the_budget_allows_then_refuses_one_client() {
    let limiter = Limiter::new(RateLimit::per_minute(2));
    let now = Instant::now();

    assert_eq!(limiter.check(ip(1), now).remaining, 1);
    assert_eq!(limiter.check(ip(1), now).remaining, 0);
    assert!(!limiter.check(ip(1), now).allowed);
}

#[test]
fn clients_have_independent_buckets() {
    let limiter = Limiter::new(RateLimit::per_minute(1));
    let now = Instant::now();

    assert!(limiter.check(ip(1), now).allowed);
    assert!(limiter.check(ip(2), now).allowed);
}

#[test]
fn a_sliding_window_releases_an_expired_request() {
    let limiter = Limiter::new(RateLimit::per_second(1));
    let now = Instant::now();

    assert!(limiter.check(ip(1), now).allowed);
    assert!(
        !limiter
            .check(ip(1), now + Duration::from_millis(999))
            .allowed
    );
    assert!(limiter.check(ip(1), now + Duration::from_secs(1)).allowed);
}

#[test]
fn the_client_table_stays_bounded() {
    let limiter = Limiter::new(RateLimit {
        max_clients: 2,
        ..RateLimit::per_minute(1)
    });
    let now = Instant::now();

    limiter.check(ip(1), now);
    limiter.check(ip(2), now + Duration::from_millis(1));
    limiter.check(ip(3), now + Duration::from_millis(2));

    assert_eq!(limiter.store.lock().unwrap().clients.len(), 2);
}

fn request(client: Option<IpAddr>, forwarded: Option<&str>) -> Request {
    let mut request = Request::builder().uri("/").body(Body::empty()).unwrap();
    if let Some(client) = client {
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::new(client, 3000)));
    }
    if let Some(forwarded) = forwarded {
        request
            .headers_mut()
            .insert("x-forwarded-for", forwarded.parse().unwrap());
    }
    request
}

#[test]
fn forwarded_addresses_are_opt_in_and_must_be_ips() {
    let direct = ip(1);
    let forwarded = ip(9);
    let forwarded_request = request(Some(direct), Some("192.0.2.9, 10.0.0.1"));

    assert_eq!(client_ip(&forwarded_request, false), Some(direct));
    assert_eq!(client_ip(&forwarded_request, true), Some(forwarded));

    let malformed = request(Some(direct), Some("attacker-controlled"));
    assert_eq!(client_ip(&malformed, true), Some(direct));
}

#[test]
fn exempt_paths_cover_subtrees_but_root_does_not() {
    assert!(path_matches("/health", "/health"));
    assert!(path_matches("/health", "/health/live"));
    assert!(!path_matches("/health", "/healthy"));
    assert!(path_matches("/", "/"));
    assert!(!path_matches("/", "/account"));
}

#[test]
fn framework_probes_cannot_be_removed_from_the_exemptions() {
    let policy = RateLimit {
        exempt_paths: Vec::new(),
        ..RateLimit::per_minute(1)
    };
    let state = state(std::env::temp_dir().join("rahti-no-public-files-here"));

    for path in ["/health", "/ready"] {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        assert!(exempt(&policy, &state, &request));
    }
    // Nothing is routed beneath a probe, so that is the application's 404.
    for path in ["/health/live", "/ready/db", "/healthy"] {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        assert!(!exempt(&policy, &state, &request), "{path} is unlimited");
    }
}

#[test]
fn only_real_files_beneath_public_are_exempt() {
    let root = std::env::temp_dir().join(format!("rahti-rate-limit-{}", std::process::id()));
    let outside = root.with_extension("secret");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_file(&outside);
    fs::create_dir_all(root.join("css")).unwrap();
    fs::write(root.join("css/app.css"), "body{}").unwrap();
    fs::write(&outside, "secret").unwrap();
    let root = fs::canonicalize(&root).unwrap();

    assert!(public_file(&root, "/css/app.css"));
    assert!(!public_file(&root, "/css/missing.css"));
    assert!(!public_file(&root, "/../secret"));
    assert!(!public_file(&root, "/%2e%2e/secret"));
    // A directory is the file server's to answer (an index, a redirect);
    // only a path with nothing there is known to be a 404.
    assert_eq!(public_path(&root, "/css"), PublicPath::Other);
    assert_eq!(public_path(&root, "/css/missing.css"), PublicPath::Missing);
    assert_eq!(public_path(&root, "/../secret"), PublicPath::Missing);

    fs::remove_dir_all(&root).unwrap();
    fs::remove_file(&outside).unwrap();
}

#[tokio::test]
async fn a_rejected_rpc_gets_json_and_retry_headers() {
    let response = rejected(
        Outcome {
            allowed: false,
            limit: 1,
            remaining: 0,
            reset: 30,
        },
        &HeaderMap::from_iter([(
            header::HeaderName::from_static(RPC_HEADER),
            HeaderValue::from_static("save"),
        )]),
    );

    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()[header::RETRY_AFTER], "30");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[LIMIT_HEADER], "1");
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains(r#""error""#));
}

#[tokio::test]
async fn the_middleware_stops_an_exhausted_client_before_the_handler() {
    configure(RateLimit::per_minute(1));
    let state = state(std::env::temp_dir().join("rahti-no-public-files-here"));
    let app = Router::new()
        .route("/", get(|| async { "reached" }))
        .layer(layer(state));

    let first = app
        .clone()
        .oneshot(request(Some(ip(20)), None))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()[LIMIT_HEADER], "1");

    let mut second = request(Some(ip(20)), None);
    second
        .headers_mut()
        .insert(RPC_HEADER, HeaderValue::from_static("save"));
    let second = app.oneshot(second).await.unwrap();
    assert_eq!(second.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(second.headers().contains_key(header::RETRY_AFTER));
    let body = to_bytes(second.into_body(), usize::MAX).await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains(r#""error""#));

    configure(RateLimit::default());
}

#[test]
#[should_panic(expected = "window must be greater than zero")]
fn a_zero_window_is_rejected_at_configuration() {
    Limiter::new(RateLimit {
        window: Duration::ZERO,
        ..RateLimit::default()
    });
}

#[test]
fn the_default_exempts_all_development_tooling() {
    let policy = RateLimit::default();
    for path in [
        "/__rahti/dev",
        "/__rahti/dev.js",
        "/__rahti/dev/log",
        "/__rahti/dev/status",
    ] {
        assert!(
            policy
                .exempt_paths
                .iter()
                .any(|candidate| path_matches(candidate, path)),
            "{path} spends the budget"
        );
    }
    assert!(
        !policy
            .exempt_paths
            .iter()
            .any(|candidate| path_matches(candidate, "/_rahti/client.js"))
    );
}

#[test]
fn exempt_adds_to_the_default_exemptions() {
    let policy = RateLimit::default()
        .exempt("/api/hooks")
        .exempt("/api/hooks");
    assert!(
        policy.exempt_paths.iter().any(|p| p == "/__rahti"),
        "the development subtree was dropped"
    );
    assert_eq!(
        policy
            .exempt_paths
            .iter()
            .filter(|p| *p == "/api/hooks")
            .count(),
        1
    );
}

#[test]
fn the_default_budget_follows_development_mode() {
    let expected = if crate::dev::enabled() {
        DEVELOPMENT_REQUESTS
    } else {
        PRODUCTION_REQUESTS
    };
    assert_eq!(RateLimit::default().requests, expected);
}

/// A path a route claims is answered by that route even when `public/` holds
/// a file of the same name, so only an unrouted path and the versioned-asset
/// route ask the file system.
#[tokio::test]
async fn a_routed_path_is_never_a_public_file() {
    let root = std::env::temp_dir().join(format!("rahti-routed-public-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("routed.css"), "body{}").unwrap();
    fs::write(root.join("served.css"), "body{}").unwrap();
    let root = fs::canonicalize(&root).unwrap();

    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = {
        let (root, seen) = (root.clone(), seen.clone());
        move |request: Request, next: Next| {
            let (root, seen) = (root.clone(), seen.clone());
            async move {
                let public = request_for_public_file(&root, &request);
                seen.lock()
                    .unwrap()
                    .push((request.uri().path().to_string(), public));
                next.run(request).await
            }
        }
    };
    let router = Router::new()
        .route("/routed.css", get(|| async { "from the route" }))
        .route(
            &format!("{}{{*rest}}", crate::assets::PREFIX),
            get(|| async { "from the asset route" }),
        )
        .fallback(|| async { "from the fallback" })
        .layer(axum::middleware::from_fn(record));

    for path in [
        "/routed.css",
        "/served.css",
        "/missing.css",
        "/_rahti/v/0123abcd/served.css",
    ] {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        router.clone().oneshot(request).await.unwrap();
    }

    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("/routed.css".to_string(), false),
            ("/served.css".to_string(), true),
            ("/missing.css".to_string(), false),
            ("/_rahti/v/0123abcd/served.css".to_string(), true),
        ]
    );
    fs::remove_dir_all(&root).unwrap();
}

/// The observability layer outside this one asks the file system first; its
/// answer is read from the request rather than asked for again.
#[test]
fn a_public_file_answer_already_on_the_request_is_used() {
    let state = state(PathBuf::from("a-public-directory-that-does-not-exist"));
    let policy = RateLimit::default();
    let request = |known: Option<PublicPath>| {
        let mut request = Request::builder()
            .uri("/css/app.css")
            .body(Body::empty())
            .unwrap();
        if let Some(known) = known {
            request.extensions_mut().insert(known);
        }
        request
    };

    assert!(exempt(&policy, &state, &request(Some(PublicPath::File))));
    assert!(!exempt(
        &policy,
        &state,
        &request(Some(PublicPath::Missing))
    ));
    assert!(!exempt(&policy, &state, &request(Some(PublicPath::Other))));
    // Nothing recorded: this layer asks, and the file is not there.
    assert!(!exempt(&policy, &state, &request(None)));
}

// ------------------------------------------------------------------ budgets

/// A keyed budget refuses one key with a public 429 and leaves every other
/// key alone — the sign-in shape: five tries per account, whatever address
/// they come from.
#[test]
fn a_budget_refuses_one_key_and_not_another() {
    static SIGN_IN: Budget = Budget::new(2, Duration::from_secs(60));
    let now = Instant::now();

    SIGN_IN.spend_at("ada@example.com", 2, now).unwrap();
    SIGN_IN.spend_at("ada@example.com", 2, now).unwrap();
    let refused = SIGN_IN.spend_at("ada@example.com", 2, now).unwrap_err();
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.client_message(false), BUDGET_SPENT);
    assert!(!refused.message().contains("ada@example.com"));
    assert_eq!(refused.details().unwrap()["retryAfter"], 60);

    SIGN_IN.spend_at("grace@example.com", 2, now).unwrap();
}

/// The window slides, a refusal is not counted, and `forgive` clears a key.
#[test]
fn a_key_may_bring_its_own_rate() {
    let budget = Budget::new(1, Duration::from_secs(60));
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    for second in 0..5 {
        budget.spend_at("paid", 5, at(second)).unwrap();
    }
    let wait = |refused: crate::Error| refused.details().unwrap()["retryAfter"].clone();
    assert_eq!(wait(budget.spend_at("paid", 5, at(10)).unwrap_err()), 50);
    // Raised, it counts at once. Lowered to two, four of the six have to pass.
    budget.spend_at("paid", 6, at(10)).unwrap();
    assert_eq!(wait(budget.spend_at("paid", 2, at(10)).unwrap_err()), 54);
    assert!(budget.spend_at("paid", 2, at(63)).is_err());
    budget.spend_at("paid", 2, at(64)).unwrap();
    // Nothing at all is a rate too.
    assert_eq!(wait(budget.spend_at("off", 0, at(0)).unwrap_err()), 60);
}

#[test]
fn a_budget_slides_and_can_be_forgiven() {
    let budget = Budget::new(1, Duration::from_secs(10));
    let now = Instant::now();

    budget.spend_at("key", 1, now).unwrap();
    for _ in 0..3 {
        assert!(budget.spend_at("key", 1, now).is_err());
    }
    budget
        .spend_at("key", 1, now + Duration::from_secs(10))
        .expect("the first request left the window");

    assert_eq!(budget.remaining("key"), 0);
    budget.forgive("key");
    assert_eq!(budget.remaining("key"), 1);
}

#[test]
fn a_budget_holds_a_bounded_number_of_keys() {
    let budget = Budget::new(1, Duration::from_secs(60));
    let now = Instant::now();
    for key in 0..=Budget::MAX_KEYS {
        budget.spend_at(&key.to_string(), 1, now).unwrap();
    }
    assert_eq!(budget.store().keys.len(), Budget::MAX_KEYS);
}

/// The refusal is in the format the client asked for: a page for a browser,
/// Problem Details for an API client, the same headers on both.
#[tokio::test]
async fn a_rejected_api_client_gets_a_problem() {
    let outcome = Outcome {
        allowed: false,
        limit: 1,
        remaining: 0,
        reset: 30,
    };
    for (accept, kind) in [
        ("application/json", "application/problem+json"),
        ("text/html,*/*;q=0.8", "text/html; charset=utf-8"),
    ] {
        let headers = HeaderMap::from_iter([(header::ACCEPT, HeaderValue::from_static(accept))]);
        let response = rejected(outcome, &headers);
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::CONTENT_TYPE], kind);
        assert_eq!(response.headers()[header::RETRY_AFTER], "30");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[LIMIT_HEADER], "1");
    }
}
