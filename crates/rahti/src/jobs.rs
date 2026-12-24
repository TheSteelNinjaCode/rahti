//! Bounded background work, in memory or in a durable store.
//!
//! A [`Jobs`] definition owns the handlers and execution policy. `#[job]`
//! registers typed handlers at link time, and [`Jobs::install`] starts one
//! process-wide queue for them; the function's own `enqueue` reaches that
//! queue. Workers subscribe to Rahti shutdown, stop accepting work, and are
//! capped by the configured shutdown grace period.
//!
//! Without a store, accepted work lives in a bounded channel and is drained on
//! shutdown. With a [`JobStore`], it lives in the store: workers claim it under
//! a renewed lease, so a crash loses nothing and several processes can share
//! one queue. Both paths run one attempt through the same code.

mod store;

pub use store::{
    Claim, ClaimedJob, FailedJob, Inserted, JobCounts, JobStore, JobStoreError, JobStoreFuture,
    MemoryJobStore, NewJob, Terminal, conformance,
};

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fmt,
    future::Future,
    panic::AssertUnwindSafe,
    pin::Pin,
    sync::{
        Arc, Mutex as StdMutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures_util::FutureExt;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use tokio::{
    sync::{Mutex, Notify, mpsc, watch},
    task::JoinSet,
    time::{interval_at, sleep, timeout},
};

pub(crate) use store::now_ms;

/// What a job handler returns.
pub type JobFuture = Pin<Box<dyn Future<Output = Result<(), JobError>> + Send>>;
type Handler = Arc<dyn Fn(Value) -> JobFuture + Send + Sync>;

const DEFAULT_CAPACITY: usize = 1_024;
const DEFAULT_STORED_CAPACITY: usize = 10_000;
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(1);
const DEFAULT_LEASE: Duration = Duration::from_secs(300);
const DEFAULT_KEEP_FAILURES: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The longest a queue waits between removals of old failed rows.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const RECENT_FAILURES: usize = 20;
const DEFAULT_WORKERS: usize = 1;
const DEFAULT_ATTEMPTS: u32 = 3;
const DEFAULT_BACKOFF: Duration = Duration::from_millis(250);
const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
const DEFAULT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_SHUTDOWN_GRACE: Duration = Duration::from_secs(30);
/// How long [`Jobs::install_checked`] waits for [`JobStore::ready`].
const READY_TIMEOUT: Duration = Duration::from_secs(5);
/// A store operation that keeps failing is logged again at most this often.
const REPEAT_FAILURE_LOG: Duration = Duration::from_secs(60);

/// A background-job definition and its execution policy.
pub struct Jobs {
    handlers: BTreeMap<String, (Handler, Overrides)>,
    store: Option<Arc<dyn JobStore>>,
    capacity: Option<usize>,
    workers: usize,
    attempts: u32,
    backoff: Duration,
    max_backoff: Duration,
    attempt_timeout: Duration,
    shutdown_grace: Duration,
    poll_interval: Duration,
    lease: Duration,
    keep_failures: Duration,
    require_store: bool,
}

impl Default for Jobs {
    fn default() -> Self {
        Self::new()
    }
}

impl Jobs {
    pub fn new() -> Self {
        Self {
            handlers: BTreeMap::new(),
            store: None,
            capacity: None,
            workers: DEFAULT_WORKERS,
            attempts: DEFAULT_ATTEMPTS,
            backoff: DEFAULT_BACKOFF,
            max_backoff: DEFAULT_MAX_BACKOFF,
            attempt_timeout: DEFAULT_ATTEMPT_TIMEOUT,
            shutdown_grace: DEFAULT_SHUTDOWN_GRACE,
            poll_interval: DEFAULT_POLL_INTERVAL,
            lease: DEFAULT_LEASE,
            keep_failures: DEFAULT_KEEP_FAILURES,
            require_store: false,
        }
    }

    /// Keep accepted work in `store` instead of in this process's memory.
    pub fn store(mut self, store: impl JobStore) -> Self {
        self.store = Some(Arc::new(store));
        self
    }

    /// Refuse to start, rather than run jobs in memory, when the store is not
    /// ready: [`Jobs::install_checked`] then answers the store's error, which
    /// `initialize_application` returns as a `StartupError`. Only the checked
    /// install can ask, so [`Jobs::install`] refuses this setting.
    pub fn require_store(mut self) -> Self {
        self.require_store = true;
        self
    }

    /// How often idle durable workers look for work another process stored.
    pub fn poll_interval(mut self, interval: Duration) -> Self {
        assert!(
            !interval.is_zero(),
            "rahti: background-job poll interval must be greater than zero"
        );
        self.poll_interval = interval;
        self
    }

    /// How long a durable worker holds a job between renewals. A job whose
    /// worker died runs again once this much time has passed.
    pub fn lease(mut self, lease: Duration) -> Self {
        assert!(
            lease >= Duration::from_secs(1),
            "rahti: background-job lease must be at least one second"
        );
        self.lease = lease;
        self
    }

    /// How long a store keeps a failed or discarded job for inspection before
    /// the queue deletes it: seven days unless set.
    pub fn keep_failures(mut self, keep: Duration) -> Self {
        assert!(
            !keep.is_zero(),
            "rahti: background-job failure retention must be greater than zero"
        );
        self.keep_failures = keep;
        self
    }

    /// The bound on queued work: 1,024 in memory, 10,000 in a store.
    pub fn capacity(mut self, capacity: usize) -> Self {
        assert!(
            capacity > 0,
            "rahti: background-job capacity must be greater than zero"
        );
        self.capacity = Some(capacity);
        self
    }

    pub fn workers(mut self, workers: usize) -> Self {
        assert!(
            workers > 0,
            "rahti: background-job worker count must be greater than zero"
        );
        self.workers = workers;
        self
    }

    pub fn attempts(mut self, attempts: u32) -> Self {
        assert!(
            attempts > 0,
            "rahti: background-job attempts must be greater than zero"
        );
        self.attempts = attempts;
        self
    }

    pub fn backoff(mut self, initial: Duration, maximum: Duration) -> Self {
        assert!(
            !initial.is_zero(),
            "rahti: background-job backoff must be greater than zero"
        );
        assert!(
            maximum >= initial,
            "rahti: maximum background-job backoff must not be shorter than the initial backoff"
        );
        self.backoff = initial;
        self.max_backoff = maximum;
        self
    }

    pub fn attempt_timeout(mut self, timeout: Duration) -> Self {
        assert!(
            !timeout.is_zero(),
            "rahti: background-job attempt timeout must be greater than zero"
        );
        self.attempt_timeout = timeout;
        self
    }

    pub fn shutdown_grace(mut self, grace: Duration) -> Self {
        assert!(
            !grace.is_zero(),
            "rahti: background-job shutdown grace must be greater than zero"
        );
        self.shutdown_grace = grace;
        self
    }

    /// Register a closure under `name`, for this crate's tests: a handler
    /// that captures the counters a test reads.
    #[cfg(test)]
    pub(crate) fn handler<T, F, Fut>(mut self, name: impl Into<String>, handler: F) -> Self
    where
        T: DeserializeOwned + Send + 'static,
        F: Fn(T) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), JobError>> + Send + 'static,
    {
        let erased = Arc::new(move |value: Value| -> JobFuture {
            match serde_json::from_value::<T>(value) {
                Ok(payload) => Box::pin(handler(payload)),
                Err(_) => Box::pin(async move {
                    Err(JobError::discard("payload did not match its handler type"))
                }),
            }
        });
        self.register(name.into(), erased, Overrides::default());
        self
    }

    fn register(&mut self, name: String, handler: Handler, overrides: Overrides) {
        assert!(
            self.handlers
                .insert(name.clone(), (handler, overrides))
                .is_none(),
            "rahti: duplicate background-job handler `{name}`"
        );
    }

    /// Start workers for every `#[job]` linked into this binary and make this
    /// the queue their `enqueue` reaches.
    ///
    /// Call it once from `initialize_application`. A project with no jobs
    /// starts nothing, and a static export starts nothing: rendering a page
    /// must not run side effects. Installing again replaces the queue, which
    /// is what a test binary with one runtime per test needs.
    ///
    /// This never asks a store whether it is ready; with a store, prefer
    /// [`Jobs::install_checked`].
    pub fn install(mut self) -> Option<JobQueue> {
        assert!(
            !self.require_store,
            "rahti: `require_store` is checked by `install_checked().await`, not `install()`"
        );
        if !self.register_linked() {
            return None;
        }
        Some(publish(self.start()))
    }

    /// [`Jobs::install`], after asking the store whether it can hold work.
    ///
    /// A store that is not ready within five seconds (its tables were never
    /// migrated, or its database cannot be reached) does not get durable
    /// workers that would fail every poll. The queue runs in memory instead,
    /// one warning says why, `/ready` reports the store until this process
    /// restarts on a ready one, and [`JobQueue::is_durable`] answers `false`.
    /// After [`Jobs::require_store`] it answers the store's error instead,
    /// and starts nothing. Without a store it is [`Jobs::install`].
    pub async fn install_checked(mut self) -> Result<Option<JobQueue>, JobStoreError> {
        if !self.register_linked() {
            return Ok(None);
        }
        let Some(store) = self.store.clone() else {
            return Ok(Some(publish(self.start())));
        };
        let error = match timeout(READY_TIMEOUT, store.ready()).await {
            Ok(Ok(())) => return Ok(Some(publish(self.start()))),
            Ok(Err(error)) => error,
            Err(_) => JobStoreError::new(format!(
                "it did not answer within {} s",
                READY_TIMEOUT.as_secs()
            )),
        };
        if self.require_store {
            return Err(JobStoreError::new(format!("job store not ready: {error}")));
        }
        record(
            "warn",
            &format!(
                "job store not ready: {error}; background jobs run in memory until the job \
                 migrations are applied and the process restarts"
            ),
            json!({}),
        );
        self.store = None;
        let mut queue = self.start();
        queue.configured_store = Some(store);
        queue.fallback = Some(Arc::from(error.to_string()));
        Ok(Some(publish(queue)))
    }

    /// Add every linked `#[job]`; `false` means there is nothing to start.
    fn register_linked(&mut self) -> bool {
        if crate::static_output().is_some() {
            return false;
        }
        for entry in inventory::iter::<JobEntry> {
            self.register(
                entry.name.to_string(),
                Arc::new(entry.handler),
                Overrides {
                    attempts: entry.attempts,
                    backoff: entry.backoff_ms.map(Duration::from_millis),
                    max_backoff: entry.max_backoff_ms.map(Duration::from_millis),
                    attempt_timeout: entry.timeout_secs.map(Duration::from_secs),
                },
            );
        }
        !self.handlers.is_empty()
    }

    /// Start workers on the current Tokio runtime.
    fn start(self) -> JobQueue {
        self.start_with_shutdown(true)
    }

    pub(crate) fn start_with_shutdown(self, listen_for_shutdown: bool) -> JobQueue {
        assert!(
            !self.handlers.is_empty(),
            "rahti: start background jobs only after registering a handler"
        );
        tokio::runtime::Handle::try_current()
            .expect("rahti: background jobs must start inside a Tokio runtime");

        let defaults = Policy {
            attempts: self.attempts,
            backoff: self.backoff,
            max_backoff: self.max_backoff,
            attempt_timeout: self.attempt_timeout,
        };
        let handlers = Arc::new(
            self.handlers
                .into_iter()
                .map(|(name, (handler, overrides))| {
                    let policy = defaults.with(overrides);
                    (name, Registered { handler, policy })
                })
                .collect::<BTreeMap<_, _>>(),
        );
        let (stop, stop_receiver) = watch::channel(false);
        let state = Arc::new(State::new(stop));
        let shutdown = listen_for_shutdown.then(crate::watch_shutdown);

        let mut workers = JoinSet::new();
        let backend = match self.store {
            None => {
                let capacity = self.capacity.unwrap_or(DEFAULT_CAPACITY);
                let (sender, receiver) = mpsc::channel(capacity);
                let receiver = Arc::new(Mutex::new(receiver));
                for _ in 0..self.workers {
                    workers.spawn(worker(receiver.clone(), handlers.clone(), state.clone()));
                }
                Backend::Memory(sender)
            }
            Some(store) => {
                let durable = Arc::new(Durable {
                    store,
                    streaks: StdMutex::new(HashMap::new()),
                    wake: Notify::new(),
                    capacity: self.capacity.unwrap_or(DEFAULT_STORED_CAPACITY),
                    poll_interval: self.poll_interval,
                    lease: self.lease,
                    leased: StdMutex::new(HashMap::new()),
                    names: handlers.keys().cloned().collect(),
                });
                let process = JobId::new();
                for index in 0..self.workers {
                    workers.spawn(durable_worker(
                        format!("{process}-{index}"),
                        durable.clone(),
                        handlers.clone(),
                        state.clone(),
                    ));
                }
                workers.spawn(sweep_failures(
                    durable.clone(),
                    self.keep_failures,
                    state.clone(),
                ));
                Backend::Durable(durable)
            }
        };
        tokio::spawn(supervise(
            workers,
            self.shutdown_grace,
            state.clone(),
            backend.durable(),
            stop_receiver,
            shutdown,
        ));

        registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(Arc::downgrade(&state));

        let configured_store = backend.durable().map(|durable| durable.store.clone());
        JobQueue {
            backend,
            configured_store,
            fallback: None,
            handlers,
            state,
        }
    }
}

/// Make `queue` the one `enqueue` reaches, stopping the one it replaces.
fn publish(queue: JobQueue) -> JobQueue {
    let previous = installed()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .replace(queue.clone());
    if let Some(previous) = previous {
        previous.state.request_stop();
    }
    queue
}

/// A clonable handle used to submit work and inspect this process's counters.
#[derive(Clone)]
pub struct JobQueue {
    backend: Backend,
    /// The store this queue was given, also when it fell back to memory.
    configured_store: Option<Arc<dyn JobStore>>,
    /// Why a checked install ran this queue in memory instead of its store.
    fallback: Option<Arc<str>>,
    handlers: Arc<BTreeMap<String, Registered>>,
    state: Arc<State>,
}

#[derive(Clone)]
enum Backend {
    Memory(mpsc::Sender<Envelope>),
    Durable(Arc<Durable>),
}

impl Backend {
    fn durable(&self) -> Option<Arc<Durable>> {
        match self {
            Self::Memory(_) => None,
            Self::Durable(durable) => Some(durable.clone()),
        }
    }
}

struct Durable {
    store: Arc<dyn JobStore>,
    /// Failing operations, so a store that stays down is not logged per poll.
    streaks: StdMutex<HashMap<&'static str, FailureStreak>>,
    wake: Notify,
    capacity: usize,
    poll_interval: Duration,
    lease: Duration,
    /// What this process holds, so a grace expiry can hand it back.
    leased: StdMutex<HashMap<String, String>>,
    names: Vec<String>,
}

impl fmt::Debug for JobQueue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("JobQueue")
            .field("handlers", &self.handlers.keys().collect::<Vec<_>>())
            .field("metrics", &self.metrics())
            .finish_non_exhaustive()
    }
}

impl JobQueue {
    pub(crate) fn knows(&self, name: &str) -> bool {
        self.handlers.contains_key(name)
    }

    /// Whether accepted work lives in a store. `false` for a memory queue,
    /// and for one a checked install started in memory because its store
    /// was not ready, so code that writes jobs through the store directly,
    /// such as `enqueue_in`, can tell before it does.
    pub fn is_durable(&self) -> bool {
        matches!(self.backend, Backend::Durable(_))
    }

    /// The store behind this queue, where a schedule keeps its marks.
    pub(crate) fn store(&self) -> Option<Arc<dyn JobStore>> {
        self.backend.durable().map(|durable| durable.store.clone())
    }

    /// What a schedule submits when occurrences may overlap: the job stored
    /// as `name`, accepted now or refused as backpressure, never waited for.
    pub(crate) async fn try_enqueue<T: Serialize>(
        &self,
        name: &str,
        payload: T,
    ) -> Result<JobId, EnqueueError> {
        self.submit_now(self.job(name, payload)?)
            .await?
            .ok_or(EnqueueError::Closed)
    }

    /// What a schedule submits otherwise: the same, unless a queued or
    /// active job already owns `key`, which answers `Ok(None)`. The key is
    /// released only after the job reaches a terminal outcome.
    pub(crate) async fn try_enqueue_unique<T: Serialize>(
        &self,
        key: &str,
        name: &str,
        payload: T,
    ) -> Result<Option<JobId>, EnqueueError> {
        self.submit_now(self.job(name, payload)?.unique(key)).await
    }

    fn job<T: Serialize>(&self, name: &str, payload: T) -> Result<NewJob, EnqueueError> {
        if !self.handlers.contains_key(name) {
            return Err(EnqueueError::UnknownJob(name.to_string()));
        }
        NewJob::new(name, payload).map_err(EnqueueError::Serialize)
    }

    /// Accept a built job, waiting for capacity on a memory queue. A job
    /// with a unique key is never waited for, and one whose key another job
    /// already owns is [`EnqueueError::Duplicate`].
    pub async fn submit(&self, job: NewJob) -> Result<JobId, EnqueueError> {
        self.check(&job)?;
        let Backend::Memory(sender) = &self.backend else {
            return self.submit_now(job).await?.ok_or(EnqueueError::Duplicate);
        };
        if job.unique_key.is_some() {
            return self.submit_now(job).await?.ok_or(EnqueueError::Duplicate);
        }
        let permit = sender
            .clone()
            .reserve_owned()
            .await
            .map_err(|_| EnqueueError::Closed)?;
        let _gate = self
            .state
            .acceptance_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.state.accepting.load(Ordering::Acquire) {
            return Err(EnqueueError::Closed);
        }
        Ok(self.hand_over(permit, job))
    }

    /// Put an accepted job where a worker finds it: in the channel when it is
    /// due, and otherwise with a timer that holds its place in the channel
    /// until it is. The caller holds the acceptance gate.
    fn hand_over(&self, permit: mpsc::OwnedPermit<Envelope>, job: NewJob) -> JobId {
        let id = JobId(job.id.clone());
        let wait = job.run_at_ms.saturating_sub(now_ms());
        let envelope = Envelope::from(job);
        match u64::try_from(wait) {
            Ok(wait) if wait > 0 => {
                self.state.scheduled.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(deliver_when_due(
                    permit,
                    envelope,
                    Duration::from_millis(wait),
                    self.state.clone(),
                ));
            }
            _ => {
                self.state.queued.fetch_add(1, Ordering::Relaxed);
                permit.send(envelope);
            }
        }
        id
    }

    /// Accept a built job or report backpressure. `Ok(None)` means another
    /// job already owns its unique key.
    pub async fn submit_now(&self, job: NewJob) -> Result<Option<JobId>, EnqueueError> {
        self.check(&job)?;
        match &self.backend {
            Backend::Memory(sender) => self.submit_to_memory(sender, job),
            Backend::Durable(durable) => self.submit_to_store(durable, job).await,
        }
    }

    fn check(&self, job: &NewJob) -> Result<(), EnqueueError> {
        if !self.handlers.contains_key(&job.name) {
            return Err(EnqueueError::UnknownJob(job.name.clone()));
        }
        if job.unique_key.as_deref().is_some_and(|key| !valid_key(key)) {
            return Err(EnqueueError::InvalidKey);
        }
        if !self.state.accepting.load(Ordering::Acquire) {
            return Err(EnqueueError::Closed);
        }
        Ok(())
    }

    fn submit_to_memory(
        &self,
        sender: &mpsc::Sender<Envelope>,
        job: NewJob,
    ) -> Result<Option<JobId>, EnqueueError> {
        let _gate = self
            .state
            .acceptance_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.state.accepting.load(Ordering::Acquire) {
            return Err(EnqueueError::Closed);
        }
        if let Some(key) = &job.unique_key {
            let mut keys = self
                .state
                .unique_keys
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !keys.insert(key.clone()) {
                return Ok(None);
            }
        }
        match sender.clone().try_reserve_owned() {
            Ok(permit) => Ok(Some(self.hand_over(permit, job))),
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.state.release_unique_key(job.unique_key.as_deref());
                Err(EnqueueError::Full)
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.state.release_unique_key(job.unique_key.as_deref());
                Err(EnqueueError::Closed)
            }
        }
    }

    async fn submit_to_store(
        &self,
        durable: &Durable,
        job: NewJob,
    ) -> Result<Option<JobId>, EnqueueError> {
        let counts = durable.store.counts().await.map_err(EnqueueError::Store)?;
        if counts.pending + counts.running >= durable.capacity as u64 {
            return Err(EnqueueError::Full);
        }
        let id = JobId(job.id.clone());
        match durable
            .store
            .insert(job)
            .await
            .map_err(EnqueueError::Store)?
        {
            Inserted::Accepted => {
                durable.wake.notify_one();
                Ok(Some(id))
            }
            Inserted::Duplicate => Ok(None),
        }
    }

    pub fn metrics(&self) -> JobMetrics {
        self.state.metrics()
    }

    /// What this queue is doing, for diagnostics. Payloads never appear here.
    pub async fn status(&self) -> JobStatus {
        let (stored, recent_failures, store_error) = match self.backend.durable() {
            None => (
                None,
                self.state.failures(),
                self.fallback.as_deref().map(|reason| {
                    format!("job store not ready at startup: {reason}; jobs run in memory")
                }),
            ),
            Some(durable) => {
                let limit = RECENT_FAILURES as u32;
                match (
                    durable.store.counts().await,
                    durable.store.failures(limit).await,
                ) {
                    (Ok(counts), Ok(failures)) => (Some(counts), failures, None),
                    (Err(error), _) | (_, Err(error)) => {
                        (None, Vec::new(), Some(error.to_string()))
                    }
                }
            }
        };
        JobStatus {
            durable: self.backend.durable().is_some(),
            handlers: self.handlers.keys().cloned().collect(),
            metrics: self.metrics(),
            stored,
            recent_failures,
            store_error,
        }
    }

    /// Stop accepting work and wait for queued and active jobs to finish.
    pub async fn shutdown(&self) {
        self.state.request_stop();
        self.state.finished().await;
    }
}

/// What [`JobQueue::status`] reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatus {
    pub durable: bool,
    pub handlers: Vec<String>,
    pub metrics: JobMetrics,
    /// Rows by state, when a store holds the work.
    pub stored: Option<JobCounts>,
    /// The newest jobs that ended without succeeding.
    pub recent_failures: Vec<FailedJob>,
    pub store_error: Option<String>,
}

/// One `#[job]`, submitted at link time and started by [`Jobs::install`].
#[doc(hidden)]
pub struct JobEntry {
    pub name: &'static str,
    pub source: &'static str,
    pub attempts: Option<u32>,
    pub timeout_secs: Option<u64>,
    pub backoff_ms: Option<u64>,
    pub max_backoff_ms: Option<u64>,
    pub handler: fn(Value) -> JobFuture,
}

inventory::collect!(JobEntry);

fn installed() -> &'static StdMutex<Option<JobQueue>> {
    static INSTALLED: OnceLock<StdMutex<Option<JobQueue>>> = OnceLock::new();
    INSTALLED.get_or_init(|| StdMutex::new(None))
}

/// The queue [`Jobs::install`] started.
pub fn queue() -> Result<JobQueue, EnqueueError> {
    installed()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .ok_or(EnqueueError::NotStarted)
}

/// The installed queue's status, when one is running.
pub async fn status() -> Option<JobStatus> {
    match queue() {
        Ok(queue) => Some(queue.status().await),
        Err(_) => None,
    }
}

/// The installed queue's store as a `/ready` check, when it was given one.
/// A queue that fell back to memory stays not ready after its store
/// recovers: this process still runs jobs in memory until it restarts.
pub(crate) fn store_readiness() -> Option<impl Future<Output = Result<(), String>> + Send + 'static>
{
    let queue = queue().ok()?;
    let store = queue.configured_store.clone()?;
    let fallback = queue.fallback.is_some();
    Some(async move {
        store
            .ready()
            .await
            .map_err(|error| format!("job store not ready: {error}"))?;
        if fallback {
            return Err(
                "the job store is ready now, but this process started before it was \
                        and runs jobs in memory; restart it"
                    .to_string(),
            );
        }
        Ok(())
    })
}

/// What a `#[job]` function may return. Anything that is not success is a
/// retry, unless it is a [`JobError::discard`].
#[diagnostic::on_unimplemented(
    message = "a `#[job]` cannot return `{Self}`",
    label = "return `()`, `rahti::Result<()>` or `Result<(), JobError>`",
    note = "a job has nobody to hand a value to: store what it produced, and return `Ok(())`",
    note = "run: cargo rahti explain RAHTI_JOB_RETURN"
)]
pub trait IntoJobResult {
    fn into_job_result(self) -> Result<(), JobError>;
}

impl IntoJobResult for () {
    fn into_job_result(self) -> Result<(), JobError> {
        Ok(())
    }
}

impl IntoJobResult for Result<(), JobError> {
    fn into_job_result(self) -> Result<(), JobError> {
        self
    }
}

impl IntoJobResult for crate::Result<()> {
    fn into_job_result(self) -> Result<(), JobError> {
        self.map_err(|error| JobError::retry(error.into_message()))
    }
}

/// The argument object a `#[job]` stored, or a refusal. A payload that no
/// longer matches its function can never succeed, so it is never retried.
#[doc(hidden)]
pub fn arguments(payload: Value, job: &str) -> Result<Map<String, Value>, JobError> {
    match payload {
        Value::Object(arguments) => Ok(arguments),
        _ => Err(JobError::discard(format!(
            "job `{job}` expected an object of named arguments"
        ))),
    }
}

/// A type a `#[job]` parameter can have: anything Serde writes into the
/// stored payload and reads back from it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a `#[job]` argument",
    label = "add `#[derive(serde::Serialize, serde::Deserialize)]` to `{Self}`",
    note = "a job's arguments are stored as JSON and read back when it runs, so each type is owned and implements `serde::Serialize` and `serde::Deserialize`",
    note = "pass an id and load the record in the job: a payload is not encrypted and outlives the request",
    note = "run: cargo rahti explain RAHTI_JOB_ARGUMENT"
)]
pub trait JobArgument: DeserializeOwned + serde::Serialize {}
impl<T: DeserializeOwned + serde::Serialize> JobArgument for T {}

/// One parameter of a `#[job]`, read by its own name. An absent key reads as
/// `null`, so an added `Option` parameter accepts jobs stored before it.
#[doc(hidden)]
pub fn argument<T: JobArgument>(
    arguments: &Map<String, Value>,
    job: &str,
    name: &str,
) -> Result<T, JobError> {
    let value = arguments.get(name).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value).map_err(|_| {
        JobError::discard(format!(
            "job `{job}` could not read its `{name}` argument from the stored payload"
        ))
    })
}

/// Ask every queue started in this process to drain and wait for its grace
/// period. Hosts call this after their HTTP server has stopped gracefully.
pub async fn finish_shutdown() {
    crate::schedule::finish_shutdown().await;
    let states = {
        let mut registered = registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let states = registered
            .iter()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>();
        registered.retain(|state| state.strong_count() > 0);
        states
    };
    for state in &states {
        state.request_stop();
    }
    futures_util::future::join_all(states.iter().map(|state| state.finished())).await;
    // Request records are written by a background thread: the last ones
    // served must reach stderr before the host lets the process end.
    crate::observability::flush();
    // Last, because tooling reads the announcement going as "stopped".
    crate::dev::retire();
}

fn registry() -> &'static StdMutex<Vec<Weak<State>>> {
    static REGISTRY: OnceLock<StdMutex<Vec<Weak<State>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| StdMutex::new(Vec::new()))
}

#[derive(Clone)]
struct Envelope {
    id: JobId,
    name: String,
    payload: Value,
    origin_request_id: Option<String>,
    unique_key: Option<String>,
}

impl From<NewJob> for Envelope {
    fn from(job: NewJob) -> Self {
        Self {
            id: JobId(job.id),
            name: job.name,
            payload: job.payload,
            origin_request_id: job.origin_request_id,
            unique_key: job.unique_key,
        }
    }
}

/// How one job runs: the queue's defaults under its `#[job]` overrides.
#[derive(Clone, Copy)]
struct Policy {
    attempts: u32,
    backoff: Duration,
    max_backoff: Duration,
    attempt_timeout: Duration,
}

impl Policy {
    fn with(self, overrides: Overrides) -> Self {
        let backoff = overrides.backoff.unwrap_or(self.backoff);
        Self {
            attempts: overrides.attempts.unwrap_or(self.attempts),
            backoff,
            max_backoff: overrides
                .max_backoff
                .unwrap_or(self.max_backoff)
                .max(backoff),
            attempt_timeout: overrides.attempt_timeout.unwrap_or(self.attempt_timeout),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Overrides {
    attempts: Option<u32>,
    backoff: Option<Duration>,
    max_backoff: Option<Duration>,
    attempt_timeout: Option<Duration>,
}

struct Registered {
    handler: Handler,
    policy: Policy,
}

struct State {
    acceptance_gate: StdMutex<()>,
    unique_keys: StdMutex<HashSet<String>>,
    failures: StdMutex<VecDeque<FailedJob>>,
    accepting: AtomicBool,
    stopping: AtomicBool,
    done: AtomicBool,
    done_notify: Notify,
    stop: watch::Sender<bool>,
    queued: AtomicU64,
    /// Memory jobs a timer holds until they are due.
    scheduled: AtomicU64,
    scheduled_notify: Notify,
    active: AtomicU64,
    succeeded: AtomicU64,
    failed: AtomicU64,
    retried: AtomicU64,
    timed_out: AtomicU64,
    panicked: AtomicU64,
    abandoned: AtomicU64,
}

impl State {
    fn new(stop: watch::Sender<bool>) -> Self {
        Self {
            acceptance_gate: StdMutex::new(()),
            unique_keys: StdMutex::new(HashSet::new()),
            failures: StdMutex::new(VecDeque::new()),
            accepting: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            done: AtomicBool::new(false),
            done_notify: Notify::new(),
            stop,
            queued: AtomicU64::new(0),
            scheduled: AtomicU64::new(0),
            scheduled_notify: Notify::new(),
            active: AtomicU64::new(0),
            succeeded: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            retried: AtomicU64::new(0),
            timed_out: AtomicU64::new(0),
            panicked: AtomicU64::new(0),
            abandoned: AtomicU64::new(0),
        }
    }

    fn request_stop(&self) {
        let _gate = self
            .acceptance_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.accepting.store(false, Ordering::Release);
        if !self.stopping.swap(true, Ordering::AcqRel) {
            let _ = self.stop.send(true);
        }
    }

    async fn finished(&self) {
        loop {
            let notified = self.done_notify.notified();
            if self.done.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }

    fn metrics(&self) -> JobMetrics {
        JobMetrics {
            queued: self.queued.load(Ordering::Relaxed),
            scheduled: self.scheduled.load(Ordering::Relaxed),
            active: self.active.load(Ordering::Relaxed),
            succeeded: self.succeeded.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
            retried: self.retried.load(Ordering::Relaxed),
            timed_out: self.timed_out.load(Ordering::Relaxed),
            panicked: self.panicked.load(Ordering::Relaxed),
            abandoned: self.abandoned.load(Ordering::Relaxed),
        }
    }

    /// Keep a memory job's failure for diagnostics; a store keeps its own.
    fn remember_failure(&self, failure: FailedJob) {
        let mut failures = self
            .failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        failures.push_front(failure);
        failures.truncate(RECENT_FAILURES);
    }

    fn failures(&self) -> Vec<FailedJob> {
        self.failures
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    fn release_key(&self, envelope: &Envelope) {
        self.release_unique_key(envelope.unique_key.as_deref());
    }

    fn release_unique_key(&self, key: Option<&str>) {
        if let Some(key) = key {
            self.unique_keys
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(key);
        }
    }
}

async fn supervise(
    mut workers: JoinSet<()>,
    grace: Duration,
    state: Arc<State>,
    durable: Option<Arc<Durable>>,
    mut stop: watch::Receiver<bool>,
    shutdown: Option<crate::Shutdown>,
) {
    if let Some(shutdown) = shutdown {
        tokio::select! {
            _ = shutdown.fired() => state.request_stop(),
            _ = stop.changed() => state.request_stop(),
        }
    } else {
        let _ = stop.changed().await;
        state.request_stop();
    }

    let drained = timeout(grace, async {
        while workers.join_next().await.is_some() {}
    })
    .await
    .is_ok();

    if !drained {
        let abandoned =
            state.queued.swap(0, Ordering::Relaxed) + state.active.load(Ordering::Relaxed);
        state.abandoned.fetch_add(abandoned, Ordering::Relaxed);
        workers.abort_all();
        while workers.join_next().await.is_some() {}
        if let Some(durable) = durable {
            release_leased(&durable).await;
        }
        record(
            "error",
            "background-job shutdown grace expired",
            json!({ "abandoned": abandoned, "graceMs": grace.as_secs_f64() * 1000.0 }),
        );
    }
    // Every timer wakes on the stop and lets go of its job, so the counters
    // are final before anyone is told the queue has finished.
    loop {
        let notified = state.scheduled_notify.notified();
        if state.scheduled.load(Ordering::Acquire) == 0 {
            break;
        }
        notified.await;
    }
    state.done.store(true, Ordering::Release);
    state.done_notify.notify_waiters();
}

/// Hold a memory job until it is due, then put it in the channel through the
/// place reserved for it when it was accepted. A queue that stops first drops
/// the job: running it early would be the wrong time, and memory keeps
/// nothing for the next start.
async fn deliver_when_due(
    permit: mpsc::OwnedPermit<Envelope>,
    envelope: Envelope,
    wait: Duration,
    state: Arc<State>,
) {
    let mut stop = state.stop.subscribe();
    tokio::select! {
        _ = sleep(wait) => {}
        _ = stop.wait_for(|stopping| *stopping) => {}
    }
    let delivered = {
        let _gate = state
            .acceptance_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let accepting = state.accepting.load(Ordering::Acquire);
        if accepting {
            state.queued.fetch_add(1, Ordering::Relaxed);
            permit.send(envelope.clone());
        }
        accepting
    };
    if !delivered {
        state.abandoned.fetch_add(1, Ordering::Relaxed);
        state.release_key(&envelope);
        record_job(
            "warn",
            "scheduled background job dropped at shutdown; only a job store keeps one \
             across a restart",
            &envelope,
            0,
            Duration::ZERO,
        );
    }
    state.scheduled.fetch_sub(1, Ordering::Release);
    state.scheduled_notify.notify_waiters();
}

/// Hand back what aborted workers held, so the next start runs it again
/// without spending an attempt. A lease expiry would recover it anyway.
async fn release_leased(durable: &Durable) {
    let leased = std::mem::take(
        &mut *durable
            .leased
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
    );
    for (id, owner) in leased {
        settle(durable, durable.store.release(&id, &owner), "release").await;
    }
}

impl Durable {
    /// Log a failed operation the first time, then at most once a minute
    /// while it keeps failing, with how many failures went unlogged.
    fn store_failed(&self, operation: &'static str, error: &JobStoreError) {
        let report = self
            .streaks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(operation)
            .or_default()
            .failed(Instant::now());
        match report {
            Some(Report::First) => record(
                "error",
                &format!(
                    "background-job store {operation} failed: {error}; repeats are logged at \
                     most once a minute until it succeeds"
                ),
                json!({ "operation": operation }),
            ),
            Some(Report::Repeat { unlogged }) => record(
                "error",
                &format!("background-job store {operation} still failing: {error}"),
                json!({ "operation": operation, "unloggedFailures": unlogged }),
            ),
            None => {}
        }
    }

    /// Log once that a failing operation works again.
    fn store_succeeded(&self, operation: &'static str) {
        let recovered = self
            .streaks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(operation)
            .is_some_and(FailureStreak::recovered);
        if recovered {
            record(
                "info",
                &format!("background-job store {operation} recovered"),
                json!({ "operation": operation }),
            );
        }
    }
}

/// What to log for one more failure of an operation.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Report {
    First,
    /// Still failing, after `unlogged` failures nobody was told about.
    Repeat {
        unlogged: u64,
    },
}

/// One operation's run of failures, logged first and then rarely.
#[derive(Debug, Default)]
pub(crate) struct FailureStreak {
    logged_at: Option<Instant>,
    unlogged: u64,
}

impl FailureStreak {
    /// What to log for a failure at `now`; `None` means stay quiet.
    pub(crate) fn failed(&mut self, now: Instant) -> Option<Report> {
        match self.logged_at {
            None => {
                self.logged_at = Some(now);
                Some(Report::First)
            }
            Some(at) if now.saturating_duration_since(at) >= REPEAT_FAILURE_LOG => {
                self.logged_at = Some(now);
                Some(Report::Repeat {
                    unlogged: std::mem::take(&mut self.unlogged),
                })
            }
            Some(_) => {
                self.unlogged += 1;
                None
            }
        }
    }

    /// End the streak; `true` when there was one to end.
    pub(crate) fn recovered(&mut self) -> bool {
        let failing = self.logged_at.is_some();
        *self = Self::default();
        failing
    }
}

async fn worker(
    receiver: Arc<Mutex<mpsc::Receiver<Envelope>>>,
    handlers: Arc<BTreeMap<String, Registered>>,
    state: Arc<State>,
) {
    let mut stop = state.stop.subscribe();
    loop {
        let envelope = {
            let mut receiver = receiver.lock().await;
            if state.stopping.load(Ordering::Acquire) && receiver.is_empty() {
                return;
            }
            tokio::select! {
                envelope = receiver.recv() => envelope,
                _ = stop.changed() => continue,
            }
        };
        let Some(envelope) = envelope else { return };
        state.queued.fetch_sub(1, Ordering::Relaxed);
        let _active = ActiveJob::start(&state, &envelope);
        run(envelope, &handlers, &state).await;
    }
}

/// Claim and run stored jobs until shutdown. Stored work stays stored, so
/// stopping means finishing what this worker holds and claiming nothing more.
async fn durable_worker(
    owner: String,
    durable: Arc<Durable>,
    handlers: Arc<BTreeMap<String, Registered>>,
    state: Arc<State>,
) {
    let mut stop = state.stop.subscribe();
    let lease = i64::try_from(durable.lease.as_millis()).unwrap_or(i64::MAX);
    loop {
        if state.stopping.load(Ordering::Acquire) {
            return;
        }
        let now = now_ms();
        let claim = Claim {
            owner: &owner,
            names: &durable.names,
            now_ms: now,
            lease_until_ms: now.saturating_add(lease),
        };
        match durable.store.claim(claim).await {
            Ok(Some(job)) => {
                durable.store_succeeded("claim");
                run_stored(job, &owner, &durable, &handlers, &state).await;
            }
            Ok(None) => {
                durable.store_succeeded("claim");
                tokio::select! {
                    _ = durable.wake.notified() => {}
                    _ = sleep(durable.poll_interval) => {}
                    _ = stop.changed() => {}
                }
            }
            Err(error) => {
                durable.store_failed("claim", &error);
                tokio::select! {
                    _ = sleep(durable.poll_interval) => {}
                    _ = stop.changed() => {}
                }
            }
        }
    }
}

/// Delete failed and discarded rows older than `keep`, when the queue starts
/// and then on a timer. Every process on the store does this; a purge that
/// finds nothing is one indexed delete.
async fn sweep_failures(durable: Arc<Durable>, keep: Duration, state: Arc<State>) {
    let mut stop = state.stop.subscribe();
    let keep_ms = i64::try_from(keep.as_millis()).unwrap_or(i64::MAX);
    let every = keep.min(SWEEP_INTERVAL);
    loop {
        if state.stopping.load(Ordering::Acquire) {
            return;
        }
        match durable.store.purge(now_ms().saturating_sub(keep_ms)).await {
            Ok(removed) => {
                durable.store_succeeded("purge");
                if removed > 0 {
                    record(
                        "info",
                        "old failed background jobs removed",
                        json!({ "removed": removed }),
                    );
                }
            }
            Err(error) => durable.store_failed("purge", &error),
        }
        tokio::select! {
            _ = sleep(every) => {}
            _ = stop.changed() => {}
        }
    }
}

struct ActiveJob<'a> {
    state: &'a State,
    unique_key: Option<String>,
}

impl<'a> ActiveJob<'a> {
    fn start(state: &'a State, envelope: &Envelope) -> Self {
        state.active.fetch_add(1, Ordering::Relaxed);
        Self {
            state,
            unique_key: envelope.unique_key.clone(),
        }
    }
}

impl Drop for ActiveJob<'_> {
    fn drop(&mut self) {
        self.state.active.fetch_sub(1, Ordering::Relaxed);
        self.state.release_unique_key(self.unique_key.as_deref());
    }
}

/// One attempt, the only place a handler is called: its context, its timeout,
/// and panic containment are the same in memory and in a store.
async fn attempt_once(
    envelope: &Envelope,
    attempt: u32,
    registered: &Registered,
    state: &State,
) -> Result<(), Failure> {
    let context = JobContext {
        id: envelope.id.clone(),
        name: envelope.name.clone(),
        attempt,
        last_attempt: attempt >= registered.policy.attempts,
        origin_request_id: envelope.origin_request_id.clone(),
    };
    let future = CURRENT_JOB.scope(context, async {
        (registered.handler)(envelope.payload.clone()).await
    });
    #[cfg(debug_assertions)]
    let future = crate::database_metrics::track(&envelope.name, "job", future);
    let result = timeout(
        registered.policy.attempt_timeout,
        AssertUnwindSafe(future).catch_unwind(),
    )
    .await;
    match result {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(Ok(Err(error))) => Err(Failure::Handler(error)),
        Ok(Err(panic)) => {
            state.panicked.fetch_add(1, Ordering::Relaxed);
            Err(Failure::Panic(panic_message(panic)))
        }
        Err(_) => {
            state.timed_out.fetch_add(1, Ordering::Relaxed);
            Err(Failure::Timeout)
        }
    }
}

fn job_succeeded(state: &State, envelope: &Envelope, attempt: u32, elapsed: Duration) {
    state.succeeded.fetch_add(1, Ordering::Relaxed);
    record_job(
        "info",
        "background job completed",
        envelope,
        attempt,
        elapsed,
    );
}

fn job_retrying(
    state: &State,
    envelope: &Envelope,
    attempt: u32,
    failure: &Failure,
    elapsed: Duration,
) {
    state.retried.fetch_add(1, Ordering::Relaxed);
    record_job(
        "warn",
        &format!("background job attempt failed; retrying: {failure}"),
        envelope,
        attempt,
        elapsed,
    );
}

fn job_failed(
    state: &State,
    envelope: &Envelope,
    attempt: u32,
    failure: &Failure,
    elapsed: Duration,
) -> FailedJob {
    state.failed.fetch_add(1, Ordering::Relaxed);
    record_job(
        "error",
        &format!("background job failed: {failure}"),
        envelope,
        attempt,
        elapsed,
    );
    FailedJob {
        id: envelope.id.to_string(),
        name: envelope.name.clone(),
        outcome: failure.terminal(),
        attempt,
        error: failure.to_string(),
        at_ms: now_ms(),
    }
}

async fn run(envelope: Envelope, handlers: &BTreeMap<String, Registered>, state: &State) {
    let registered = handlers.get(&envelope.name).expect("registered handler");
    let policy = registered.policy;
    for attempt in 1..=policy.attempts {
        let started = Instant::now();
        let failure = match attempt_once(&envelope, attempt, registered, state).await {
            Ok(()) => {
                job_succeeded(state, &envelope, attempt, started.elapsed());
                return;
            }
            Err(failure) => failure,
        };

        if failure.retryable() && attempt < policy.attempts {
            job_retrying(state, &envelope, attempt, &failure, started.elapsed());
            sleep(backoff(&policy, attempt)).await;
        } else {
            let failed = job_failed(state, &envelope, attempt, &failure, started.elapsed());
            state.remember_failure(failed);
            return;
        }
    }
}

/// One attempt of a stored job under a renewed lease, then settle the row. A
/// failed settle is logged and left to the lease: the job runs again, which
/// every retryable handler already has to tolerate.
async fn run_stored(
    job: ClaimedJob,
    owner: &str,
    durable: &Durable,
    handlers: &BTreeMap<String, Registered>,
    state: &State,
) {
    let attempt = job.attempt;
    let envelope = Envelope {
        id: JobId(job.id),
        name: job.name,
        payload: job.payload,
        origin_request_id: job.origin_request_id,
        unique_key: None,
    };
    let id = envelope.id.as_str();
    let registered = handlers.get(&envelope.name).expect("claimed by name");
    let policy = registered.policy;

    // The attempts ran out while a worker died holding the last one.
    if attempt > policy.attempts {
        let failed = job_failed(
            state,
            &envelope,
            attempt - 1,
            &Failure::Abandoned,
            Duration::ZERO,
        );
        settle(
            durable,
            durable
                .store
                .finish(id, owner, failed.outcome, &failed.error, failed.at_ms),
            "finish",
        )
        .await;
        return;
    }

    durable
        .leased
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id.to_string(), owner.to_string());
    let _active = ActiveJob::start(state, &envelope);
    let started = Instant::now();
    let renew_every = durable.lease / 3;
    let lease = i64::try_from(durable.lease.as_millis()).unwrap_or(i64::MAX);
    let mut renewal = interval_at(tokio::time::Instant::now() + renew_every, renew_every);
    let result = {
        let running = attempt_once(&envelope, attempt, registered, state);
        tokio::pin!(running);
        loop {
            tokio::select! {
                result = &mut running => break Some(result),
                _ = renewal.tick() => {
                    let until = now_ms().saturating_add(lease);
                    match durable.store.renew(id, owner, until).await {
                        Ok(true) => durable.store_succeeded("renew"),
                        // Another worker owns it now, so its outcome is theirs.
                        Ok(false) => break None,
                        Err(error) => durable.store_failed("renew", &error),
                    }
                }
            }
        }
    };
    durable
        .leased
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(id);

    let Some(result) = result else {
        record_job(
            "warn",
            "background job lost its lease; another worker owns it",
            &envelope,
            attempt,
            started.elapsed(),
        );
        return;
    };
    match result {
        Ok(()) => {
            job_succeeded(state, &envelope, attempt, started.elapsed());
            settle(durable, durable.store.complete(id, owner), "complete").await;
        }
        Err(failure) if failure.retryable() && attempt < policy.attempts => {
            job_retrying(state, &envelope, attempt, &failure, started.elapsed());
            let delay = i64::try_from(backoff(&policy, attempt).as_millis()).unwrap_or(i64::MAX);
            let due = now_ms().saturating_add(delay);
            let error = failure.to_string();
            settle(
                durable,
                durable.store.reschedule(id, owner, due, &error),
                "reschedule",
            )
            .await;
        }
        Err(failure) => {
            let failed = job_failed(state, &envelope, attempt, &failure, started.elapsed());
            settle(
                durable,
                durable
                    .store
                    .finish(id, owner, failed.outcome, &failed.error, failed.at_ms),
                "finish",
            )
            .await;
        }
    }
}

async fn settle(durable: &Durable, future: JobStoreFuture<'_, ()>, operation: &'static str) {
    match future.await {
        Ok(()) => durable.store_succeeded(operation),
        Err(error) => durable.store_failed(operation, &error),
    }
}

fn backoff(policy: &Policy, failed_attempt: u32) -> Duration {
    let multiplier = 1_u32
        .checked_shl(failed_attempt.saturating_sub(1))
        .unwrap_or(u32::MAX);
    policy
        .backoff
        .saturating_mul(multiplier)
        .min(policy.max_backoff)
}

fn record_job(level: &str, message: &str, envelope: &Envelope, attempt: u32, elapsed: Duration) {
    record(
        level,
        message,
        json!({
            "jobId": envelope.id.as_str(),
            "job": envelope.name,
            "attempt": attempt,
            "durationMs": elapsed.as_secs_f64() * 1000.0,
            "originRequestId": envelope.origin_request_id,
        }),
    );
}

fn record(level: &str, message: &str, fields: Value) {
    #[cfg(test)]
    tests::RECORDED.with_borrow_mut(|recorded| {
        recorded.push((level.to_string(), message.to_string()));
    });
    crate::observability::record_with(level, "jobs", message, fields);
    if crate::dev::enabled() {
        crate::dev::record_server(level, "jobs", message);
    }
}

enum Failure {
    Handler(JobError),
    Timeout,
    Panic(String),
    Abandoned,
}

impl Failure {
    fn retryable(&self) -> bool {
        !matches!(self, Self::Handler(error) if !error.retryable)
    }

    fn terminal(&self) -> Terminal {
        if self.retryable() {
            Terminal::Failed
        } else {
            Terminal::Discarded
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Handler(error) => error.fmt(formatter),
            Self::Timeout => formatter.write_str("attempt timed out"),
            Self::Panic(message) => write!(formatter, "handler panicked: {message}"),
            Self::Abandoned => {
                formatter.write_str("attempts used up: a worker stopped during the last attempt")
            }
        }
    }
}

fn panic_message(value: Box<dyn std::any::Any + Send>) -> String {
    value
        .downcast_ref::<&str>()
        .map(|message| (*message).to_string())
        .or_else(|| value.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic payload".to_string())
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 128 && !key.bytes().any(|byte| byte == 0)
}

/// Stable identity for one enqueued job.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct JobId(String);

impl JobId {
    fn new() -> Self {
        let mut bytes = [0_u8; 16];
        if getrandom::fill(&mut bytes).is_ok() {
            return Self(bytes.iter().map(|byte| format!("{byte:02x}")).collect());
        }
        static FALLBACK: AtomicU64 = AtomicU64::new(0);
        let sequence = FALLBACK.fetch_add(1, Ordering::Relaxed);
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        Self(format!("{millis:x}-{sequence:x}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Context visible while a handler is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobContext {
    pub id: JobId,
    pub name: String,
    pub attempt: u32,
    /// Whether an error now fails the job, whatever kind it is.
    pub last_attempt: bool,
    pub origin_request_id: Option<String>,
}

tokio::task_local! {
    static CURRENT_JOB: JobContext;
}

pub fn context() -> Option<JobContext> {
    CURRENT_JOB.try_with(Clone::clone).ok()
}

/// A handler failure. Retryable failures use the queue's retry policy;
/// discarded failures stop immediately.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobError {
    message: String,
    retryable: bool,
}

impl JobError {
    pub fn retry(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
        }
    }

    pub fn discard(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
        }
    }

    pub fn is_retryable(&self) -> bool {
        self.retryable
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for JobError {}

#[derive(Debug)]
pub enum EnqueueError {
    UnknownJob(String),
    Full,
    Closed,
    InvalidKey,
    /// [`Queue::submit`] was handed a job whose unique key another job owns.
    Duplicate,
    Serialize(serde_json::Error),
    Store(JobStoreError),
    NotStarted,
}

impl fmt::Display for EnqueueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownJob(name) => write!(formatter, "unknown background job `{name}`"),
            Self::Full => formatter.write_str("background-job queue is full"),
            Self::Closed => formatter.write_str("background-job queue is shutting down"),
            Self::InvalidKey => formatter.write_str("background-job unique key is invalid"),
            Self::Duplicate => {
                formatter.write_str("another background job already owns this unique key")
            }
            Self::Serialize(error) => write!(
                formatter,
                "background-job payload could not be serialized: {error}"
            ),
            Self::Store(error) => write!(formatter, "background-job store failed: {error}"),
            Self::NotStarted => formatter.write_str(
                "no background-job queue is running: call \
                 `rahti::jobs::Jobs::new().install()` in `initialize_application`",
            ),
        }
    }
}

impl std::error::Error for EnqueueError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Serialize(error) => Some(error),
            Self::Store(error) => Some(error),
            _ => None,
        }
    }
}

/// Fixed-cardinality, process-local queue counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobMetrics {
    pub queued: u64,
    /// Memory jobs waiting for their time. A store counts its own as pending.
    pub scheduled: u64,
    pub active: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub retried: u64,
    pub timed_out: u64,
    pub panicked: u64,
    pub abandoned: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use std::sync::atomic::AtomicUsize;
    use tokio::sync::Semaphore;

    #[derive(Serialize, Deserialize)]
    struct Payload {
        value: usize,
    }

    /// Hand `payload` to the handler registered as `name`, waiting for
    /// capacity on a memory queue as a `#[job]`'s `enqueue` does.
    async fn enqueue<T: Serialize>(
        queue: &JobQueue,
        name: &str,
        payload: T,
    ) -> Result<JobId, EnqueueError> {
        let job = NewJob::new(name, payload).map_err(EnqueueError::Serialize)?;
        queue.submit(job).await
    }

    #[tokio::test]
    async fn runs_typed_jobs_and_exposes_context() {
        let seen = Arc::new(AtomicUsize::new(0));
        let output = seen.clone();
        let queue = Jobs::new()
            .handler("count", move |payload: Payload| {
                let output = output.clone();
                async move {
                    let context = context().expect("job context");
                    assert_eq!(context.name, "count");
                    assert_eq!(context.attempt, 1);
                    output.fetch_add(payload.value, Ordering::Relaxed);
                    Ok(())
                }
            })
            .start_with_shutdown(false);
        enqueue(&queue, "count", Payload { value: 7 })
            .await
            .unwrap();
        queue.shutdown().await;
        assert_eq!(seen.load(Ordering::Relaxed), 7);
        assert_eq!(queue.metrics().succeeded, 1);
    }

    #[tokio::test]
    async fn retries_retryable_failures_and_discards_permanent_ones() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let seen = attempts.clone();
        let queue = Jobs::new()
            .attempts(3)
            .backoff(Duration::from_millis(1), Duration::from_millis(2))
            .handler("retry", move |_: ()| {
                let seen = seen.clone();
                async move {
                    if seen.fetch_add(1, Ordering::Relaxed) == 0 {
                        Err(JobError::retry("temporary"))
                    } else {
                        Ok(())
                    }
                }
            })
            .handler("discard", |_: ()| async {
                Err(JobError::discard("permanent"))
            })
            .start_with_shutdown(false);
        enqueue(&queue, "retry", ()).await.unwrap();
        enqueue(&queue, "discard", ()).await.unwrap();
        queue.shutdown().await;
        let metrics = queue.metrics();
        assert_eq!(metrics.succeeded, 1);
        assert_eq!(metrics.failed, 1);
        assert_eq!(metrics.retried, 1);
    }

    #[tokio::test]
    async fn a_handler_knows_its_last_attempt() {
        let seen = Arc::new(StdMutex::new(Vec::new()));
        let told = seen.clone();
        let queue = Jobs::new()
            .attempts(3)
            .backoff(Duration::from_millis(1), Duration::from_millis(2))
            .handler("fails", move |_: ()| {
                let told = told.clone();
                async move {
                    let job = context().unwrap();
                    told.lock().unwrap().push((job.attempt, job.last_attempt));
                    Err(JobError::retry("again"))
                }
            })
            .start_with_shutdown(false);
        enqueue(&queue, "fails", ()).await.unwrap();
        queue.shutdown().await;
        assert_eq!(*seen.lock().unwrap(), [(1, false), (2, false), (3, true)]);
    }

    #[tokio::test]
    async fn reports_unknown_jobs_and_closes_on_shutdown() {
        let queue = Jobs::new()
            .handler("known", |_: ()| async { Ok(()) })
            .start_with_shutdown(false);
        assert!(matches!(
            queue.try_enqueue("missing", ()).await,
            Err(EnqueueError::UnknownJob(_))
        ));
        queue.shutdown().await;
        assert!(matches!(
            queue.try_enqueue("known", ()).await,
            Err(EnqueueError::Closed)
        ));
    }

    #[tokio::test]
    async fn contains_panics_and_times_out_attempts() {
        let panics = Arc::new(AtomicUsize::new(0));
        let seen = panics.clone();
        let queue = Jobs::new()
            .attempts(2)
            .backoff(Duration::from_millis(1), Duration::from_millis(1))
            .attempt_timeout(Duration::from_millis(5))
            .handler("panic-once", move |_: ()| {
                let seen = seen.clone();
                async move {
                    if seen.fetch_add(1, Ordering::Relaxed) == 0 {
                        panic!("contained");
                    }
                    Ok(())
                }
            })
            .handler("timeout", |_: ()| async {
                std::future::pending::<()>().await;
                Ok(())
            })
            .start_with_shutdown(false);
        enqueue(&queue, "panic-once", ()).await.unwrap();
        enqueue(&queue, "timeout", ()).await.unwrap();
        queue.shutdown().await;
        let metrics = queue.metrics();
        assert_eq!(metrics.succeeded, 1);
        assert_eq!(metrics.failed, 1);
        assert_eq!(metrics.retried, 2);
        assert_eq!(metrics.panicked, 1);
        assert_eq!(metrics.timed_out, 2);
    }

    #[tokio::test]
    async fn enforces_shutdown_grace() {
        let queue = Jobs::new()
            .attempts(1)
            .shutdown_grace(Duration::from_millis(5))
            .handler("slow", |_: ()| async {
                sleep(Duration::from_secs(1)).await;
                Ok(())
            })
            .start_with_shutdown(false);
        enqueue(&queue, "slow", ()).await.unwrap();
        queue.shutdown().await;
        let metrics = queue.metrics();
        assert_eq!(metrics.abandoned, 1);
        assert_eq!(metrics.active, 0);
        assert_eq!(metrics.queued, 0);
    }

    #[tokio::test]
    async fn try_enqueue_reports_bounded_backpressure() {
        let started = Arc::new(Notify::new());
        let release = Arc::new(Semaphore::new(0));
        let handler_started = started.clone();
        let handler_release = release.clone();
        let queue = Jobs::new()
            .capacity(1)
            .handler("blocked", move |_: ()| {
                let started = handler_started.clone();
                let release = handler_release.clone();
                async move {
                    started.notify_one();
                    let _permit = release.acquire().await.expect("release semaphore");
                    Ok(())
                }
            })
            .start_with_shutdown(false);

        let first_started = started.notified();
        enqueue(&queue, "blocked", ()).await.unwrap();
        first_started.await;
        enqueue(&queue, "blocked", ()).await.unwrap();
        assert!(matches!(
            queue.try_enqueue("blocked", ()).await,
            Err(EnqueueError::Full)
        ));
        release.add_permits(2);
        queue.shutdown().await;
        assert_eq!(queue.metrics().succeeded, 2);
    }

    #[tokio::test]
    async fn a_memory_job_waits_for_its_time() {
        let seen = Arc::new(AtomicUsize::new(0));
        let output = seen.clone();
        let queue = Jobs::new()
            .handler("count", move |payload: Payload| {
                let output = output.clone();
                async move {
                    output.fetch_add(payload.value, Ordering::Relaxed);
                    Ok(())
                }
            })
            .start_with_shutdown(false);

        let later = NewJob::new("count", Payload { value: 7 })
            .unwrap()
            .after(Duration::from_millis(80));
        queue.submit(later).await.unwrap();
        // A time already past is due now.
        let past = NewJob::new("count", Payload { value: 1 })
            .unwrap()
            .at(UNIX_EPOCH);
        queue.submit(past).await.unwrap();

        sleep(Duration::from_millis(20)).await;
        assert_eq!(seen.load(Ordering::Relaxed), 1, "only the due job ran");
        assert_eq!(queue.metrics().scheduled, 1);

        sleep(Duration::from_millis(150)).await;
        assert_eq!(seen.load(Ordering::Relaxed), 8);
        assert_eq!(queue.metrics().scheduled, 0);
        queue.shutdown().await;
        assert_eq!(queue.metrics().succeeded, 2);
    }

    #[tokio::test]
    async fn a_waiting_memory_job_holds_capacity_and_its_key_then_is_dropped_at_shutdown() {
        let queue = Jobs::new()
            .capacity(1)
            .handler("never", |_: ()| async {
                panic!("a job dropped at shutdown must not run")
            })
            .start_with_shutdown(false);

        let waiting = NewJob::new("never", ())
            .unwrap()
            .unique("nightly")
            .after(Duration::from_secs(3_600));
        assert!(queue.submit_now(waiting).await.unwrap().is_some());
        assert_eq!(
            queue
                .try_enqueue_unique("nightly", "never", ())
                .await
                .unwrap(),
            None,
            "a waiting job holds its key"
        );
        assert!(
            matches!(
                queue.try_enqueue("never", ()).await,
                Err(EnqueueError::Full)
            ),
            "a waiting job holds its place"
        );

        queue.shutdown().await;
        let metrics = queue.metrics();
        assert_eq!(metrics.scheduled, 0);
        assert_eq!(metrics.abandoned, 1);
        assert_eq!(metrics.panicked, 0);
    }

    #[tokio::test]
    async fn a_memory_queue_reports_its_failures_without_payloads() {
        let queue = Jobs::new()
            .attempts(1)
            .handler("refuse", |_: Payload| async {
                Err(JobError::discard("no such order"))
            })
            .start_with_shutdown(false);
        enqueue(&queue, "refuse", Payload { value: 7 })
            .await
            .unwrap();
        queue.shutdown().await;
        let status = queue.status().await;
        assert!(!status.durable);
        assert_eq!(status.recent_failures[0].error, "no such order");
        assert_eq!(status.recent_failures[0].outcome, Terminal::Discarded);
    }

    async fn eventually(check: impl AsyncFn() -> bool) {
        for _ in 0..500 {
            if check().await {
                return;
            }
            sleep(Duration::from_millis(5)).await;
        }
        panic!("the condition never held");
    }

    #[tokio::test]
    async fn a_durable_queue_runs_retries_and_keeps_the_failure() {
        let store = Arc::new(MemoryJobStore::new());
        let seen = Arc::new(AtomicUsize::new(0));
        let attempts = seen.clone();
        let queue = Jobs::new()
            .store(store.clone())
            .attempts(2)
            .backoff(Duration::from_millis(1), Duration::from_millis(1))
            .poll_interval(Duration::from_millis(5))
            .handler("count", move |_: Payload| {
                let attempts = attempts.clone();
                async move {
                    let context = context().expect("job context");
                    attempts.fetch_add(1, Ordering::Relaxed);
                    Err(JobError::retry(format!("attempt {}", context.attempt)))
                }
            })
            .start_with_shutdown(false);
        enqueue(&queue, "count", Payload { value: 1 })
            .await
            .unwrap();

        eventually(async || store.counts().await.unwrap().failed == 1).await;
        queue.shutdown().await;

        assert_eq!(seen.load(Ordering::Relaxed), 2);
        let status = queue.status().await;
        assert!(status.durable);
        assert_eq!(status.metrics.retried, 1);
        assert_eq!(status.recent_failures[0].error, "attempt 2");
        assert_eq!(status.recent_failures[0].attempt, 2);
    }

    #[tokio::test]
    async fn stored_work_survives_the_queue_that_accepted_it() {
        let store = Arc::new(MemoryJobStore::new());
        store
            .insert(NewJob::new("count", Payload { value: 3 }).unwrap())
            .await
            .unwrap();

        let seen = Arc::new(AtomicUsize::new(0));
        let output = seen.clone();
        let queue = Jobs::new()
            .store(store.clone())
            .poll_interval(Duration::from_millis(5))
            .handler("count", move |payload: Payload| {
                let output = output.clone();
                async move {
                    output.fetch_add(payload.value, Ordering::Relaxed);
                    Ok(())
                }
            })
            .start_with_shutdown(false);
        eventually(async || store.counts().await.unwrap().pending == 0).await;
        queue.shutdown().await;
        assert_eq!(seen.load(Ordering::Relaxed), 3);
    }

    #[tokio::test]
    async fn a_job_for_a_missing_handler_stays_pending() {
        let store = Arc::new(MemoryJobStore::new());
        store
            .insert(NewJob::new("from-the-next-release", ()).unwrap())
            .await
            .unwrap();
        let queue = Jobs::new()
            .store(store.clone())
            .poll_interval(Duration::from_millis(1))
            .handler("known", |_: ()| async { Ok(()) })
            .start_with_shutdown(false);
        sleep(Duration::from_millis(20)).await;
        queue.shutdown().await;
        assert_eq!(store.counts().await.unwrap().pending, 1);
    }

    #[tokio::test]
    async fn a_dead_workers_job_runs_again_and_spends_its_attempts() {
        let store = Arc::new(MemoryJobStore::new());
        let job = NewJob::new("count", ()).unwrap();
        let id = job.id.clone();
        store.insert(job).await.unwrap();
        let names = ["count".to_string()];
        let now = now_ms();
        store
            .claim(Claim {
                owner: "dead",
                names: &names,
                now_ms: now,
                lease_until_ms: now,
            })
            .await
            .unwrap()
            .unwrap();

        let queue = Jobs::new()
            .store(store.clone())
            .attempts(1)
            .poll_interval(Duration::from_millis(5))
            .handler("count", |_: ()| async { Ok(()) })
            .start_with_shutdown(false);
        eventually(async || store.counts().await.unwrap().failed == 1).await;
        queue.shutdown().await;

        let failure = &store.failures(1).await.unwrap()[0];
        assert_eq!(failure.id, id);
        assert_eq!(failure.outcome, Terminal::Failed);
        assert!(
            failure.error.contains("attempts used up"),
            "{}",
            failure.error
        );
    }

    #[tokio::test]
    async fn a_grace_expiry_returns_running_work_without_spending_it() {
        let store = Arc::new(MemoryJobStore::new());
        let started = Arc::new(Notify::new());
        let running = started.clone();
        let queue = Jobs::new()
            .store(store.clone())
            .shutdown_grace(Duration::from_millis(5))
            .poll_interval(Duration::from_millis(5))
            .handler("slow", move |_: ()| {
                let running = running.clone();
                async move {
                    running.notify_one();
                    sleep(Duration::from_secs(60)).await;
                    Ok(())
                }
            })
            .start_with_shutdown(false);
        enqueue(&queue, "slow", ()).await.unwrap();
        started.notified().await;
        queue.shutdown().await;

        let counts = store.counts().await.unwrap();
        assert_eq!((counts.pending, counts.running), (1, 0));
        assert_eq!(queue.metrics().abandoned, 1);
    }

    #[tokio::test]
    async fn a_durable_queue_is_bounded_and_honours_unique_keys() {
        let store = Arc::new(MemoryJobStore::new());
        let queue = Jobs::new()
            .store(store.clone())
            .capacity(1)
            .poll_interval(Duration::from_secs(60))
            .handler("keyed", |_: ()| async { Ok(()) })
            .start_with_shutdown(false);
        store
            .insert(NewJob::new("unclaimed", ()).unwrap().unique("held"))
            .await
            .unwrap();
        assert!(matches!(
            queue.try_enqueue("keyed", ()).await,
            Err(EnqueueError::Full)
        ));
        queue.shutdown().await;

        let queue = Jobs::new()
            .store(store.clone())
            .poll_interval(Duration::from_secs(60))
            .handler("keyed", |_: ()| async { Ok(()) })
            .start_with_shutdown(false);
        assert_eq!(
            queue.try_enqueue_unique("held", "keyed", ()).await.unwrap(),
            None
        );
        queue.shutdown().await;
    }

    #[tokio::test]
    async fn a_durable_queue_removes_failures_it_has_kept_long_enough() {
        let store = Arc::new(MemoryJobStore::new());
        let queue = Jobs::new()
            .store(store.clone())
            .attempts(1)
            .keep_failures(Duration::from_millis(20))
            .poll_interval(Duration::from_millis(5))
            .handler("refuse", |_: ()| async { Err(JobError::discard("no")) })
            .start_with_shutdown(false);
        enqueue(&queue, "refuse", ()).await.unwrap();

        eventually(async || store.counts().await.unwrap().discarded == 1).await;
        eventually(async || store.counts().await.unwrap().discarded == 0).await;
        queue.shutdown().await;
    }

    #[test]
    fn arguments_refuse_rather_than_retry_a_stale_payload() {
        let refused = arguments(json!([1]), "send").unwrap_err();
        assert!(!refused.is_retryable());

        let object = arguments(json!({ "id": 1 }), "send").unwrap();
        assert_eq!(argument::<i64>(&object, "send", "id").unwrap(), 1);
        assert_eq!(
            argument::<Option<i64>>(&object, "send", "later").unwrap(),
            None
        );
        let refused = argument::<String>(&object, "send", "id").unwrap_err();
        assert!(!refused.is_retryable());
        assert!(refused.to_string().contains("`id`"));
    }

    std::thread_local! {
        /// What `record` wrote on this thread, so a test on a current-thread
        /// runtime can count its own diagnostics.
        pub(super) static RECORDED: std::cell::RefCell<Vec<(String, String)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn recorded(containing: &str) -> Vec<(String, String)> {
        RECORDED.with_borrow(|recorded| {
            recorded
                .iter()
                .filter(|(_, message)| message.contains(containing))
                .cloned()
                .collect()
        })
    }

    /// Installs share one process-wide queue, so they take turns.
    static INSTALLS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn uninstall() {
        if let Some(queue) = installed()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            queue.state.request_stop();
        }
    }

    /// A memory store whose readiness and claims can be made to fail.
    #[derive(Default)]
    struct Flaky {
        inner: MemoryJobStore,
        unready: AtomicBool,
        claims_fail: AtomicBool,
    }

    impl JobStore for Flaky {
        fn ready(&self) -> JobStoreFuture<'_, ()> {
            let unready = self.unready.load(Ordering::Relaxed);
            Box::pin(async move {
                if unready {
                    Err(JobStoreError::new("the `job` table does not exist"))
                } else {
                    Ok(())
                }
            })
        }
        fn insert(&self, job: NewJob) -> JobStoreFuture<'_, Inserted> {
            self.inner.insert(job)
        }
        fn claim<'a>(&'a self, claim: Claim<'a>) -> JobStoreFuture<'a, Option<ClaimedJob>> {
            if self.claims_fail.load(Ordering::Relaxed) {
                return Box::pin(async { Err(JobStoreError::new("no such table: job")) });
            }
            self.inner.claim(claim)
        }
        fn renew<'a>(
            &'a self,
            id: &'a str,
            owner: &'a str,
            until: i64,
        ) -> JobStoreFuture<'a, bool> {
            self.inner.renew(id, owner, until)
        }
        fn complete<'a>(&'a self, id: &'a str, owner: &'a str) -> JobStoreFuture<'a, ()> {
            self.inner.complete(id, owner)
        }
        fn reschedule<'a>(
            &'a self,
            id: &'a str,
            owner: &'a str,
            run_at_ms: i64,
            error: &'a str,
        ) -> JobStoreFuture<'a, ()> {
            self.inner.reschedule(id, owner, run_at_ms, error)
        }
        fn finish<'a>(
            &'a self,
            id: &'a str,
            owner: &'a str,
            outcome: Terminal,
            error: &'a str,
            now_ms: i64,
        ) -> JobStoreFuture<'a, ()> {
            self.inner.finish(id, owner, outcome, error, now_ms)
        }
        fn release<'a>(&'a self, id: &'a str, owner: &'a str) -> JobStoreFuture<'a, ()> {
            self.inner.release(id, owner)
        }
        fn counts(&self) -> JobStoreFuture<'_, JobCounts> {
            self.inner.counts()
        }
        fn failures(&self, limit: u32) -> JobStoreFuture<'_, Vec<FailedJob>> {
            self.inner.failures(limit)
        }
        fn purge(&self, before_ms: i64) -> JobStoreFuture<'_, u64> {
            self.inner.purge(before_ms)
        }
        fn schedule_mark<'a>(&'a self, schedule: &'a str) -> JobStoreFuture<'a, Option<i64>> {
            self.inner.schedule_mark(schedule)
        }
        fn advance_schedule<'a>(
            &'a self,
            schedule: &'a str,
            from: Option<i64>,
            to_ms: i64,
        ) -> JobStoreFuture<'a, bool> {
            self.inner.advance_schedule(schedule, from, to_ms)
        }
    }

    fn unready() -> Arc<Flaky> {
        let store = Arc::new(Flaky::default());
        store.unready.store(true, Ordering::Relaxed);
        store
    }

    async fn probe() -> (axum::http::StatusCode, String) {
        use http_body_util::BodyExt;
        use tower::ServiceExt;
        let routes = crate::observability::routes(crate::observability::state(
            "jobs-test",
            std::path::PathBuf::from("a-public-directory-that-does-not-exist"),
        ));
        let response = routes
            .oneshot(
                axum::http::Request::get("/ready")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn the_memory_store_conforms() {
        conformance(&MemoryJobStore::new()).await;
    }

    #[tokio::test]
    async fn an_unready_store_falls_back_to_memory_and_warns_once() {
        let _turn = INSTALLS.lock().await;
        let store = unready();
        let seen = Arc::new(AtomicUsize::new(0));
        let output = seen.clone();
        let queue = Jobs::new()
            .store(store.clone())
            .poll_interval(Duration::from_millis(1))
            .handler("count", move |payload: Payload| {
                let output = output.clone();
                async move {
                    output.fetch_add(payload.value, Ordering::Relaxed);
                    Ok(())
                }
            })
            .install_checked()
            .await
            .expect("the fallback is not an error")
            .expect("a queue");

        assert!(!queue.is_durable());
        enqueue(&queue, "count", Payload { value: 4 })
            .await
            .unwrap();
        sleep(Duration::from_millis(20)).await;
        assert_eq!(seen.load(Ordering::Relaxed), 4, "the job ran in memory");
        assert_eq!(
            store.inner.counts().await.unwrap(),
            JobCounts::default(),
            "nothing reached the store"
        );

        let warnings = recorded("job store not ready");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].0, "warn");
        assert!(warnings[0].1.contains("the `job` table does not exist"));
        assert!(warnings[0].1.contains("run in memory"));
        assert!(recorded("store claim").is_empty(), "no durable worker ran");

        let status = queue.status().await;
        assert!(!status.durable);
        assert!(
            status
                .store_error
                .as_deref()
                .is_some_and(|error| error.contains("does not exist")),
            "{status:?}"
        );

        let (code, body) = probe().await;
        assert_eq!(code, axum::http::StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(body.contains(r#""job-store","status":"failed""#), "{body}");

        // Migrated later: the store is ready, but this process still runs in
        // memory, so it stays not ready until it restarts.
        store.unready.store(false, Ordering::Relaxed);
        let (code, body) = probe().await;
        assert_eq!(code, axum::http::StatusCode::SERVICE_UNAVAILABLE, "{body}");

        queue.shutdown().await;
        uninstall();
    }

    #[tokio::test]
    async fn a_required_store_that_is_not_ready_refuses_to_start() {
        let _turn = INSTALLS.lock().await;
        uninstall();
        let error = Jobs::new()
            .store(unready())
            .require_store()
            .handler("count", |_: Payload| async { Ok(()) })
            .install_checked()
            .await
            .expect_err("a required store refuses");
        assert!(
            error.to_string().starts_with("job store not ready: "),
            "{error}"
        );
        assert!(error.to_string().contains("does not exist"), "{error}");
        assert!(
            matches!(queue(), Err(EnqueueError::NotStarted)),
            "nothing was installed"
        );
        assert!(
            recorded("job store not ready").is_empty(),
            "the caller reports it"
        );
    }

    #[test]
    #[should_panic(expected = "install_checked")]
    fn a_required_store_needs_the_checked_install() {
        let _ = Jobs::new()
            .store(MemoryJobStore::new())
            .require_store()
            .install();
    }

    #[tokio::test]
    async fn a_ready_store_installs_durably_and_passes_the_probe() {
        let _turn = INSTALLS.lock().await;
        let store = Arc::new(Flaky::default());
        let queue = Jobs::new()
            .store(store.clone())
            .require_store()
            .poll_interval(Duration::from_millis(1))
            .handler("count", |_: Payload| async { Ok(()) })
            .install_checked()
            .await
            .expect("a ready store")
            .expect("a queue");
        assert!(queue.is_durable());
        assert!(queue.status().await.store_error.is_none());

        let (code, body) = probe().await;
        assert_eq!(code, axum::http::StatusCode::OK, "{body}");
        assert!(body.contains(r#""job-store","status":"ok""#), "{body}");

        // A store that breaks while running is reported too.
        store.unready.store(true, Ordering::Relaxed);
        let (code, body) = probe().await;
        assert_eq!(code, axum::http::StatusCode::SERVICE_UNAVAILABLE, "{body}");

        queue.shutdown().await;
        uninstall();
    }

    #[tokio::test]
    async fn a_failing_claim_is_logged_once_and_its_recovery_once() {
        let store = Arc::new(Flaky::default());
        store.claims_fail.store(true, Ordering::Relaxed);
        let queue = Jobs::new()
            .store(store.clone())
            .poll_interval(Duration::from_millis(1))
            .handler("count", |_: Payload| async { Ok(()) })
            .start_with_shutdown(false);
        sleep(Duration::from_millis(30)).await;
        let failures = recorded("background-job store claim");
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert_eq!(failures[0].0, "error");
        assert!(failures[0].1.contains("no such table: job"));

        store.claims_fail.store(false, Ordering::Relaxed);
        sleep(Duration::from_millis(30)).await;
        let recovered = recorded("background-job store claim recovered");
        assert_eq!(recovered.len(), 1, "{recovered:?}");
        queue.shutdown().await;
    }

    #[test]
    fn a_failure_streak_logs_first_then_once_a_minute_then_its_recovery() {
        let start = Instant::now();
        let mut streak = FailureStreak::default();
        assert!(!streak.recovered(), "nothing to recover from");
        assert_eq!(streak.failed(start), Some(Report::First));
        assert_eq!(streak.failed(start + Duration::from_secs(5)), None);
        assert_eq!(streak.failed(start + Duration::from_secs(30)), None);
        assert_eq!(
            streak.failed(start + REPEAT_FAILURE_LOG),
            Some(Report::Repeat { unlogged: 2 })
        );
        assert_eq!(streak.failed(start + REPEAT_FAILURE_LOG), None);
        assert!(streak.recovered());
        assert!(!streak.recovered(), "recovery is logged once");
        assert_eq!(streak.failed(start), Some(Report::First));
    }
}
