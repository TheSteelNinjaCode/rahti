//! Scheduling for named background jobs.
//!
//! Scheduling decides when a job is submitted. [`crate::jobs`] remains the
//! only execution path and therefore keeps ownership of queue bounds,
//! retries, timeouts, job context, and shutdown drain.
//!
//! A schedule follows its queue. Over a memory queue its timers are
//! process-local: a restart starts them again from nothing. Over a queue with
//! a [`crate::jobs::JobStore`], each schedule keeps a mark in that store, the
//! instant it last fired. A process reads the mark to find the next
//! occurrence, so one missed while nothing was running fires on the next
//! start, and it moves the mark before it submits, so of several processes
//! sharing the store exactly one submits each occurrence.

use std::{
    collections::HashSet,
    fmt,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use serde_json::{Value, json};
use tokio::{
    sync::{Notify, watch},
    task::JoinSet,
    time::sleep,
};

use crate::jobs::{EnqueueError, FailureStreak, JobQueue, JobStore, JobStoreError, Report};

/// How long a durable schedule waits before asking a failed store again.
const STORE_RETRY: Duration = Duration::from_secs(5);

/// A set of schedules that submit work to one background-job queue.
pub struct Scheduler {
    queue: JobQueue,
    entries: Vec<Entry>,
    names: HashSet<String>,
}

impl Scheduler {
    pub fn new(queue: JobQueue) -> Self {
        Self {
            queue,
            entries: Vec::new(),
            names: HashSet::new(),
        }
    }

    /// Submit once per interval, with the first run one interval after start.
    /// A still-pending previous occurrence suppresses the next one.
    pub fn every<T: Serialize>(
        self,
        schedule: impl Into<String>,
        interval: Duration,
        job: impl Into<String>,
        payload: T,
    ) -> Result<Self, ScheduleError> {
        if interval.is_zero() {
            return Err(ScheduleError::InvalidInterval);
        }
        self.add(schedule, job, payload, Cadence::Every(interval), false)
    }

    /// The same interval schedule, allowing several occurrences to be queued
    /// or running at once.
    pub fn every_allowing_overlap<T: Serialize>(
        self,
        schedule: impl Into<String>,
        interval: Duration,
        job: impl Into<String>,
        payload: T,
    ) -> Result<Self, ScheduleError> {
        if interval.is_zero() {
            return Err(ScheduleError::InvalidInterval);
        }
        self.add(schedule, job, payload, Cadence::Every(interval), true)
    }

    /// Submit once at the named instant. An instant already in the past runs
    /// promptly after the scheduler starts.
    pub fn once<T: Serialize>(
        self,
        schedule: impl Into<String>,
        at: SystemTime,
        job: impl Into<String>,
        payload: T,
    ) -> Result<Self, ScheduleError> {
        self.add(schedule, job, payload, Cadence::Once(at), false)
    }

    /// Submit each day at an explicit UTC hour and minute.
    pub fn daily_utc<T: Serialize>(
        self,
        schedule: impl Into<String>,
        hour: u8,
        minute: u8,
        job: impl Into<String>,
        payload: T,
    ) -> Result<Self, ScheduleError> {
        if hour > 23 || minute > 59 {
            return Err(ScheduleError::InvalidUtcTime { hour, minute });
        }
        self.add(
            schedule,
            job,
            payload,
            Cadence::Daily {
                zone: crate::time::TimeZone::UTC,
                hour,
                minute,
            },
            false,
        )
    }

    /// Submit each local calendar day in the configured application timezone.
    pub fn daily<T: Serialize>(
        self,
        schedule: impl Into<String>,
        hour: u8,
        minute: u8,
        job: impl Into<String>,
        payload: T,
    ) -> Result<Self, ScheduleError> {
        if hour > 23 || minute > 59 {
            return Err(ScheduleError::InvalidLocalTime { hour, minute });
        }
        self.add(
            schedule,
            job,
            payload,
            Cadence::Daily {
                zone: crate::time::timezone(),
                hour,
                minute,
            },
            false,
        )
    }

    fn add<T: Serialize>(
        mut self,
        schedule: impl Into<String>,
        job: impl Into<String>,
        payload: T,
        cadence: Cadence,
        allow_overlap: bool,
    ) -> Result<Self, ScheduleError> {
        let schedule = schedule.into();
        if !valid_name(&schedule) {
            return Err(ScheduleError::InvalidName(schedule));
        }
        if !self.names.insert(schedule.clone()) {
            return Err(ScheduleError::Duplicate(schedule));
        }
        let job = job.into();
        if !self.queue.knows(&job) {
            return Err(ScheduleError::UnknownJob(job));
        }
        let payload = serde_json::to_value(payload).map_err(ScheduleError::Serialize)?;
        self.entries.push(Entry {
            schedule,
            job,
            payload,
            cadence,
            allow_overlap,
        });
        Ok(self)
    }

    /// Start all timers on the current Tokio runtime.
    pub fn start(self) -> SchedulerHandle {
        self.start_with_shutdown(true)
    }

    fn start_with_shutdown(self, listen_for_shutdown: bool) -> SchedulerHandle {
        assert!(
            !self.entries.is_empty(),
            "rahti: start task scheduling only after adding a schedule"
        );
        tokio::runtime::Handle::try_current()
            .expect("rahti: task scheduling must start inside a Tokio runtime");

        let (stop, _) = watch::channel(false);
        let state = Arc::new(State::new(stop));
        let store = self.queue.store();
        let mut tasks = JoinSet::new();
        for entry in self.entries {
            let stopped = stopped(
                state.stop.subscribe(),
                listen_for_shutdown.then(crate::watch_shutdown),
            );
            match &store {
                None => tasks.spawn(run_entry(self.queue.clone(), entry, state.clone(), stopped)),
                Some(store) => tasks.spawn(run_stored_entry(
                    self.queue.clone(),
                    store.clone(),
                    entry,
                    state.clone(),
                    stopped,
                )),
            };
        }
        let completed = state.clone();
        tokio::spawn(async move {
            while tasks.join_next().await.is_some() {}
            completed.done.store(true, Ordering::Release);
            completed.done_notify.notify_waiters();
        });

        registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(Arc::downgrade(&state));
        SchedulerHandle { state }
    }
}

/// A running set of schedule timers.
#[derive(Clone)]
pub struct SchedulerHandle {
    state: Arc<State>,
}

impl fmt::Debug for SchedulerHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SchedulerHandle")
            .field("metrics", &self.metrics())
            .finish_non_exhaustive()
    }
}

impl SchedulerHandle {
    pub fn metrics(&self) -> ScheduleMetrics {
        self.state.metrics()
    }

    /// Stop future dispatches and wait for all timer tasks to finish.
    pub async fn shutdown(&self) {
        self.state.stop();
        self.state.finished().await;
    }
}

/// Stop every scheduler in the process. Background-job shutdown calls this
/// before closing queues so no timer can race the drain boundary.
pub async fn finish_shutdown() {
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
        state.stop();
    }
    futures_util::future::join_all(states.iter().map(|state| state.finished())).await;
}

fn registry() -> &'static Mutex<Vec<Weak<State>>> {
    static REGISTRY: OnceLock<Mutex<Vec<Weak<State>>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

#[derive(Clone)]
struct Entry {
    schedule: String,
    job: String,
    payload: Value,
    cadence: Cadence,
    allow_overlap: bool,
}

#[derive(Clone)]
enum Cadence {
    Every(Duration),
    Once(SystemTime),
    Daily {
        zone: crate::time::TimeZone,
        hour: u8,
        minute: u8,
    },
}

impl Cadence {
    fn first(&self, now: SystemTime) -> SystemTime {
        match self {
            Self::Every(interval) => now.checked_add(*interval).unwrap_or(now),
            Self::Once(at) => *at,
            Self::Daily { zone, hour, minute } => next_daily(now, zone, *hour, *minute),
        }
    }

    /// The occurrence that follows a stored mark, which may already be past:
    /// that is the one a stopped process missed.
    fn after(&self, mark: SystemTime) -> SystemTime {
        match self {
            Self::Every(interval) => mark.checked_add(*interval).unwrap_or(mark),
            Self::Once(at) => *at,
            Self::Daily { zone, hour, minute } => next_daily(mark, zone, *hour, *minute),
        }
    }

    fn next(&self, previous: SystemTime, now: SystemTime) -> Option<SystemTime> {
        match self {
            Self::Once(_) => None,
            // The next occurrence after the observation time: days a sleeping
            // process missed are coalesced into the one dispatch just made.
            // `previous` bounds it from below, so a clock that reads earlier
            // than the occurrence it just dispatched cannot repeat that one.
            Self::Daily { zone, hour, minute } => {
                Some(next_daily(previous.max(now), zone, *hour, *minute))
            }
            // Fixed delay from the observation time deliberately coalesces
            // missed occurrences. A sleeping process must not replay a burst.
            Self::Every(interval) => Some(now.checked_add(*interval).unwrap_or(now)),
        }
    }
}

type Stopped = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Resolves when this scheduler is stopped or the process begins shutdown.
fn stopped(mut stop: watch::Receiver<bool>, shutdown: Option<crate::Shutdown>) -> Stopped {
    Box::pin(async move {
        let shutdown = async move {
            match shutdown {
                Some(shutdown) => shutdown.fired().await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            _ = stop.wait_for(|stopping| *stopping) => {}
            _ = shutdown => {}
        }
    })
}

/// Wait for `wait`. `false` means the scheduler stopped first.
async fn pause(wait: Duration, stopped: &mut Stopped) -> bool {
    tokio::select! {
        biased;
        _ = stopped => false,
        _ = sleep(wait) => true,
    }
}

async fn run_entry(queue: JobQueue, entry: Entry, state: Arc<State>, mut stopped: Stopped) {
    let mut due = entry.cadence.first(SystemTime::now());
    loop {
        let wait = due.duration_since(SystemTime::now()).unwrap_or_default();
        if !pause(wait, &mut stopped).await {
            return;
        }

        dispatch(&queue, &entry, &state).await;
        let now = SystemTime::now();
        let Some(next) = entry.cadence.next(due, now) else {
            return;
        };
        due = next;
    }
}

/// One schedule over a store. Each turn reads the mark, waits for the
/// occurrence that follows it, and moves the mark to claim that occurrence;
/// only the process that moved it submits the job. Losing means another
/// process fired it, so the next turn reads their mark and waits again.
async fn run_stored_entry(
    queue: JobQueue,
    store: Arc<dyn JobStore>,
    entry: Entry,
    state: Arc<State>,
    mut stopped: Stopped,
) {
    // A store that stays down is logged first and then once a minute, not on
    // every retry: one run of failures for reading the mark, one for moving it.
    let (mut reading, mut moving) = (FailureStreak::default(), FailureStreak::default());
    loop {
        let mark = match store.schedule_mark(&entry.schedule).await {
            Ok(mark) => {
                mark_succeeded(&entry, &mut reading, "read");
                mark
            }
            Err(error) => {
                store_failed(&entry, &state, &mut reading, "read", &error);
                if !pause(STORE_RETRY, &mut stopped).await {
                    return;
                }
                continue;
            }
        };
        let due = match (&entry.cadence, mark) {
            // A one-shot is marked with its own instant: the same instant
            // never fires twice, on any start or in any process.
            (Cadence::Once(at), Some(mark)) if mark == unix_ms(*at) => return,
            (Cadence::Once(at), _) => *at,
            // A schedule seen for the first time owes nothing from before it
            // existed, so it starts counting now. Writing that down is what
            // lets an interval longer than any one process's life come due.
            (_, None) => {
                let now = unix_ms(SystemTime::now());
                match store.advance_schedule(&entry.schedule, None, now).await {
                    Ok(_) => mark_succeeded(&entry, &mut moving, "advance"),
                    Err(error) => {
                        store_failed(&entry, &state, &mut moving, "advance", &error);
                        if !pause(STORE_RETRY, &mut stopped).await {
                            return;
                        }
                    }
                }
                continue;
            }
            (cadence, Some(mark)) => cadence.after(from_unix_ms(mark)),
        };
        let wait = due.duration_since(SystemTime::now()).unwrap_or_default();
        if !pause(wait, &mut stopped).await {
            return;
        }

        // The mark is the observation time, so occurrences missed while every
        // process was stopped are coalesced into this one. `due` bounds it
        // from below, so a clock reading just early cannot repeat it.
        let fired = match entry.cadence {
            Cadence::Once(at) => unix_ms(at),
            _ => unix_ms(SystemTime::now().max(due)),
        };
        let advanced = store.advance_schedule(&entry.schedule, mark, fired).await;
        if advanced.is_ok() {
            mark_succeeded(&entry, &mut moving, "advance");
        }
        match advanced {
            Ok(true) => dispatch(&queue, &entry, &state).await,
            Ok(false) => {
                state.claimed_elsewhere.fetch_add(1, Ordering::Relaxed);
                record(
                    "info",
                    "scheduled occurrence was submitted by another process",
                    json!({ "schedule": entry.schedule, "job": entry.job }),
                );
            }
            Err(error) => {
                store_failed(&entry, &state, &mut moving, "advance", &error);
                if !pause(STORE_RETRY, &mut stopped).await {
                    return;
                }
            }
        }
    }
}

fn store_failed(
    entry: &Entry,
    state: &State,
    streak: &mut FailureStreak,
    operation: &str,
    error: &JobStoreError,
) {
    state.failed.fetch_add(1, Ordering::Relaxed);
    match streak.failed(Instant::now()) {
        Some(Report::First) => record(
            "error",
            &format!(
                "schedule mark {operation} failed: {error}; nothing on this schedule runs until \
                 it succeeds, and repeats are logged at most once a minute"
            ),
            json!({ "schedule": entry.schedule, "job": entry.job }),
        ),
        Some(Report::Repeat { unlogged }) => record(
            "error",
            &format!("schedule mark {operation} still failing: {error}"),
            json!({
                "schedule": entry.schedule,
                "job": entry.job,
                "unloggedFailures": unlogged,
            }),
        ),
        None => {}
    }
}

fn mark_succeeded(entry: &Entry, streak: &mut FailureStreak, operation: &str) {
    if streak.recovered() {
        record(
            "info",
            &format!("schedule mark {operation} recovered"),
            json!({ "schedule": entry.schedule, "job": entry.job }),
        );
    }
}

fn unix_ms(at: SystemTime) -> i64 {
    at.duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn from_unix_ms(ms: i64) -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_millis(u64::try_from(ms).unwrap_or(0)))
        .unwrap_or(UNIX_EPOCH)
}

async fn dispatch(queue: &JobQueue, entry: &Entry, state: &State) {
    state.due.fetch_add(1, Ordering::Relaxed);
    let result = if entry.allow_overlap {
        queue
            .try_enqueue(&entry.job, entry.payload.clone())
            .await
            .map(Some)
    } else {
        queue
            .try_enqueue_unique(
                &format!("schedule:{}", entry.schedule),
                &entry.job,
                entry.payload.clone(),
            )
            .await
    };

    match result {
        Ok(Some(job_id)) => {
            state.enqueued.fetch_add(1, Ordering::Relaxed);
            record(
                "info",
                "scheduled job enqueued",
                json!({ "schedule": entry.schedule, "job": entry.job, "jobId": job_id.as_str() }),
            );
        }
        Ok(None) => {
            state.skipped_overlap.fetch_add(1, Ordering::Relaxed);
            record(
                "warn",
                "scheduled occurrence skipped because the previous job is pending",
                json!({ "schedule": entry.schedule, "job": entry.job }),
            );
        }
        Err(EnqueueError::Full) => {
            state.queue_full.fetch_add(1, Ordering::Relaxed);
            record(
                "warn",
                "scheduled occurrence skipped because the job queue is full",
                json!({ "schedule": entry.schedule, "job": entry.job }),
            );
        }
        Err(error) => {
            state.failed.fetch_add(1, Ordering::Relaxed);
            record(
                "error",
                &format!("scheduled occurrence could not be enqueued: {error}"),
                json!({ "schedule": entry.schedule, "job": entry.job }),
            );
        }
    }
}

fn next_daily(now: SystemTime, zone: &crate::time::TimeZone, hour: u8, minute: u8) -> SystemTime {
    if let Ok(instant) = crate::time::Timestamp::try_from(now) {
        let mut day = instant.to_zoned_datetime(zone.clone()).date();
        for _ in 0..=2 {
            if let Some(candidate) = crate::time::resolve_local(zone, day, hour, minute)
                && candidate > instant
                && let Ok(at) = SystemTime::try_from(candidate)
            {
                return at;
            }
            day = day.tomorrow().unwrap_or(day);
        }
    }
    now.checked_add(Duration::from_secs(24 * 60 * 60))
        .unwrap_or(now)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn record(level: &str, message: &str, fields: Value) {
    crate::observability::record_with(level, "schedule", message, fields);
    if crate::dev::enabled() {
        crate::dev::record_server(level, "schedule", message);
    }
}

struct State {
    stopping: AtomicBool,
    stop: watch::Sender<bool>,
    done: AtomicBool,
    done_notify: Notify,
    due: AtomicU64,
    enqueued: AtomicU64,
    skipped_overlap: AtomicU64,
    claimed_elsewhere: AtomicU64,
    queue_full: AtomicU64,
    failed: AtomicU64,
}

impl State {
    fn new(stop: watch::Sender<bool>) -> Self {
        Self {
            stopping: AtomicBool::new(false),
            stop,
            done: AtomicBool::new(false),
            done_notify: Notify::new(),
            due: AtomicU64::new(0),
            enqueued: AtomicU64::new(0),
            skipped_overlap: AtomicU64::new(0),
            claimed_elsewhere: AtomicU64::new(0),
            queue_full: AtomicU64::new(0),
            failed: AtomicU64::new(0),
        }
    }

    fn stop(&self) {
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

    fn metrics(&self) -> ScheduleMetrics {
        ScheduleMetrics {
            due: self.due.load(Ordering::Relaxed),
            enqueued: self.enqueued.load(Ordering::Relaxed),
            skipped_overlap: self.skipped_overlap.load(Ordering::Relaxed),
            claimed_elsewhere: self.claimed_elsewhere.load(Ordering::Relaxed),
            queue_full: self.queue_full.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
        }
    }
}

/// Fixed-cardinality, process-local schedule counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleMetrics {
    pub due: u64,
    pub enqueued: u64,
    pub skipped_overlap: u64,
    /// Occurrences another process on the same store submitted first.
    pub claimed_elsewhere: u64,
    pub queue_full: u64,
    pub failed: u64,
}

#[derive(Debug)]
pub enum ScheduleError {
    InvalidName(String),
    Duplicate(String),
    UnknownJob(String),
    InvalidInterval,
    InvalidUtcTime { hour: u8, minute: u8 },
    InvalidLocalTime { hour: u8, minute: u8 },
    Serialize(serde_json::Error),
}

impl fmt::Display for ScheduleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(formatter, "invalid schedule name `{name}`"),
            Self::Duplicate(name) => write!(formatter, "duplicate schedule `{name}`"),
            Self::UnknownJob(name) => write!(formatter, "unknown scheduled job `{name}`"),
            Self::InvalidInterval => {
                formatter.write_str("schedule interval must be greater than zero")
            }
            Self::InvalidUtcTime { hour, minute } => {
                write!(formatter, "invalid UTC schedule time {hour:02}:{minute:02}")
            }
            Self::InvalidLocalTime { hour, minute } => {
                write!(
                    formatter,
                    "invalid local schedule time {hour:02}:{minute:02}"
                )
            }
            Self::Serialize(error) => write!(
                formatter,
                "scheduled payload could not be serialized: {error}"
            ),
        }
    }
}

impl std::error::Error for ScheduleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Serialize(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::{JobError, Jobs, MemoryJobStore};
    use std::sync::atomic::AtomicUsize;
    use std::time::UNIX_EPOCH;
    use tokio::sync::{Notify, Semaphore};

    #[tokio::test]
    async fn interval_schedules_dispatch_through_the_job_queue() {
        let count = Arc::new(AtomicUsize::new(0));
        let ran = Arc::new(Notify::new());
        let output = count.clone();
        let signal = ran.clone();
        let queue = Jobs::new()
            .handler("tick", move |value: usize| {
                let output = output.clone();
                let signal = signal.clone();
                async move {
                    output.fetch_add(value, Ordering::Relaxed);
                    signal.notify_one();
                    Ok(())
                }
            })
            .start_with_shutdown(false);
        let scheduler = Scheduler::new(queue.clone())
            .every("clock", Duration::from_millis(5), "tick", 2)
            .unwrap()
            .start_with_shutdown(false);

        ran.notified().await;
        scheduler.shutdown().await;
        queue.shutdown().await;
        assert!(count.load(Ordering::Relaxed) >= 2);
        assert!(scheduler.metrics().enqueued >= 1);
    }

    #[tokio::test]
    async fn overlap_is_suppressed_until_the_previous_job_finishes() {
        let started = Arc::new(Notify::new());
        let release = Arc::new(Semaphore::new(0));
        let handler_started = started.clone();
        let handler_release = release.clone();
        let queue = Jobs::new()
            .handler("slow", move |_: ()| {
                let started = handler_started.clone();
                let release = handler_release.clone();
                async move {
                    started.notify_one();
                    let _permit = release.acquire().await.expect("release semaphore");
                    Ok::<_, JobError>(())
                }
            })
            .start_with_shutdown(false);
        let scheduler = Scheduler::new(queue.clone())
            .every("single", Duration::from_millis(2), "slow", ())
            .unwrap()
            .start_with_shutdown(false);

        let first = started.notified();
        first.await;
        // The first job holds the schedule until it is released, so the next
        // due time is skipped, however busy the machine is.
        tokio::time::timeout(Duration::from_secs(10), async {
            while scheduler.metrics().skipped_overlap == 0 {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("an overlapping run is skipped");
        release.add_permits(1);
        scheduler.shutdown().await;
        queue.shutdown().await;
        assert_eq!(queue.metrics().succeeded, 1);
    }

    #[tokio::test]
    async fn a_past_one_shot_runs_once() {
        let count = Arc::new(AtomicUsize::new(0));
        let output = count.clone();
        let queue = Jobs::new()
            .handler("once", move |_: ()| {
                let output = output.clone();
                async move {
                    output.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                }
            })
            .start_with_shutdown(false);
        let scheduler = Scheduler::new(queue.clone())
            .once("startup", UNIX_EPOCH, "once", ())
            .unwrap()
            .start_with_shutdown(false);
        while scheduler.metrics().due == 0 {
            tokio::task::yield_now().await;
        }
        scheduler.shutdown().await;
        queue.shutdown().await;
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(scheduler.metrics().due, 1);
    }

    /// A UTC wall time in March 2026 as the clock value a scheduler reads.
    fn march_2026(day: i8, hour: i8, minute: i8) -> SystemTime {
        let instant = crate::time::TimeZone::UTC
            .to_timestamp(jiff::civil::date(2026, 3, day).at(hour, minute, 0, 0))
            .unwrap();
        SystemTime::try_from(instant).unwrap()
    }

    #[test]
    fn daily_utc_moves_to_the_next_matching_minute() {
        let now = UNIX_EPOCH + Duration::from_secs(12 * 3_600 + 30 * 60);
        assert_eq!(
            next_daily(now, &crate::time::TimeZone::UTC, 13, 15),
            UNIX_EPOCH + Duration::from_secs(13 * 3_600 + 15 * 60)
        );
        assert_eq!(
            next_daily(now, &crate::time::TimeZone::UTC, 12, 30),
            now + Duration::from_secs(24 * 60 * 60)
        );
    }

    #[test]
    fn application_daily_time_tracks_dst() {
        let zone = crate::time::TimeZone::get("America/New_York").unwrap();
        let before_spring = march_2026(7, 13, 0);
        let first = next_daily(before_spring, &zone, 8, 30);
        let second = next_daily(first, &zone, 8, 30);
        let elapsed = second.duration_since(first).unwrap();
        assert_eq!(elapsed, Duration::from_secs(23 * 60 * 60));
    }

    /// A process that slept through several days dispatches once on waking,
    /// and its next occurrence is the first one after that moment.
    #[test]
    fn daily_occurrences_missed_during_a_stall_are_coalesced() {
        let at = march_2026;
        let cadence = Cadence::Daily {
            zone: crate::time::TimeZone::UTC,
            hour: 8,
            minute: 30,
        };

        // Due on the 1st, observed on the 4th at noon: the 2nd, 3rd and 4th
        // are not replayed.
        assert_eq!(cadence.next(at(1, 8, 30), at(4, 12, 0)), Some(at(5, 8, 30)));
        // Woken before that day's time: the same day still runs.
        assert_eq!(cadence.next(at(1, 8, 30), at(4, 6, 0)), Some(at(4, 8, 30)));
        // On time, and with a clock reading just before the occurrence it
        // dispatched: the next day, never the same occurrence again.
        assert_eq!(cadence.next(at(1, 8, 30), at(1, 8, 30)), Some(at(2, 8, 30)));
        assert_eq!(cadence.next(at(1, 8, 30), at(1, 8, 29)), Some(at(2, 8, 30)));
    }

    /// A queue over `store` whose `tick` handler counts its runs.
    fn counting_queue(store: &Arc<MemoryJobStore>, count: &Arc<AtomicUsize>) -> JobQueue {
        let output = count.clone();
        Jobs::new()
            .store(store.clone())
            .poll_interval(Duration::from_millis(2))
            .handler("tick", move |_: ()| {
                let output = output.clone();
                async move {
                    output.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                }
            })
            .start_with_shutdown(false)
    }

    async fn eventually(check: impl Fn() -> bool) {
        for _ in 0..500 {
            if check() {
                return;
            }
            sleep(Duration::from_millis(5)).await;
        }
        panic!("the condition never held");
    }

    /// The mark outlives the process: an occurrence that came due while
    /// nothing was running fires once on the next start, however many were
    /// missed, and the schedule then waits a whole interval again.
    #[tokio::test]
    async fn a_stored_schedule_catches_up_once_after_downtime() {
        let store = Arc::new(MemoryJobStore::new());
        let hour = Duration::from_secs(3_600);
        let long_ago = unix_ms(SystemTime::now() - 5 * hour);
        assert!(
            store
                .advance_schedule("hourly", None, long_ago)
                .await
                .unwrap()
        );

        let count = Arc::new(AtomicUsize::new(0));
        let queue = counting_queue(&store, &count);
        let scheduler = Scheduler::new(queue.clone())
            .every("hourly", hour, "tick", ())
            .unwrap()
            .start_with_shutdown(false);
        eventually(|| count.load(Ordering::Relaxed) == 1).await;
        sleep(Duration::from_millis(30)).await;
        scheduler.shutdown().await;
        queue.shutdown().await;

        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(scheduler.metrics().due, 1);
        let mark = store.schedule_mark("hourly").await.unwrap().unwrap();
        assert!(mark > long_ago);
    }

    /// A schedule nothing has marked owes nothing: it waits its first
    /// interval, as a memory schedule does.
    #[tokio::test]
    async fn a_stored_schedule_seen_for_the_first_time_does_not_fire_at_once() {
        let store = Arc::new(MemoryJobStore::new());
        let count = Arc::new(AtomicUsize::new(0));
        let queue = counting_queue(&store, &count);
        let scheduler = Scheduler::new(queue.clone())
            .every("hourly", Duration::from_secs(3_600), "tick", ())
            .unwrap()
            .start_with_shutdown(false);
        sleep(Duration::from_millis(30)).await;
        scheduler.shutdown().await;
        queue.shutdown().await;
        assert_eq!(scheduler.metrics().due, 0);
        assert_eq!(count.load(Ordering::Relaxed), 0);
        assert!(
            store.schedule_mark("hourly").await.unwrap().is_some(),
            "the first sight is written down, so a later start counts from it"
        );
    }

    /// Two schedulers on one store stand for two replicas: each occurrence
    /// is submitted by exactly one of them.
    #[tokio::test]
    async fn processes_sharing_a_store_submit_each_occurrence_once() {
        let store = Arc::new(MemoryJobStore::new());
        let count = Arc::new(AtomicUsize::new(0));
        let queue = counting_queue(&store, &count);
        let replica = || {
            Scheduler::new(queue.clone())
                .every_allowing_overlap("shared", Duration::from_millis(20), "tick", ())
                .unwrap()
                .start_with_shutdown(false)
        };
        let (first, second) = (replica(), replica());
        eventually(|| count.load(Ordering::Relaxed) >= 3).await;
        first.shutdown().await;
        second.shutdown().await;
        queue.shutdown().await;

        let (first, second) = (first.metrics(), second.metrics());
        assert_eq!(
            (first.enqueued + second.enqueued) as usize,
            count.load(Ordering::Relaxed)
        );
        assert_eq!(
            first.due + second.due,
            first.enqueued + second.enqueued,
            "only the process that moved the mark dispatches"
        );
    }

    /// A one-shot is marked with its instant, so a restart does not repeat
    /// it; a different instant under the same name is a new occurrence.
    #[tokio::test]
    async fn a_stored_one_shot_fires_once_per_instant_across_restarts() {
        let store = Arc::new(MemoryJobStore::new());
        let count = Arc::new(AtomicUsize::new(0));
        let queue = counting_queue(&store, &count);
        let at = UNIX_EPOCH + Duration::from_secs(1_000);
        for expected in [1, 1] {
            let scheduler = Scheduler::new(queue.clone())
                .once("import", at, "tick", ())
                .unwrap()
                .start_with_shutdown(false);
            eventually(|| count.load(Ordering::Relaxed) == expected).await;
            sleep(Duration::from_millis(20)).await;
            scheduler.shutdown().await;
            assert_eq!(count.load(Ordering::Relaxed), expected);
        }

        let moved = Scheduler::new(queue.clone())
            .once("import", at + Duration::from_secs(1), "tick", ())
            .unwrap()
            .start_with_shutdown(false);
        eventually(|| count.load(Ordering::Relaxed) == 2).await;
        moved.shutdown().await;
        queue.shutdown().await;
    }

    #[test]
    fn the_occurrence_after_a_mark_may_already_be_past() {
        let at = march_2026;
        let daily = Cadence::Daily {
            zone: crate::time::TimeZone::UTC,
            hour: 8,
            minute: 30,
        };
        assert_eq!(daily.after(at(1, 8, 30)), at(2, 8, 30));
        assert_eq!(daily.after(at(1, 8, 29)), at(1, 8, 30));
        let hourly = Cadence::Every(Duration::from_secs(3_600));
        assert_eq!(hourly.after(at(1, 8, 30)), at(1, 9, 30));
    }

    #[tokio::test]
    async fn invalid_and_unknown_definitions_fail_before_start() {
        let queue = Jobs::new()
            .handler("known", |_: ()| async { Ok(()) })
            .start_with_shutdown(false);
        assert!(matches!(
            Scheduler::new(queue.clone()).every("bad", Duration::ZERO, "known", ()),
            Err(ScheduleError::InvalidInterval)
        ));
        assert!(matches!(
            Scheduler::new(queue.clone()).daily_utc("bad", 24, 0, "known", ()),
            Err(ScheduleError::InvalidUtcTime { .. })
        ));
        assert!(matches!(
            Scheduler::new(queue.clone()).once("bad", SystemTime::now(), "missing", ()),
            Err(ScheduleError::UnknownJob(_))
        ));
        queue.shutdown().await;
    }
}
