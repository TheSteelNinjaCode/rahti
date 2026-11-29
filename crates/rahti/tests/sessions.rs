//! Revocable sessions, through the real guard.
//!
//! A test binary of its own, because the auth policy is process-wide: every
//! step below shares one installed policy, so they run as one test in order.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::routing::get;
use rahti::auth::{
    self, AuthSettings, MemorySessionStore, SessionRecord, SessionStore, SessionStoreError,
    SessionStoreFuture,
};
use tower::ServiceExt;

/// A store that can be taken down, to see what an outage does.
#[derive(Debug, Default)]
struct Flaky {
    rows: MemorySessionStore,
    down: AtomicBool,
}

impl Flaky {
    fn check(&self) -> Result<(), SessionStoreError> {
        if self.down.load(Ordering::Relaxed) {
            Err(SessionStoreError::new("the database is away"))
        } else {
            Ok(())
        }
    }
}

impl SessionStore for Flaky {
    fn insert(&self, session: SessionRecord) -> SessionStoreFuture<'_, ()> {
        Box::pin(async move {
            self.check()?;
            self.rows.insert(session).await
        })
    }
    fn is_live<'a>(&'a self, id: &'a str, now: u64) -> SessionStoreFuture<'a, bool> {
        Box::pin(async move {
            self.check()?;
            self.rows.is_live(id, now).await
        })
    }
    fn extend<'a>(&'a self, id: &'a str, expires: u64) -> SessionStoreFuture<'a, ()> {
        Box::pin(async move {
            self.check()?;
            self.rows.extend(id, expires).await
        })
    }
    fn revoke<'a>(&'a self, id: &'a str) -> SessionStoreFuture<'a, ()> {
        Box::pin(async move {
            self.check()?;
            self.rows.revoke(id).await
        })
    }
    fn revoke_subject<'a>(&'a self, subject: &'a str) -> SessionStoreFuture<'a, u64> {
        Box::pin(async move {
            self.check()?;
            self.rows.revoke_subject(subject).await
        })
    }
    fn purge(&self, now: u64) -> SessionStoreFuture<'_, u64> {
        Box::pin(async move {
            self.check()?;
            self.rows.purge(now).await
        })
    }
}

fn policy(sessions: Option<Arc<dyn SessionStore>>, sliding: bool) -> AuthSettings {
    AuthSettings {
        secret: "a-test-secret-long-enough".to_string(),
        cookie: "sid_test".to_string(),
        validity: Duration::from_secs(3_600),
        sliding,
        all_private: false,
        private_routes: vec!["/private".to_string()],
        public_routes: vec!["/".to_string()],
        auth_routes: Vec::new(),
        signin: "/signin".to_string(),
        after_signin: "/".to_string(),
        after_signout: "/".to_string(),
        sessions,
    }
}

fn router() -> Router {
    Router::new()
        .route(
            "/signin",
            get(|| async {
                auth::sign_in_as(7, &serde_json::json!({ "id": 7 }));
                "in"
            }),
        )
        .route(
            "/signin-anonymous",
            get(|| async {
                auth::sign_in(&serde_json::json!({ "id": 7 }));
                "in"
            }),
        )
        .route(
            "/signout",
            get(|| async {
                auth::sign_out();
                "out"
            }),
        )
        .route(
            "/everywhere",
            get(|| async {
                match auth::revoke_sessions("7").await {
                    Ok(count) => count.to_string(),
                    Err(error) => error.to_string(),
                }
            }),
        )
        .route(
            "/me",
            get(|| async {
                match auth::session() {
                    Some(session) if session.id().is_some() => "recorded",
                    Some(_) => "stateless",
                    None => "nobody",
                }
            }),
        )
        .route("/private", get(|| async { "secret" }))
        .layer(axum::middleware::from_fn(rahti::auth_guard))
}

/// One request. Answers the status, the body, and the session cookie the
/// response set: `Some("")` when it cleared it.
async fn call(path: &str, cookie: Option<&str>) -> (StatusCode, String, Option<String>) {
    let mut request = Request::builder().uri(path);
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, format!("sid_test={cookie}"));
    }
    let response = router()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let set = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .filter_map(|line| line.split(';').next()?.strip_prefix("sid_test="))
        .map(str::to_string)
        .next();
    let body = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned(), set)
}

async fn sign_in() -> String {
    call("/signin", None)
        .await
        .2
        .expect("a sign-in sets the cookie")
}

async fn who(cookie: &str) -> String {
    call("/me", Some(cookie)).await.1
}

#[tokio::test]
async fn a_recorded_session_can_be_taken_back() {
    let store = Arc::new(Flaky::default());
    auth::configure(policy(Some(store.clone()), false));

    // Signing in writes the row, and the cookie is honoured while it stands.
    let first = sign_in().await;
    assert_eq!(store.rows.len(), 1);
    assert_eq!(who(&first).await, "recorded");
    assert_eq!(
        call("/private", Some(&first)).await.0,
        StatusCode::OK,
        "a recorded session reaches a private route"
    );

    // Signing out forgets the session, so a copy of the cookie is worthless:
    // the signature still verifies, and that is no longer enough.
    let (_, _, cleared) = call("/signout", Some(&first)).await;
    assert_eq!(cleared.as_deref(), Some(""));
    assert_eq!(store.rows.len(), 0);
    assert_eq!(who(&first).await, "nobody");
    assert_eq!(
        call("/private", Some(&first)).await.0,
        StatusCode::SEE_OTHER,
        "a revoked session is sent to sign in"
    );

    // "Sign out everywhere" takes every session of the subject, on any
    // device, and leaves a session with no subject alone.
    let (phone, laptop) = (sign_in().await, sign_in().await);
    let guest = call("/signin-anonymous", None).await.2.unwrap();
    assert_eq!(store.rows.len(), 3);
    assert_eq!(call("/everywhere", Some(&phone)).await.1, "2");
    assert_eq!(who(&phone).await, "nobody");
    assert_eq!(who(&laptop).await, "nobody");
    assert_eq!(who(&guest).await, "recorded");

    // Signing in again replaces the session: the old cookie stops working.
    let (_, _, replaced) = call("/signin", Some(&guest)).await;
    let replaced = replaced.expect("a new cookie");
    assert_eq!(who(&guest).await, "nobody");
    assert_eq!(who(&replaced).await, "recorded");
    assert_eq!(store.rows.len(), 1);

    // An outage is a "no", never a "yes": the cookie is not honoured while
    // the store cannot answer, and is honoured again once it can.
    store.down.store(true, Ordering::Relaxed);
    assert_eq!(who(&replaced).await, "nobody");
    assert_eq!(
        call("/private", Some(&replaced)).await.0,
        StatusCode::SEE_OTHER
    );
    let (_, body, cookie) = call("/signin", None).await;
    assert_eq!(body, "in");
    assert_eq!(
        cookie, None,
        "a session that could not be recorded hands out no cookie"
    );
    store.down.store(false, Ordering::Relaxed);
    assert_eq!(who(&replaced).await, "recorded");

    // A cookie signed before sessions were recorded has no id, cannot be
    // revoked, and is refused.
    auth::configure(policy(None, false));
    let stateless = sign_in().await;
    assert_eq!(who(&stateless).await, "stateless");
    assert!(
        call("/everywhere", Some(&stateless))
            .await
            .1
            .contains("no session store"),
        "revoking without a store is an error, not a silent zero"
    );
    auth::configure(policy(Some(store.clone()), false));
    assert_eq!(who(&stateless).await, "nobody");

    // A sliding session keeps its id and moves its expiry in the store.
    auth::configure(policy(Some(store.clone()), true));
    let (_, body, refreshed) = call("/me", Some(&replaced)).await;
    assert_eq!(body, "recorded");
    let refreshed = refreshed.expect("a sliding session is re-issued");
    assert_eq!(store.rows.len(), 1, "a refresh records no second session");
    assert_eq!(who(&refreshed).await, "recorded");
    assert_eq!(who(&replaced).await, "recorded", "the id did not change");
}
