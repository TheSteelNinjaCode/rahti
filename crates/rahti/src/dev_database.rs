//! Opt-in application database evidence. Only counts and timings leave a scope.
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    fmt::{Debug, Write},
    hash::{BuildHasher, Hasher, RandomState},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

static ENABLED: AtomicBool = AtomicBool::new(false);
type Samples = BTreeMap<(String, String), (u64, Summary)>;
static TRACES: Mutex<std::collections::VecDeque<Value>> =
    Mutex::new(std::collections::VecDeque::new());
static LAST: Mutex<Samples> = Mutex::new(BTreeMap::new());
const MAX_STATEMENTS: usize = 512;

/// Register the application observer only in development debug builds.
pub fn enable() -> bool {
    let enabled = cfg!(debug_assertions) && super::enabled();
    ENABLED.store(enabled, Ordering::Relaxed);
    enabled
}

/// Completed callbacks in one operation. Concurrent durations can overlap.
#[derive(Default, Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acquisition: Option<Timing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transactions: Option<Timing>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub returned_rows: Option<u64>,
    /// Present only while `cargo rahti profile --db-delay` runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simulated: Option<Simulated>,
    pub elapsed_ms: f64,
    #[serde(skip)]
    trace: Option<String>,
    #[serde(skip)]
    timeline: Vec<Value>,
    pub queries: u64,
    pub failures: u64,
    pub sum_ms: f64,
    pub slowest_ms: f64,
    pub duplicate_reads: u64,
    pub max_distinct_reads: usize,
    pub truncated: bool,
    pub groups: Vec<QueryGroup>,
    #[serde(skip)]
    rpc: Option<&'static str>,
}

/// What a simulated distance to the database cost one operation.
#[derive(Default, Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Simulated {
    /// Connections taken from the pool, each of which waited once.
    pub trips: u64,
    /// Trips that waited for an earlier one: what running reads together
    /// removes. Four reads sent at once are one.
    pub in_a_row: u64,
    /// How long at least one trip was under way.
    pub waited_ms: f64,
    #[serde(skip)]
    active: usize,
    #[serde(skip)]
    since: Option<std::time::Instant>,
}

/// The distance being simulated: how far, until when, and what ran under it.
struct Distance {
    delay: Duration,
    until: std::time::Instant,
    samples: Vec<Value>,
}
static FAR: AtomicBool = AtomicBool::new(false);
static DISTANCE: Mutex<Option<Distance>> = Mutex::new(None);
/// A tool that dies while it measures leaves no server slow for longer.
const LEASE: Duration = Duration::from_secs(600);
const MAX_DELAY_MS: u64 = 1000;

/// Wait as long as a trip to a distant database takes, when
/// `cargo rahti profile --db-delay` asked this development server to. The
/// pool in `src/db.rs` calls it for each connection it hands out; at any
/// other time, and in a release build, it returns at once.
pub async fn simulated_trip() {
    if !cfg!(debug_assertions) || !FAR.load(Ordering::Relaxed) {
        return;
    }
    let Some(delay) = distance() else { return };
    let trip = Trip::start();
    tokio::time::sleep(delay).await;
    drop(trip);
}

fn distance() -> Option<Duration> {
    let mut held = DISTANCE.lock().ok()?;
    match &*held {
        Some(far) if std::time::Instant::now() < far.until => Some(far.delay),
        _ => {
            FAR.store(false, Ordering::Relaxed);
            *held = None;
            None
        }
    }
}

/// One trip, ended when it is dropped, so a cancelled one ends too.
struct Trip {
    /// Its place in the longest chain it can be part of: one more than the
    /// last place that had ended when it began. Counted, not read off a
    /// clock, which a busy machine stretches.
    place: u64,
}
impl Trip {
    fn start() -> Self {
        let place = CURRENT.try_with(|c| {
            let mut trace = c.borrow_mut();
            let far = trace.summary.simulated.get_or_insert_default();
            far.trips += 1;
            far.active += 1;
            far.since.get_or_insert_with(std::time::Instant::now);
            far.in_a_row + 1
        });
        Trip {
            place: place.unwrap_or(1),
        }
    }
}
impl Drop for Trip {
    fn drop(&mut self) {
        let _ = CURRENT.try_with(|c| {
            let mut trace = c.borrow_mut();
            let Some(far) = &mut trace.summary.simulated else {
                return;
            };
            far.in_a_row = far.in_a_row.max(self.place);
            far.active = far.active.saturating_sub(1);
            if far.active == 0
                && let Some(since) = far.since.take()
            {
                far.waited_ms += since.elapsed().as_secs_f64() * 1000.;
            }
        });
    }
}

/// Start simulating a distance of `ms` for each trip, or end it with 0.
/// Answers what ran since the last call.
pub(super) fn simulate(ms: u64) -> Result<Value, &'static str> {
    if ms > MAX_DELAY_MS {
        return Err("a simulated database delay is at most 1000 ms");
    }
    let mut held = DISTANCE.lock().map_err(|_| "the delay is unavailable")?;
    let before = held.take();
    if ms > 0 {
        *held = Some(Distance {
            delay: Duration::from_millis(ms),
            until: std::time::Instant::now() + LEASE,
            samples: Vec::new(),
        });
    }
    FAR.store(ms > 0, Ordering::Relaxed);
    Ok(json!({"instrumented":ENABLED.load(Ordering::Relaxed),
        "samples":before.map(|far| far.samples).unwrap_or_default()}))
}

/// Whether measurements taken now are of a simulated distance. They are kept
/// apart, so a page is not reported slow for a delay a tool asked for.
pub(super) fn far() -> bool {
    FAR.load(Ordering::Relaxed)
}

/// Within one sample, ordered by cumulative time. Ordinals start at one.
#[derive(Default, Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryGroup {
    pub first_query: u64,
    pub operation: &'static str,
    pub executions: u64,
    pub duplicate_reads: u64,
    pub max_distinct_reads: usize,
    pub sum_ms: f64,
    pub slowest_ms: f64,
    pub failures: u64,
}

#[derive(Default)]
struct Trace {
    summary: Summary,
    started: Option<std::time::Instant>,
    keys: RandomState,
    reads: HashMap<u64, HashSet<u64>>,
    groups: HashMap<u64, QueryGroup>,
    active: [usize; 2],
}

tokio::task_local! { static CURRENT: RefCell<Trace>; }

tokio::task_local! { static SITE: &'static std::panic::Location<'static>; }

/// Attribute driver callbacks to this explicit application call site in a development trace.
#[track_caller]
pub fn at_site<F: Future>(future: F) -> impl Future<Output = F::Output> {
    #[cfg(debug_assertions)]
    {
        SITE.scope(std::panic::Location::caller(), future)
    }
    #[cfg(not(debug_assertions))]
    {
        future
    }
}

fn site() -> Option<Value> {
    SITE.try_with(|loc| {
        let file = loc.file().replace('\\', "/");
        let relative = if file.starts_with("src/") {
            file.as_str()
        } else {
            let (_, suffix) = file.rsplit_once("/src/")?;
            &file[file.len() - suffix.len() - 4..]
        };
        (relative.len() <= 256 && !relative.contains("..") && relative.ends_with(".rs"))
            .then(|| json!({"file":relative,"line":loc.line()}))
    })
    .ok()
    .flatten()
}

/// Explicit timings. Absent when application code has no matching wrapper.
#[derive(Default, Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timing {
    pub completed: u64,
    pub failures: u64,
    pub cancelled: u64,
    pub sum_ms: f64,
    pub slowest_ms: f64,
    pub peak_overlap: usize,
}

struct Pending {
    scope: u64,
    transaction: bool,
    started: std::time::Instant,
    failed: Option<bool>,
}

impl Trace {
    fn timing(&mut self, transaction: bool) -> &mut Timing {
        if transaction {
            self.reads.clear();
            self.summary.transactions.get_or_insert_default()
        } else {
            self.summary.acquisition.get_or_insert_default()
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = CURRENT.try_with(|c| {
            let mut t = c.borrow_mut();
            // A partially polled future can be moved to another measurement.
            if t.keys.hash_one(()) != self.scope {
                return;
            }
            t.active[self.transaction as usize] -= 1;
            let timing = t.timing(self.transaction);
            if let Some(failed) = self.failed {
                timing.completed += 1;
                timing.failures += u64::from(failed);
                let ms = self.started.elapsed().as_secs_f64() * 1000.;
                timing.sum_ms += ms;
                timing.slowest_ms = timing.slowest_ms.max(ms);
            } else {
                timing.cancelled += 1;
            }
        });
    }
}

async fn timed<T, E>(
    transaction: bool,
    future: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let mut guard = CURRENT
        .try_with(|c| {
            let mut t = c.borrow_mut();
            let i = transaction as usize;
            t.active[i] += 1;
            let active = t.active[i];
            let timing = t.timing(transaction);
            timing.peak_overlap = timing.peak_overlap.max(active);
            Pending {
                scope: t.keys.hash_one(()),
                transaction,
                started: std::time::Instant::now(),
                failed: None,
            }
        })
        .ok();
    let result = future.await;
    if let Some(g) = &mut guard {
        g.failed = Some(result.is_err());
    }
    result
}

/// Wrap an explicit pool acquisition. Includes driver checks and connection setup.
pub async fn acquire<T, E>(future: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    timed(false, future).await
}

/// Wrap the entire transaction future including begin and commit or rollback.
pub async fn transaction<T, E>(future: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    timed(true, future).await
}

// Stream Debug into a per-scope keyed hash without allocating a string of binds.
struct Digest<H>(H, usize);
impl<H: Hasher> Write for Digest<H> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.1 = self.1.checked_sub(s.len()).ok_or(std::fmt::Error)?;
        self.0.write(s.as_bytes());
        Ok(())
    }
}

/// Called by the application's metric callback. Never retain SQL or parameters.
pub fn record(sql: &str, binds: &impl Debug, elapsed: Duration, failed: bool) {
    let _ = CURRENT.try_with(|cell| {
        let mut trace = cell.borrow_mut();
        let t = &mut *trace;
        let s = &mut t.summary;
        s.queries += 1;
        s.failures += u64::from(failed);
        let ms = elapsed.as_secs_f64() * 1000.;
        s.sum_ms += ms;
        s.slowest_ms = s.slowest_ms.max(ms);
        let op = sql.split_ascii_whitespace().next().unwrap_or_default();
        let operation = ["SELECT", "INSERT", "UPDATE", "DELETE"]
            .into_iter()
            .find(|v| op.eq_ignore_ascii_case(v))
            .unwrap_or("OTHER");
        if s.trace.is_some() && s.timeline.len()<32 {
            let end=t.started.map(|time|time.elapsed().as_secs_f64()*1000.).unwrap_or_default();
            s.timeline.push(json!({"ordinal":s.queries,"operation":operation,"endMs":end,"site":site(),"durationMs":ms,"failed":failed}));
        }
        if failed || operation != "SELECT" {
            t.reads.clear();
        }
        if s.queries > MAX_STATEMENTS as u64 || sql.len() > 16384 {
            s.truncated = true;
            return;
        }
        let shape = t.keys.hash_one(sql);
        let group = t.groups.entry(shape).or_insert_with(|| QueryGroup {
            first_query: s.queries,
            operation,
            ..Default::default()
        });
        group.executions += 1;
        group.sum_ms += ms;
        group.slowest_ms = group.slowest_ms.max(ms);
        group.failures += u64::from(failed);
        if failed || operation != "SELECT" {
            return;
        }
        let mut digest = Digest(t.keys.build_hasher(), 4096);
        if write!(digest, "{binds:?}").is_err() {
            s.truncated = true;
            return;
        }
        let variants = t.reads.entry(shape).or_default();
        if !variants.insert(digest.0.finish()) {
            group.duplicate_reads += 1;
            s.duplicate_reads += 1;
        }
        group.max_distinct_reads = group.max_distinct_reads.max(variants.len());
        s.max_distinct_reads = s.max_distinct_reads.max(variants.len());
    });
}

/// Add one successful result length to the current scope. Unreported reads are unknown.
pub fn record_rows(count: usize) {
    let _ = CURRENT.try_with(|cell| {
        let mut trace = cell.borrow_mut();
        let total = trace.summary.returned_rows.get_or_insert(0);
        *total = total.saturating_add(count as u64);
    });
}

/// Measure a future in isolation, including across awaits. Spawned tasks are separate.
pub async fn measure<F: Future>(future: F) -> (F::Output, Summary) {
    CURRENT
        .scope(RefCell::new(Trace::default()), async {
            let started = std::time::Instant::now();
            CURRENT.with(|cell| cell.borrow_mut().started = Some(started));
            let result = future.await;
            let trace = CURRENT.with(|c| c.take());
            let mut summary = trace.summary;
            summary.elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
            summary.groups = trace.groups.into_values().collect();
            summary.groups.sort_by(|a, b| {
                b.sum_ms
                    .total_cmp(&a.sum_ms)
                    .then(a.first_query.cmp(&b.first_query))
            });
            if summary.groups.len() > 8 {
                summary.groups.truncate(8);
                summary.truncated = true;
            }
            (result, summary)
        })
        .await
}

#[doc(hidden)]
pub fn rpc(name: &'static str) {
    let _ = CURRENT.try_with(|c| c.borrow_mut().summary.rpc = Some(name));
}

#[cfg(debug_assertions)]
pub(crate) fn request(req: &axum::extract::Request) -> Option<(&'static str, &'static str, bool)> {
    use axum::http::Method;
    let traced = req.headers().get("x-rahti-trace").is_some_and(|v| v == "1");
    if !ENABLED.load(Ordering::Relaxed) && !(traced && super::enabled()) {
        return None;
    }
    let mode = match *req.method() {
        Method::GET if crate::ssr::is_navigation_request(req.headers()) => "navigation",
        Method::GET => "document",
        Method::POST => "post",
        _ => return None,
    };
    let (route, _) = super::written().page(req.uri().path())?;
    Some((route, mode, traced))
}

#[cfg(debug_assertions)]
pub(crate) trait ResponseStatus {
    fn http_status(&self) -> Option<u16>;
    fn trace(&mut self, id: &str);
}

#[cfg(debug_assertions)]
impl<B, E> ResponseStatus for Result<axum::response::Response<B>, E> {
    fn trace(&mut self, id: &str) {
        if let Ok(response) = self
            && let Ok(value) = id.parse()
        {
            response.headers_mut().insert("x-rahti-trace", value);
        }
    }
    fn http_status(&self) -> Option<u16> {
        self.as_ref().ok().map(|res| res.status().as_u16())
    }
}

#[cfg(debug_assertions)]
pub(crate) async fn observe<F: Future>(
    key: Option<(&'static str, &'static str, bool)>,
    future: F,
) -> F::Output
where
    F::Output: ResponseStatus,
{
    match key {
        Some((route, mode, traced)) => {
            capture(route, mode, traced, async {
                let id = traced.then(|| format!("{:016x}", RandomState::new().hash_one(())));
                if let Some(id) = &id {
                    let _ = CURRENT.try_with(|c| c.borrow_mut().summary.trace = Some(id.clone()));
                }
                let mut response = future.await;
                if let Some(id) = id {
                    response.trace(&id);
                }
                let _ = CURRENT
                    .try_with(|c| c.borrow_mut().summary.http_status = response.http_status());
                response
            })
            .await
        }
        None => future.await,
    }
}

#[cfg(debug_assertions)]
pub(crate) async fn track<F: Future>(route: &str, mode: &str, future: F) -> F::Output {
    capture(route, mode, false, future).await
}

#[cfg(debug_assertions)]
async fn capture<F: Future>(route: &str, mode: &str, traced: bool, future: F) -> F::Output {
    let enabled = ENABLED.load(Ordering::Relaxed);
    if (!enabled && !traced) || route.len() > 512 || CURRENT.try_with(|_| ()).is_ok() {
        return future.await;
    }
    let (result, summary) = measure(future).await;
    let key = (
        route.to_owned(),
        summary
            .rpc
            .map_or_else(|| mode.to_owned(), |name| format!("rpc:{name}")),
    );
    if let Some(id) = &summary.trace
        && let Ok(mut traces) = TRACES.lock()
    {
        if traces.len() >= 24 {
            traces.pop_front();
        }
        let sample = if enabled {
            json!(summary)
        } else {
            json!({"httpStatus":summary.http_status,"elapsedMs":summary.elapsed_ms})
        };
        traces.push_back(
            json!({"id":id,"route":key.0,"mode":key.1,"instrumented":enabled,"sample":sample,"timeline":summary.timeline,
            "omitted":summary.queries.saturating_sub(summary.timeline.len() as u64)}),
        );
    }
    if far() {
        if let Ok(mut held) = DISTANCE.lock()
            && let Some(far) = &mut *held
            && far.samples.len() < 256
        {
            far.samples
                .push(json!({"route":key.0,"mode":key.1,"sample":summary}));
        }
        return result;
    }
    if enabled
        && let Ok(mut last) = LAST.lock()
        && (last.len() < 128 || last.contains_key(&key))
    {
        let entry = last.entry(key).or_default();
        entry.0 += 1;
        entry.1 = summary;
    }
    result
}

pub(super) fn report() -> Value {
    let samples = LAST
        .lock()
        .map(|last| {
            last.iter().map(|((route, mode), (count, summary))| {
                json!({"route":route,"mode":mode,"samples":count,"last":summary})
            }).collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let traces = TRACES.lock().map(|q| q.clone()).unwrap_or_default();
    let delay = distance().map(|delay| delay.as_millis() as u64);
    json!({"simulatedDelayMs":delay,"traces":traces,"instrumented":ENABLED.load(Ordering::Relaxed),"coverage":"partial","samples":samples})
}

pub(super) fn clear() {
    if let Ok(mut q) = TRACES.lock() {
        q.clear();
    }
    if let Ok(mut last) = LAST.lock() {
        last.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one test of the process-wide distance: reads one after another
    /// cost a trip each, reads together cost one, and nothing measured under
    /// it reaches the ordinary evidence.
    #[cfg(debug_assertions)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_simulated_distance_counts_the_trips_that_wait_for_each_other() {
        measure(simulated_trip()).await;
        assert!(simulate(5000).is_err());
        simulate(20).unwrap();
        assert_eq!(report()["simulatedDelayMs"], 20);
        let ((), apart) = measure(async {
            for _ in 0..4 {
                simulated_trip().await;
            }
        })
        .await;
        let (_, together) = measure(async {
            simulated_trip().await;
            tokio::join!(simulated_trip(), simulated_trip(), simulated_trip())
        })
        .await;
        // Two chains side by side are as long as one of them.
        let (_, chains) = measure(async {
            let chain = || async {
                simulated_trip().await;
                simulated_trip().await;
            };
            tokio::join!(chain(), chain())
        })
        .await;
        ENABLED.store(true, Ordering::Relaxed);
        track("/far", "document", simulated_trip()).await;
        ENABLED.store(false, Ordering::Relaxed);
        let ran = simulate(0).unwrap();
        // Recording is process-wide, so another test's request may be there too.
        let far = ran["samples"]
            .as_array()
            .and_then(|samples| samples.iter().find(|sample| sample["route"] == "/far"))
            .expect("the measured request is reported");
        assert_eq!(far["sample"]["simulated"]["trips"], 1);
        assert!(!report()["samples"].to_string().contains("/far"));
        assert!(report()["simulatedDelayMs"].is_null());

        let (apart, together) = (apart.simulated.unwrap(), together.simulated.unwrap());
        assert_eq!((apart.trips, apart.in_a_row), (4, 4));
        assert_eq!((together.trips, together.in_a_row), (4, 2));
        let chains = chains.simulated.unwrap();
        assert_eq!((chains.trips, chains.in_a_row), (4, 2));
        let (_, near) = measure(simulated_trip()).await;
        assert!(near.simulated.is_none());
    }

    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn site_is_local_to_wrapped_future() {
        let location = at_site(async { site().unwrap() }).await;
        assert_eq!(location["file"], "src/dev_database.rs");
        assert!(site().is_none());
    }

    #[tokio::test]
    async fn separates_values_writes_and_scopes_without_disclosing_inputs() {
        let read = |id| {
            record(
                "SELECT private FROM secret WHERE id=?",
                &("token", id),
                Duration::from_millis(2),
                false,
            )
        };
        let (nested, summary) = measure(async {
            read(1);
            read(1);
            read(2);
            record("UPDATE secret", &(), Duration::ZERO, false);
            read(1);
            record("SELECT 1", &(), Duration::ZERO, true);
            read(1);
            measure(async { read(1) }).await.1
        })
        .await;
        assert_eq!(nested.queries, 1);
        assert_eq!(nested.duplicate_reads, 0);
        assert_eq!(summary.queries, 7);
        assert_eq!(summary.sum_ms, 10.);
        assert_eq!(summary.slowest_ms, 2.);
        assert_eq!(summary.duplicate_reads, 1);
        assert_eq!(summary.max_distinct_reads, 2);
        assert_eq!(summary.failures, 1);
        assert_eq!(summary.groups[0].executions, 5);
        assert_eq!(summary.groups[0].operation, "SELECT");
        let wire = serde_json::to_string(&summary).unwrap();
        for secret in ["private", "secret", "token", "SELECT 1", "keys", "rpc"] {
            assert!(!wire.contains(secret));
        }
    }

    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn trace_bounds_events_and_never_records_sql_or_binds() {
        let (response, sample) = measure(observe(Some(("/path", "post", true)), async {
            for _ in 0..35 {
                record("SELECT secret", &"private", Duration::from_millis(2), false);
            }
            Ok::<_, ()>(axum::response::Response::builder().body(()).unwrap())
        }))
        .await;
        assert_eq!(
            response.unwrap().headers()["x-rahti-trace"],
            sample.trace.unwrap()
        );
        assert_eq!(sample.queries, 35);
        assert_eq!(sample.timeline.len(), 32);
        assert_eq!(sample.timeline[0]["durationMs"], 2.);
        let text = serde_json::to_string(&sample.timeline).unwrap();
        assert!(!text.contains("secret") && !text.contains("private"));
    }

    #[cfg(debug_assertions)]
    #[tokio::test]
    async fn redirects_are_distinct_from_a_successful_zero_query_render() {
        let (_, summary) = measure(observe(Some(("/private", "document", false)), async {
            Ok::<_, ()>(
                axum::response::Response::builder()
                    .status(303)
                    .body(())
                    .unwrap(),
            )
        }))
        .await;
        assert_eq!(summary.http_status, Some(303));
        assert_eq!(summary.queries, 0);
    }

    #[tokio::test]
    async fn reported_rows_distinguish_empty_unknown_and_nested_reads() {
        let (_, outer) = measure(async {
            record_rows(2);
            let (_, empty) = measure(async { record_rows(0) }).await;
            assert_eq!(empty.returned_rows, Some(0));
            record_rows(3);
        })
        .await;
        assert_eq!(outer.returned_rows, Some(5));
        assert_eq!(measure(async {}).await.1.returned_rows, None);
    }

    #[tokio::test]
    async fn explicit_scopes_track_overlap_failures_and_cancellation() {
        let (_, sample) = measure(async {
            let a = transaction(async {
                tokio::task::yield_now().await;
                Ok::<_, ()>(())
            });
            let b = transaction(async { Err::<(), _>(()) });
            let (first, second) = tokio::join!(a, b);
            assert!(first.is_ok() && second.is_err());
            let never = acquire(std::future::pending::<Result<(), ()>>());
            tokio::select! {biased; _=never=>panic!(), _=std::future::ready(())=>{}}
            acquire(async { Ok::<_, ()>(()) }).await.unwrap();
        })
        .await;
        let transactions = sample.transactions.unwrap();
        assert_eq!(transactions.peak_overlap, 2);
        assert_eq!(transactions.failures, 1);
        let pool = sample.acquisition.unwrap();
        assert_eq!(
            (pool.completed, pool.cancelled, pool.peak_overlap),
            (1, 1, 1)
        );
    }

    #[tokio::test]
    async fn bounded_detail_preserves_totals_across_concurrent_futures() {
        let sample = |n| {
            measure(async move {
                for id in 0..n {
                    tokio::task::yield_now().await;
                    record("SELECT ?", &id, Duration::ZERO, false);
                }
            })
        };
        let ((_, a), (_, b)) = tokio::join!(sample(2), sample(MAX_STATEMENTS + 1));
        assert_eq!(a.queries, 2);
        assert!(!a.truncated);
        assert!(b.truncated);
        assert_eq!(b.queries, MAX_STATEMENTS as u64 + 1);
        assert_eq!(b.max_distinct_reads, MAX_STATEMENTS);
    }
}
