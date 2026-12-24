# Background Jobs

A job is work that runs after the response: sending a receipt, updating a
derived search index, calling an integration. It is a typed Rust function, run
by named workers with retries, timeouts, and graceful shutdown.

By default the queue is bounded and in memory. Give it a store and accepted
jobs live in the application's database, where they survive a crash and any
process on that database can run them.

## Write a Job

```bash
cargo rahti generate job send_receipt --params order_id:i64
```

This adds the function to `src/jobs.rs`, declares `pub mod jobs;` in
`src/lib.rs`, and makes sure workers start. A parameter with no type is a
`String`. The generator writes a bare `#[job]` whose body returns `Ok(())`.
It refuses a name that is not snake_case or is a Rust keyword, a name
`src/jobs.rs` already defines, a borrowed parameter type, and a project that
has a `src/jobs/` directory and no `src/jobs.rs`. `#[job]` on a function it
cannot run (a method, a generic or non-`async` function, a borrowed
argument) is refused as `RAHTI_JOB_FORM`. The result is an ordinary
function with an attribute:

```rust
use crate::rahti::job;
use crate::rahti::jobs::JobError;

#[job(attempts = 5, timeout_secs = 20)]
pub async fn send_receipt(order_id: i64) -> Result<(), JobError> {
    let order = load_order(order_id)
        .await
        .map_err(|error| JobError::retry(error.to_string()))?;
    let Some(order) = order else {
        return Err(JobError::discard(format!("order {order_id} no longer exists")));
    };
    deliver_receipt(&order)
        .await
        .map_err(|error| JobError::retry(error.to_string()))
}
```

Jobs live in `src/jobs.rs` or in files under `src/jobs/`. `#[job]` refuses to
compile anywhere else, because the build reads those files into the manifest
and a job outside them would run invisibly.

A job is `async`, takes owned parameters that implement `Serialize` and
`DeserializeOwned`, and returns nothing, `Result<(), JobError>`, or
`rahti::Result<()>`. Generics, `self`, borrowed parameters, and returned values
are compile errors that name the form to write: a parameter type that does
not serialize both ways is `RAHTI_JOB_ARGUMENT`, and a returned value is
`RAHTI_JOB_RETURN`.

| `#[job(…)]` option | Default | Meaning |
| --- | --- | --- |
| `name = "billing.receipt"` | the function's name | the stored name; 1–64 ASCII letters, numbers, `-`, `_`, or `.` |
| `attempts = 5` | the queue's, 3 | total attempts including the first |
| `timeout_secs = 20` | the queue's, 30 | limit on one attempt |
| `backoff_ms = 250` | the queue's, 250 | delay after the first failure, doubling |
| `max_backoff_ms = 30000` | the queue's, 30000 | largest delay |

The stored name is a contract with work already in the queue. Renaming a
function leaves stored jobs under the old name, where no handler will claim
them, so pin the old value with `name = "…"` before renaming a job in a durable
application. Two jobs sharing a name are a build error.

## Enqueue a Job

The attribute gives the function's name a second meaning. The name still calls
the function, so a test calls `send_receipt(7).await` directly, and
`send_receipt::` reaches the queue:

```rust
let order = save_order(input).await?;

crate::jobs::send_receipt::enqueue(order.id)
    .await
    .map_err(|error| rahti::Error::internal(error.to_string()))?;
```

A misspelled job, a missing argument, and a wrong type are compile errors on
this line.

| Call | Result |
| --- | --- |
| `send_receipt::enqueue(id).await` | `Result<JobId, EnqueueError>`, waiting for capacity on a memory queue |
| `send_receipt::enqueue_at(when, id).await` | the same, to run at `when`, a `std::time::SystemTime` |
| `send_receipt::enqueue_after(delay, id).await` | the same, to run once `delay`, a `std::time::Duration`, has passed |
| `send_receipt::enqueue_unique("key", id).await` | `Result<Option<JobId>, EnqueueError>`: `Ok(Some(JobId))`, or `Ok(None)` while a pending or running job holds `key` |
| `send_receipt::request(id)` | `Result<NewJob, EnqueueError>`, a value for a store to insert in a transaction |
| `send_receipt::payload(id)` | `Result<serde_json::Value, serde_json::Error>`, the stored arguments, for a schedule |
| `send_receipt::NAME` | the stored name, a `&'static str` |

`enqueue_unique` never waits: a full queue returns `EnqueueError::Full`. A
unique key is 1–128 bytes with no NUL byte; any other key returns
`EnqueueError::InvalidKey`. The remaining variants are `NotStarted`,
`UnknownJob(name)`, `Closed` once shutdown begins, `Duplicate` from `submit`
of a job whose unique key is held, `Serialize(error)`, and `Store(error)`.

Enqueue after the authoritative transaction commits. A fast worker may
otherwise observe state that later rolls back. With a store, enqueue inside the
transaction instead; see below.

## Run a Job Later

A job runs at a time of its own when it is enqueued with one:

```rust
use std::time::{Duration, SystemTime};

// At an instant: the publish time of a post stored as Unix milliseconds.
let publish_at = SystemTime::UNIX_EPOCH + Duration::from_millis(post.publish_at_ms as u64);
crate::jobs::announce_post::enqueue_at(publish_at, post.id).await?;

// After a delay.
crate::jobs::send_reminder::enqueue_after(Duration::from_secs(3_600), order.id).await?;
```

A time already past runs the job now. `request(id)?` takes the same two
choices as `.at(when)` and `.after(delay)`, which is how a job with a time is
also unique or joins a transaction:

```rust
let job = crate::jobs::announce_post::request(post.id)?
    .unique(format!("announce-post:{}", post.id))
    .at(publish_at);
crate::job_store::enqueue_in(&transaction, job).await?;
```

`enqueue_in` returns `Inserted::Accepted`, or `Inserted::Duplicate` when a
`.unique(…)` key is already held; match on it when the caller needs to know.
The transaction goes on either way.
It writes the row directly, so the queue's capacity bound does not apply to
it.

`rahti::jobs::queue()?.submit_now(job).await` hands the same value to a memory
queue without waiting, and `submit(job).await` waits for capacity there as
`enqueue` does; on a store both write it at once. A `.unique(…)` job is
never waited for, and one whose key is already held is `Ok(None)` from
`submit_now` and `Err(EnqueueError::Duplicate)` from `submit`.

- **Only a store keeps a waiting job across a restart.** A memory queue holds
  it in the process and drops it at shutdown, counted as abandoned, rather
  than run it at the wrong time. Use a store for a time that matters.
- **A waiting job counts toward `capacity`** and holds its unique key until it
  ends, in memory and in a store alike.
- **A stored job runs within one poll interval of its time**, one second by
  default.
- **Nothing cancels or moves a waiting job.** The handler decides: load the
  row, and return `Ok(())` when it no longer applies — the post was
  unpublished, or its publish time moved and another job now owns it. Store
  the time on the row and compare it there.

Retries count from the first attempt, not from the enqueue: a job due in a
week still gets every attempt and the usual backoff once it starts.

Do not put sessions, secrets, password material, access tokens, or unnecessary
personal data in a parameter. Pass an id and load the rest in the handler.
Payloads are not encrypted, and a store keeps them on disk until the job ends.

## Start the Workers

`initialize_application` starts the queue once, after the database and before
the router:

```rust
rahti::jobs::Jobs::new().install();
```

`install` starts workers for every `#[job]` linked into the binary and makes
this the queue `enqueue` reaches. With no jobs it starts nothing. During a
static export it also starts nothing, because rendering must not run side
effects. An `enqueue` with no installed queue returns
`EnqueueError::NotStarted`, whose message names this line. `install` returns
`Option<JobQueue>`, `None` when it starts nothing, and
`rahti::jobs::queue()` returns the installed queue or
`Err(EnqueueError::NotStarted)`. A queue with a store starts with
`install_checked().await` instead, which asks the store first; see "Before
the Tables Exist".

Configure the queue in code, because this is application policy:

```rust
use std::time::Duration;

rahti::jobs::Jobs::new()
    .workers(4)
    .capacity(1_024)
    .attempts(3)
    .backoff(Duration::from_millis(250), Duration::from_secs(30))
    .attempt_timeout(Duration::from_secs(20))
    .shutdown_grace(Duration::from_secs(30))
    .install();
```

Defaults are one worker, capacity 1,024 in memory and 10,000 in a store, three
attempts, 250 ms initial exponential backoff capped at 30 seconds, a 30-second
attempt timeout, a 30-second shutdown grace, and, in a store, seven days of
kept failures. `#[job]` options override the
attempt policy for that job. Every count or duration setter panics on zero, `backoff` panics
when the maximum is shorter than the initial delay, and `lease` panics below
one second.

A test reinstalls freely: the newest `install` replaces the previous queue,
which is what a test binary with one runtime per test needs.

## Durable Jobs

In a project with a database:

```bash
cargo rahti generate job-store
```

This writes five application-owned files and changes `src/lib.rs`:

| File | Purpose |
| --- | --- |
| `src/job_store.rs` | `SeaJobStore`, the adapter, and `enqueue_in` |
| `src/models/job.rs` | the `job` table's entity |
| `src/models/job_schedule.rs` | the `job_schedule` table's entity |
| `src/migrations/m…_000001_create_job.rs` | the migration that creates `job` |
| `src/migrations/m…_000002_create_job_schedule.rs` | the migration that creates `job_schedule` |

The migrations are named `mYYYYMMDD_…`, dated in UTC. The entities and the
migrations go to the directories `db.models` and `db.migrations` name in
`rahti.config.json`, `src/models` and `src/migrations` by default. The
generator refuses a project with no `db` object in `rahti.config.json` and
overwrites nothing: an existing file at any of the five paths stops it before
it writes the first.

`job` holds accepted work. `job_schedule` holds one row per recurring
schedule, the instant it last fired, which is what makes a schedule over this
queue survive a restart; see `task-scheduling.md`.

Apply the migration, and add a test that holds the adapter to the contract:

```rust
#[tokio::test]
async fn the_job_store_keeps_the_contract() {
    setup().await;
    rahti::jobs::conformance(&crate::job_store::SeaJobStore).await;
}
```

`conformance` needs an empty `job` table and panics on the first broken rule.
It leaves one `job_schedule` row named `rahti.conformance` behind and starts
from it on a later run.

With the store generated, `initialize_application` starts the queue checked:

```rust
rahti::jobs::Jobs::new()
    .store(job_store::SeaJobStore)
    .install_checked()
    .await
    .map_err(|error| StartupError::new("jobs", error.to_string()))?;
```

Workers wake at once for work this process accepts, and poll for the rest; set
the interval with `.poll_interval(…)`, one second by default.

### Before the Tables Exist

`install_checked` asks the store's `ready()` first, and waits five seconds for
an answer. `SeaJobStore` answers ready when the database is connected and both
the `job` and `job_schedule` tables exist; it reads the schema and touches no
row. A store that is not ready does not get durable workers that would fail on
every poll:

| The store at startup | `install_checked` | `queue.is_durable()` | `/ready` |
| --- | --- | --- | --- |
| ready | starts durable workers | `true` | `job-store` passes while `ready()` does |
| not ready | runs the queue in memory and logs one `warn` event, `job store not ready: <reason>; background jobs run in memory …` | `false` | `job-store` fails until the process restarts on a ready store |
| not ready, after `.require_store()` | starts nothing and returns `Err(JobStoreError)` | — | — |

The memory fallback keeps the site and its jobs working, with the memory
queue's limits: a crash loses accepted work, and a schedule's timers are
process-local. `queue.status().await` reports the startup reason as
`store_error`. Applying the migrations does not move a running process back
to its store; restart it. `/ready` keeps failing until then, so an
orchestrator does not route to a process that silently lost durability.

`.require_store()` is for a deployment where a job that must survive a crash
may not run in memory: startup then fails with a `StartupError` naming the
store. Only `install_checked` can ask the store, so `install()` panics when
`.require_store()` is set. `install()` with a store starts durable workers
without asking; `/ready` still runs the `job-store` check.

Code that writes jobs through the store directly, such as `enqueue_in` in a
transaction, branches on `rahti::jobs::queue()?.is_durable()`, and enqueues
with `crate::jobs::name::enqueue(…)` after the commit when it is `false`.

**Deploy the migrations first.** A release that adds the store applies the job
migrations with `db::migrate()` before the code that uses the store starts, or
starts on the memory fallback until the next restart. A project that migrates
on boot calls `db::migrate()` before `install_checked`.

What a store changes:

- **A crash loses nothing.** A job is committed before `enqueue` returns.
- **Several processes share one queue.** On Postgres or MySQL that includes
  several machines. On SQLite it means one machine.
- **A dead worker's job runs again.** A worker holds a five-minute lease and
  renews it while it runs. When the lease expires, another worker claims the
  job, and the interrupted attempt counts. Set the length with `.lease(…)`.
- **A retry survives a restart.** Backoff is a stored due time, not a sleep.
- **A failure stays for a week.** Failed and discarded jobs keep their last
  error for inspection, and the queue deletes them seven days after they
  ended. Set the time with `.keep_failures(…)`. Successful jobs are deleted
  at once.
- **Schedules survive too.** A `Scheduler` over this queue keeps its marks in
  the store, so a missed occurrence fires after a restart and several
  processes submit each occurrence once.
- **Shutdown does not drain.** Pending jobs simply stay stored. Running jobs get
  the shutdown grace, and the rest return to pending without spending an
  attempt.
- **`enqueue` does not wait.** At capacity it returns `EnqueueError::Full`,
  because the bound belongs to a shared table. The bound is checked before the
  insert, so concurrent callers can pass it by a few rows.

A job for a name this process has no handler for stays pending, so a rolling
deployment never fails work that only the other version can run.

### In the Same Transaction

A job and the write it follows can commit together. Nothing can then leave one
without the other, including a crash between them:

```rust
use sea_orm::TransactionTrait;

let transaction = crate::db::db().begin().await?;
let order = save_order(&transaction, input).await?;
crate::job_store::enqueue_in(
    &transaction,
    crate::jobs::send_receipt::request(order.id)?,
)
.await?;
transaction.commit().await?;
```

A rollback removes the job with the row. Workers find a job inserted this way on
their next poll.

### Another Store

`rahti::jobs::JobStore` is a small trait, and `Jobs::store` takes any
implementation. `ready()` has a default that answers ready; override it to
check what the store needs, cheaply and without side effects, because `/ready`
calls it on every probe. `MemoryJobStore` is the reference implementation and a test
double. `conformance` states the contract in executable form: the store is
ready, claiming is
atomic, a lease belongs to its owner, an expired lease moves on, unique keys
are held until a job ends, and a schedule's mark moves for exactly one of
several callers holding the same reading. `Arc<S>` is a store when `S` is, so
one value can back a queue and still be read by the code that started it.

## Failure and Retry

| The handler | Outcome |
| --- | --- |
| returns `Ok(())` | succeeded |
| returns `Err(JobError::retry(message))` | retried with capped exponential backoff |
| returns `rahti::Error` | retried |
| returns `Err(JobError::discard(message))` | discarded at once; `error.is_retryable()` tells the two apart |
| panics | contained, then retried |
| exceeds its timeout | dropped, then retried; its blocking work runs on (see "What a Timeout Stops") |
| uses every attempt | failed |

A stored payload that no longer reads as the function's parameters is discarded,
because it can never succeed. An added `Option` parameter reads as `None`, so it
accepts jobs stored before it existed.

The attempt timeout drops the handler's future, and a lost lease means another
worker may run the job beside this one, so external side effects may already
have happened. **Every retryable handler must be idempotent.** Use a database
uniqueness key, a provider idempotency key, or a recorded completion marker
based on the job's business identity. Error messages enter diagnostics, so keep
them useful and free of credentials and payload values.

### Say It Failed

A page that shows the work as "processing" has to be told when nobody will try
again. `context()` says whether this attempt is the last one, so record the
failure there and still return the error:

```rust
use crate::rahti::jobs::{self, JobError};

#[job(attempts = 3)]
pub async fn make_thumbnail(photo_id: i32) -> Result<(), JobError> {
    let made = draw(photo_id).await;
    if let Err(error) = &made {
        let last = jobs::context().is_some_and(|job| job.last_attempt);
        if last || !error.is_retryable() {
            photo::set_status(photo_id, "failed")
                .await
                .map_err(|error| JobError::retry(error.to_string()))?;
        }
    }
    made
}
```

A panic, a timeout and a worker that stops end an attempt before that line
runs. Where the job is stored, its row in `job` says `failed` in every case.

### What a Timeout Stops

Dropping the future stops the handler at its next `.await`, and with it every
future it was awaiting. It does not stop a thread: work handed to
`tokio::task::spawn_blocking` or `std::thread::spawn` runs to its end, and the
retry starts beside it. Blocking work that can outlive its attempt checks a
flag the attempt clears when it is dropped:

```rust
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cleared when the attempt's future is dropped: finished, failed or timed out.
struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

#[job(attempts = 2, timeout_secs = 30)]
pub async fn analyse(game: i64) -> rahti::Result<()> {
    let running = Running(Arc::new(AtomicBool::new(true)));
    let flag = running.0.clone();
    let best = tokio::task::spawn_blocking(move || search(game, &flag))
        .await
        .map_err(|error| rahti::Error::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    save(game, best?).await
}

/// Stops early once `running` is false, every few thousand steps.
fn search(game: i64, running: &AtomicBool) -> rahti::Result<Move> {
    // ...
}
```

`rahti::jobs::context()` returns an `Option`: inside a handler it is `Some`,
with the job id (a `JobId`, its text `id.as_str()`), stable name, one-based
`attempt`, `last_attempt`, and the request id that enqueued it, and anywhere else it is `None`. Background tasks do not
inherit the request's authentication session or authorization decision.
Authorize the write before enqueueing, and re-check mutable business rules in
the handler.

## Shutdown

Workers subscribe when they start. Once shutdown begins they reject new jobs and
finish the work they hold. A memory queue also drains what is queued. Work still
running at the grace deadline is aborted and counted as abandoned; in a store it
returns to pending.

Keep the grace below the time the service manager gives, which for Docker is
10 seconds unless `--stop-timeout` says more: a process killed before the
deadline returns nothing, and its stored job waits for the lease to expire.
A long stored job that carries on from what it already saved needs no more than
`.shutdown_grace(Duration::from_secs(3))`. With 30 seconds, `cargo rahti
restart` waits for it that long too.

The scaffolded web host lets HTTP drain and then calls:

```rust
rahti::jobs::finish_shutdown().await;
```

Every custom or native host does the same after `begin_shutdown` and HTTP
graceful shutdown. A test can call `queue.shutdown().await` to stop one queue
without stopping the process.

## Observability

During development, `cargo rahti status` reports
handlers, counters, stored counts, and the newest failures with their errors.
MCP `server_status` exposes job counters and failure codes.
`list_jobs` and `jobs` in `.rahti/manifest.json` give every job's parameters,
policy, source location, and the exact call that enqueues it.

`queue.metrics()` returns fixed-cardinality process counters for queued,
scheduled (memory jobs waiting for their time), active, succeeded, failed, retried, timed-out, panicking, and abandoned work. They reset
on restart and carry no user-controlled labels. `queue.status().await` adds
stored counts and recent failures, and never carries a payload.
`rahti::jobs::status().await` reads the installed queue's status, `None` when
none is running.

Production JSONL events and development diagnostics use the `jobs` target. They
include job id, registered name, attempt, duration, and originating request id.
Rahti never logs a payload. A store operation that fails (`claim`, `renew`,
`complete`, `reschedule`, `finish`, `release`, `purge`) is logged as an
`error` the first time, then at most once a minute while it keeps failing,
with `unloggedFailures` counting the ones in between, and once as `info` when
it succeeds again.

When the installed queue was given a store, `/ready` runs a check named
`job-store`; see `production-observability.md`. The name is Rahti's own, and
`with_readiness("job-store", …)` panics. Export counters through an approved internal metrics
collector; Rahti does not publish a metrics route.

## Operational Boundary

- Without a store, a process crash, forced deployment, or machine failure loses
  queued and active jobs. Use a store when an accepted job must survive.
- With a store, delivery is at least once, never exactly once.
- A store that is not ready at startup runs the queue in memory, with the
  memory queue's limits, unless `.require_store()` refuses to start.
- A job's own time is `enqueue_at` or `enqueue_after`, and a store keeps it.
  Recurring work is `rahti::schedule`: interval, local/UTC daily, and one-shot
  dispatch. Its timers are process-local over a memory queue and marked in
  the store over a durable one.
- There is no dashboard and no cancellation of a waiting or running job.
