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
/// first broken rule with a message that names it. Run it from a test. It
/// uses ids and subjects that begin `rahti.conformance` and removes every row
/// it writes.
///
/// The store may be the one other tests sign in through, at the same time.
/// Every row the suite expects to find again expires in the year 2100, so no
/// purge run with the real clock can take it, and the suite's own purge is
/// run at a time in 1970, so it takes no session another test holds.
pub async fn conformance<S: SessionStore>(store: &S) {
    /// 2100-01-01: later than any clock a concurrent purge reads.
    const NOW: u64 = 4_102_444_800;
    /// 1970-01-12: earlier than the expiry of any session a test starts.
    const LONG_AGO: u64 = 1_000_000;
    /// How often an expired row is written and purged before a purge that
    /// counted none is a broken store rather than a row something else took.
    const PURGE_ATTEMPTS: usize = 5;

    fn name(id: &str) -> String {
        format!("rahti.conformance.{id}")
    }
    fn record(id: &str, subject: Option<&str>, expires: u64) -> SessionRecord {
        SessionRecord {
            id: name(id),
            subject: subject.map(name),
            expires,
            created: expires.saturating_sub(60),
        }
    }
    async fn insert<S: SessionStore>(store: &S, id: &str, subject: Option<&str>, expires: u64) {
        if let Err(error) = store.insert(record(id, subject, expires)).await {
            panic!("session store contract: `insert` of session `{id}` failed: {error}");
        }
    }
    async fn live<S: SessionStore>(store: &S, id: &str, now: u64) -> bool {
        match store.is_live(&name(id), now).await {
            Ok(live) => live,
            Err(error) => panic!("session store contract: `is_live` of `{id}` failed: {error}"),
        }
    }
    async fn extend<S: SessionStore>(store: &S, id: &str, expires: u64) {
        if let Err(error) = store.extend(&name(id), expires).await {
            panic!("session store contract: `extend` of `{id}` failed: {error}");
        }
    }
    async fn revoke<S: SessionStore>(store: &S, id: &str) {
        if let Err(error) = store.revoke(&name(id)).await {
            panic!("session store contract: `revoke` of `{id}` failed: {error}");
        }
    }
    async fn revoke_subject<S: SessionStore>(store: &S, subject: &str) -> u64 {
        match store.revoke_subject(&name(subject)).await {
            Ok(gone) => gone,
            Err(error) => {
                panic!("session store contract: `revoke_subject` of `{subject}` failed: {error}")
            }
        }
    }
    async fn purge<S: SessionStore>(store: &S, now: u64) -> u64 {
        match store.purge(now).await {
            Ok(gone) => gone,
            Err(error) => panic!("session store contract: `purge` failed: {error}"),
        }
    }

    // A store that cannot be reached breaks every rule below, at whichever
    // one happens to ask first. Say that once, and say what to do.
    if let Err(error) = store.is_live(&name("reachable"), NOW).await {
        panic!(
            "session store contract: the store cannot be asked anything: {error}. \
             `conformance` needs the store working before its first rule: for a store kept \
             in a database, connect and migrate first, which a test suite does by awaiting \
             its `setup()` on the line before this call"
        );
    }

    // Left over from a run that panicked part way.
    for subject in ["ada", "grace"] {
        revoke_subject(store, subject).await;
    }
    for id in ["a", "b", "c", "anonymous", "expired"] {
        revoke(store, id).await;
    }

    // Liveness: recorded, and before its expiry.
    assert!(
        !live(store, "a", NOW).await,
        "session store contract: `is_live` is true for an id that was never inserted; \
         only a recorded session is live"
    );
    insert(store, "a", Some("ada"), NOW + 60).await;
    assert!(
        live(store, "a", NOW).await,
        "session store contract: `is_live` is false for a session that was just inserted, \
         asked 60 seconds before its expiry; `insert` did not record it, `is_live` did not \
         find it, or something else deleted the `rahti.conformance.a` row"
    );
    assert!(
        live(store, "a", NOW + 59).await,
        "session store contract: `is_live` is false one second before the expiry; a \
         session is live while `now < expires`"
    );
    assert!(
        !live(store, "a", NOW + 60).await,
        "session store contract: `is_live` is true at the expiry itself; a session ends \
         at its expiry (`now < expires`), not after it"
    );

    // Sliding: the expiry moves, and only for a session that is recorded.
    extend(store, "a", NOW + 120).await;
    assert!(
        live(store, "a", NOW + 60).await,
        "session store contract: `extend` did not move the expiry of a recorded session; \
         it is not live at a time before its new expiry"
    );
    extend(store, "missing", NOW + 120).await;
    assert!(
        !live(store, "missing", NOW).await,
        "session store contract: `extend` recorded a session that was never inserted; it \
         moves the expiry of a recorded session and records nothing"
    );

    // Revoking one session leaves the rest of that subject's alone.
    insert(store, "b", Some("ada"), NOW + 60).await;
    insert(store, "c", Some("grace"), NOW + 60).await;
    insert(store, "anonymous", None, NOW + 60).await;
    revoke(store, "a").await;
    assert!(
        !live(store, "a", NOW).await,
        "session store contract: a session is still live after `revoke` of its id"
    );
    assert!(
        live(store, "b", NOW).await,
        "session store contract: `revoke` of one session ended another session of the \
         same subject; it forgets the one id it is given"
    );

    // Revoking a subject takes every session of theirs and nobody else's.
    insert(store, "a", Some("ada"), NOW + 60).await;
    let gone = revoke_subject(store, "ada").await;
    assert!(
        gone == 2,
        "session store contract: `revoke_subject` returned {gone} for a subject with two \
         recorded sessions; it returns how many sessions it forgot"
    );
    assert!(
        !live(store, "a", NOW).await && !live(store, "b", NOW).await,
        "session store contract: a session is still live after `revoke_subject` of its \
         subject; every session of that subject is forgotten"
    );
    assert!(
        live(store, "c", NOW).await,
        "session store contract: `revoke_subject` ended a session of another subject"
    );
    assert!(
        live(store, "anonymous", NOW).await,
        "session store contract: `revoke_subject` ended a session that has no subject; a \
         session with no subject belongs to no subject"
    );

    // Purging reclaims what has expired, counts it, and takes nothing else.
    // A row that expired in 1970 is one a purge elsewhere may delete first, a
    // sign-in in a parallel test for one, so a count of none is only a broken
    // rule once it has happened to every row written.
    let mut counted = 0;
    for _ in 0..PURGE_ATTEMPTS {
        insert(store, "expired", None, LONG_AGO).await;
        counted = purge(store, LONG_AGO).await;
        assert!(
            !live(store, "expired", 0).await,
            "session store contract: a row whose expiry is at `now` is still recorded \
             after `purge(now)`; it deletes every row with `expires <= now`"
        );
        if counted > 0 {
            break;
        }
    }
    assert!(
        counted > 0,
        "session store contract: `purge` returned 0 each of the {PURGE_ATTEMPTS} times an \
         expired row was written and purged; it returns how many rows it deleted"
    );
    assert!(
        live(store, "c", NOW).await && live(store, "anonymous", NOW).await,
        "session store contract: `purge` deleted a session that had not expired; it \
         deletes only rows with `expires <= now`"
    );
    revoke(store, "c").await;
    revoke(store, "anonymous").await;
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

    /// What a sign-in does in a parallel test: reclaim, by the real clock,
    /// every row that has expired. The contract holds whenever that runs.
    #[derive(Debug, Default)]
    struct PurgedByTheClock {
        rows: MemorySessionStore,
        calls: std::sync::atomic::AtomicU64,
    }

    impl PurgedByTheClock {
        async fn sign_in_elsewhere(&self) {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            self.rows.purge(now).await.unwrap();
        }

        /// After every call but each fourth: between an insert and the read
        /// or purge that follows it, as often as that can happen.
        async fn around<T>(&self, call: SessionStoreFuture<'_, T>) -> Result<T, SessionStoreError> {
            let answer = call.await;
            let calls = self
                .calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if !calls.is_multiple_of(4) {
                self.sign_in_elsewhere().await;
            }
            answer
        }
    }

    impl SessionStore for PurgedByTheClock {
        fn insert(&self, session: SessionRecord) -> SessionStoreFuture<'_, ()> {
            Box::pin(self.around(self.rows.insert(session)))
        }
        fn is_live<'a>(&'a self, id: &'a str, now: u64) -> SessionStoreFuture<'a, bool> {
            Box::pin(self.around(self.rows.is_live(id, now)))
        }
        fn extend<'a>(&'a self, id: &'a str, expires: u64) -> SessionStoreFuture<'a, ()> {
            Box::pin(self.around(self.rows.extend(id, expires)))
        }
        fn revoke<'a>(&'a self, id: &'a str) -> SessionStoreFuture<'a, ()> {
            Box::pin(self.around(self.rows.revoke(id)))
        }
        fn revoke_subject<'a>(&'a self, subject: &'a str) -> SessionStoreFuture<'a, u64> {
            Box::pin(self.around(self.rows.revoke_subject(subject)))
        }
        fn purge(&self, now: u64) -> SessionStoreFuture<'_, u64> {
            Box::pin(self.around(self.rows.purge(now)))
        }
    }

    #[tokio::test]
    async fn the_contract_holds_while_another_test_purges_by_the_real_clock() {
        let store = PurgedByTheClock::default();
        conformance(&store).await;
        assert!(store.rows.is_empty());
    }

    /// The contract's own purge is run at a time in 1970, so a session
    /// another test started is still there afterwards.
    #[tokio::test]
    async fn the_contract_leaves_another_tests_session_alone() {
        let store = MemorySessionStore::new();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        store
            .insert(SessionRecord {
                id: "someone-elses".into(),
                subject: Some("ada".into()),
                expires: now + 3600,
                created: now,
            })
            .await
            .unwrap();
        conformance(&store).await;
        assert!(store.is_live("someone-elses", now).await.unwrap());
        assert_eq!(store.len(), 1);
    }

    /// A store that keeps the rows but breaks one rule, so that the panic
    /// each broken rule ends in can be read.
    #[derive(Debug, Default)]
    struct Broken {
        rows: MemorySessionStore,
        rule: &'static str,
    }

    impl SessionStore for Broken {
        fn insert(&self, session: SessionRecord) -> SessionStoreFuture<'_, ()> {
            if self.rule == "insert" {
                return Box::pin(async { Ok(()) });
            }
            self.rows.insert(session)
        }
        fn is_live<'a>(&'a self, id: &'a str, now: u64) -> SessionStoreFuture<'a, bool> {
            if self.rule == "unreachable" {
                return Box::pin(async {
                    Err(SessionStoreError("the database is not connected".into()))
                });
            }
            if self.rule == "expiry" {
                // Live at the expiry itself: `<=` where the contract says `<`.
                return self.rows.is_live(id, now.saturating_sub(1));
            }
            self.rows.is_live(id, now)
        }
        fn extend<'a>(&'a self, id: &'a str, expires: u64) -> SessionStoreFuture<'a, ()> {
            self.rows.extend(id, expires)
        }
        fn revoke<'a>(&'a self, id: &'a str) -> SessionStoreFuture<'a, ()> {
            self.rows.revoke(id)
        }
        fn revoke_subject<'a>(&'a self, subject: &'a str) -> SessionStoreFuture<'a, u64> {
            if self.rule == "subject count" {
                return Box::pin(async move {
                    self.rows.revoke_subject(subject).await?;
                    Ok(0)
                });
            }
            self.rows.revoke_subject(subject)
        }
        fn purge(&self, now: u64) -> SessionStoreFuture<'_, u64> {
            match self.rule {
                "purge count" => Box::pin(async move {
                    self.rows.purge(now).await?;
                    Ok(0)
                }),
                "purge" => Box::pin(async { Ok(1) }),
                _ => self.rows.purge(now),
            }
        }
    }

    async fn broken(rule: &'static str) -> String {
        let store = Broken {
            rule,
            ..Broken::default()
        };
        let panic = tokio::spawn(async move { conformance(&store).await })
            .await
            .expect_err("a broken store fails the contract")
            .into_panic();
        panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
            .expect("the panic carries a message")
    }

    #[tokio::test]
    async fn a_broken_rule_is_named_in_the_failure() {
        for (rule, said) in [
            (
                "insert",
                "`is_live` is false for a session that was just inserted",
            ),
            (
                "unreachable",
                "the store cannot be asked anything: the database is not connected",
            ),
            ("expiry", "`is_live` is true at the expiry itself"),
            (
                "subject count",
                "`revoke_subject` returned 0 for a subject with two",
            ),
            ("purge count", "`purge` returned 0 each of the 5 times"),
            ("purge", "is still recorded after `purge(now)`"),
        ] {
            let message = broken(rule).await;
            assert!(
                message.starts_with("session store contract: ") && message.contains(said),
                "{rule}: {message}"
            );
        }
    }
}
