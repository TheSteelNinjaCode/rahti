//! Where sessions are recorded when they have to be revocable.
//!
//! A signed cookie proves a session was issued; it cannot say the session is
//! still wanted. A [`SessionStore`] is the record that can: the guard asks it
//! about every cookie it is shown, and a session it does not hold is no
//! session, whatever the signature says.
//!
//! Rahti ships [`MemorySessionStore`] for tests and no database adapter: the
//! framework depends on no ORM. `cargo rahti generate session-store` writes a
//! SeaORM adapter into the application, and [`conformance`] proves any adapter
//! keeps this contract. Times are Unix seconds passed in by the caller, so an
//! adapter needs no clock of its own.

use std::{
    collections::HashMap,
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
};

/// The future every [`SessionStore`] operation returns.
pub type SessionStoreFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, SessionStoreError>> + Send + 'a>>;

/// A store could not answer. The message enters diagnostics, so it names what
/// failed and never carries a session id or a connection string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionStoreError(pub String);

impl SessionStoreError {
    pub fn new(message: impl fmt::Display) -> Self {
        Self(message.to_string())
    }
}

impl fmt::Display for SessionStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for SessionStoreError {}

/// A session as a store records it. The payload stays in the cookie: a store
/// holds only what revoking needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRecord {
    /// Random, and the only thing that names this session.
    pub id: String,
    /// Whose session it is, when the application said: what "sign out
    /// everywhere" selects by.
    pub subject: Option<String>,
    /// Unix seconds after which it is no session.
    pub expires: u64,
    /// Unix seconds at which it was started.
    pub created: u64,
}

/// Revocable session storage. Every method is safe to call from several
/// processes at once, and [`conformance`] states the behavior in executable
/// form.
pub trait SessionStore: fmt::Debug + Send + Sync + 'static {
    /// Record a session that was just started.
    fn insert(&self, session: SessionRecord) -> SessionStoreFuture<'_, ()>;

    /// Whether `id` is recorded and `now` is before its expiry.
    fn is_live<'a>(&'a self, id: &'a str, now: u64) -> SessionStoreFuture<'a, bool>;

    /// Move a recorded session's expiry, which a sliding session does on
    /// every request. A session that is not recorded stays unrecorded.
    fn extend<'a>(&'a self, id: &'a str, expires: u64) -> SessionStoreFuture<'a, ()>;

    /// Forget one session.
    fn revoke<'a>(&'a self, id: &'a str) -> SessionStoreFuture<'a, ()>;

    /// Forget every session recorded for `subject`, returning how many went.
    fn revoke_subject<'a>(&'a self, subject: &'a str) -> SessionStoreFuture<'a, u64>;

    /// Delete sessions whose expiry is at or before `now`, returning how many
    /// went. They are already refused; this only reclaims the rows.
    fn purge(&self, now: u64) -> SessionStoreFuture<'_, u64>;
}

/// A shared store is a store, so one value can back the guard and still be
/// read by the code that installed it.
impl<S: SessionStore> SessionStore for Arc<S> {
    fn insert(&self, session: SessionRecord) -> SessionStoreFuture<'_, ()> {
        (**self).insert(session)
    }
    fn is_live<'a>(&'a self, id: &'a str, now: u64) -> SessionStoreFuture<'a, bool> {
        (**self).is_live(id, now)
    }
    fn extend<'a>(&'a self, id: &'a str, expires: u64) -> SessionStoreFuture<'a, ()> {
        (**self).extend(id, expires)
    }
    fn revoke<'a>(&'a self, id: &'a str) -> SessionStoreFuture<'a, ()> {
        (**self).revoke(id)
    }
    fn revoke_subject<'a>(&'a self, subject: &'a str) -> SessionStoreFuture<'a, u64> {
        (**self).revoke_subject(subject)
    }
    fn purge(&self, now: u64) -> SessionStoreFuture<'_, u64> {
        (**self).purge(now)
    }
}

/// An in-process [`SessionStore`]: the reference implementation of the
/// contract and a test double. It forgets everything when the process ends.
#[derive(Debug, Default)]
pub struct MemorySessionStore {
    rows: Mutex<HashMap<String, SessionRecord>>,
}

impl MemorySessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many sessions are recorded, expired ones included.
    pub fn len(&self) -> usize {
        self.with(|rows| rows.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn with<T>(&self, change: impl FnOnce(&mut HashMap<String, SessionRecord>) -> T) -> T {
        change(&mut self.rows.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl SessionStore for MemorySessionStore {
    fn insert(&self, session: SessionRecord) -> SessionStoreFuture<'_, ()> {
        Box::pin(async move {
            self.with(|rows| rows.insert(session.id.clone(), session));
            Ok(())
        })
    }

    fn is_live<'a>(&'a self, id: &'a str, now: u64) -> SessionStoreFuture<'a, bool> {
        Box::pin(
            async move { Ok(self.with(|rows| rows.get(id).is_some_and(|row| now < row.expires))) },
        )
    }

    fn extend<'a>(&'a self, id: &'a str, expires: u64) -> SessionStoreFuture<'a, ()> {
        Box::pin(async move {
            self.with(|rows| {
                if let Some(row) = rows.get_mut(id) {
                    row.expires = expires;
                }
            });
            Ok(())
        })
    }

    fn revoke<'a>(&'a self, id: &'a str) -> SessionStoreFuture<'a, ()> {
        Box::pin(async move {
            self.with(|rows| rows.remove(id));
            Ok(())
        })
    }

    fn revoke_subject<'a>(&'a self, subject: &'a str) -> SessionStoreFuture<'a, u64> {
        Box::pin(async move {
            Ok(self.with(|rows| {
                let before = rows.len();
                rows.retain(|_, row| row.subject.as_deref() != Some(subject));
                (before - rows.len()) as u64
            }))
        })
    }

    fn purge(&self, now: u64) -> SessionStoreFuture<'_, u64> {
        Box::pin(async move {
            Ok(self.with(|rows| {
                let before = rows.len();
                rows.retain(|_, row| now < row.expires);
                (before - rows.len()) as u64
            }))
        })
    }
}

/// Prove that `store` keeps the [`SessionStore`] contract, panicking on the
/// first broken rule. Run it from a test. It uses ids and subjects that begin
/// `rahti.conformance` and removes every row it writes.
pub async fn conformance<S: SessionStore>(store: &S) {
    const NOW: u64 = 1_000_000;
    fn record(id: &str, subject: Option<&str>, expires: u64) -> SessionRecord {
        SessionRecord {
            id: format!("rahti.conformance.{id}"),
            subject: subject.map(|subject| format!("rahti.conformance.{subject}")),
            expires,
            created: NOW,
        }
    }
    async fn live<S: SessionStore>(store: &S, id: &str, now: u64) -> bool {
        store
            .is_live(&format!("rahti.conformance.{id}"), now)
            .await
            .expect("is_live")
    }

    // Left over from a run that panicked part way.
    for subject in ["ada", "grace"] {
        store
            .revoke_subject(&format!("rahti.conformance.{subject}"))
            .await
            .expect("revoke_subject");
    }
    for id in ["a", "b", "c", "anonymous"] {
        store
            .revoke(&format!("rahti.conformance.{id}"))
            .await
            .expect("revoke");
    }

    // Liveness: recorded, and before its expiry.
    assert!(
        !live(store, "a", NOW).await,
        "an unrecorded id is no session"
    );
    store
        .insert(record("a", Some("ada"), NOW + 60))
        .await
        .expect("insert");
    assert!(live(store, "a", NOW).await);
    assert!(live(store, "a", NOW + 59).await);
    assert!(
        !live(store, "a", NOW + 60).await,
        "a session ends at its expiry, not after it"
    );

    // Sliding: the expiry moves, and only for a session that is recorded.
    store
        .extend("rahti.conformance.a", NOW + 120)
        .await
        .expect("extend");
    assert!(live(store, "a", NOW + 60).await);
    store
        .extend("rahti.conformance.missing", NOW + 120)
        .await
        .expect("extend");
    assert!(
        !live(store, "missing", NOW).await,
        "extending records nothing"
    );

    // Revoking one session leaves the rest of that subject's alone.
    store
        .insert(record("b", Some("ada"), NOW + 60))
        .await
        .expect("insert");
    store
        .insert(record("c", Some("grace"), NOW + 60))
        .await
        .expect("insert");
    store
        .insert(record("anonymous", None, NOW + 60))
        .await
        .expect("insert");
    store.revoke("rahti.conformance.a").await.expect("revoke");
    assert!(!live(store, "a", NOW).await);
    assert!(live(store, "b", NOW).await);

    // Revoking a subject takes every session of theirs and nobody else's.
    store
        .insert(record("a", Some("ada"), NOW + 60))
        .await
        .expect("insert");
    let gone = store
        .revoke_subject("rahti.conformance.ada")
        .await
        .expect("revoke_subject");
    assert_eq!(gone, 2);
    assert!(!live(store, "a", NOW).await);
    assert!(!live(store, "b", NOW).await);
    assert!(live(store, "c", NOW).await);
    assert!(
        live(store, "anonymous", NOW).await,
        "a session with no subject belongs to no subject"
    );

    // Purging reclaims what has expired and nothing that has not.
    store
        .extend("rahti.conformance.c", NOW + 10)
        .await
        .expect("extend");
    assert!(store.purge(NOW + 10).await.expect("purge") >= 1);
    assert!(!live(store, "c", NOW).await, "a purged row is gone");
    assert!(live(store, "anonymous", NOW + 10).await);
    store
        .revoke("rahti.conformance.anonymous")
        .await
        .expect("revoke");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_memory_store_keeps_the_contract() {
        let store = MemorySessionStore::new();
        conformance(&store).await;
        assert!(store.is_empty());
    }
}
