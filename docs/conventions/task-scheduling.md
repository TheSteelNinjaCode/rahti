# Task Scheduling

Rahti's scheduler submits named work to `rahti::jobs::JobQueue` at a specified
time. It does not execute application logic itself: the background-job queue
continues to own payload decoding, capacity, retries, timeouts, observability,
and graceful completion.

A schedule follows its queue:

| The queue | A schedule's timers | After a restart | Several processes |
| --- | --- | --- | --- |
| in memory | process-local | start again from nothing | each submits its own copy |
| over a job store | marked in the store | an occurrence missed while stopped fires once | each occurrence is submitted once |

Nothing is configured for this. `Scheduler::new(queue)` over a queue started
with `Jobs::new().store(…)` keeps its marks in that store; see "Durable
Schedules" below.

## Define the Schedule

Install the background-job queue first, then build one scheduler for it during
`initialize_application`. A `#[job]` supplies its stored name and its payload,
so both stay checked by the compiler:

```rust
use std::{sync::OnceLock, time::{Duration, SystemTime}};
use crate::rahti::schedule::{Scheduler, SchedulerHandle};

use crate::jobs::{finish_import, refresh_index, send_summary};

static SCHEDULER: OnceLock<SchedulerHandle> = OnceLock::new();

pub fn start_schedule() {
    // No queue is installed during a static export, so no timer starts.
    let Ok(queue) = rahti::jobs::queue() else {
        return;
    };
    let scheduler = Scheduler::new(queue)
        .every(
            "refresh-search-index",
            Duration::from_secs(5 * 60),
            refresh_index::NAME,
            refresh_index::payload().expect("a payload"),
        )
        .expect("valid interval schedule")
        .daily(
            "send-daily-summary",
            8,
            30,
            send_summary::NAME,
            send_summary::payload("en".to_string()).expect("a payload"),
        )
        .expect("valid daily schedule")
        .once(
            "finish-import",
            SystemTime::now() + Duration::from_secs(60),
            finish_import::NAME,
            finish_import::payload(42).expect("a payload"),
        )
        .expect("valid one-shot schedule")
        .start();

    SCHEDULER.set(scheduler).expect("task scheduler configured once");
}
```

Schedule names are stable identifiers containing 1–64 ASCII letters, numbers,
`-`, `_`, or `.`. Names must be unique within one `Scheduler`. The target
job must already be registered on the supplied queue, so misspelled handlers
fail during startup rather than at the scheduled time. Payload serialization
also happens while defining the schedule. Each builder method returns
`Result<Scheduler, ScheduleError>`; the variants are `InvalidName(name)`,
`Duplicate(name)`, `UnknownJob(name)`, `InvalidInterval`,
`InvalidUtcTime { hour, minute }`, `InvalidLocalTime { hour, minute }`, and
`Serialize(error)`. `start()` panics on a scheduler with no schedules.

`rahti::jobs::queue()` returns `Err(EnqueueError::NotStarted)` when
`Jobs::install()` started nothing: during a static export, and in a binary
with no `#[job]`. Return before building the scheduler in that case, as the
example does.

The supported timing forms are:

- `every`: fixed delay, with the first occurrence one interval after the
  schedule is first seen;
- `daily`: every calendar day in the configured application timezone;
- `daily_utc`: every day at an explicit UTC hour and minute;
- `once`: one occurrence at a `SystemTime`, known at startup; a past instant
  runs promptly. Over a store the same instant never runs twice. A time that
  belongs to a record — a post's publish time, a
  reminder — is `enqueue_at` on the job instead, which a store keeps across a
  restart; see `background-jobs.md`;
- `every_allowing_overlap`: an explicit overlapping form for work designed
  to run concurrently.

Intervals must be greater than zero. Hours are 0–23 and minutes are 0–59.
`daily` snapshots the installed `APP_TIMEZONE` when the schedule is defined
and follows its daylight-saving rules. `daily_utc` is the explicit choice for
infrastructure work tied to UTC. Neither form reads the server's local
timezone. See `application-timezone.md`.

## Overlap and Backpressure

Recurring schedules prevent overlap by default. A schedule-specific unique key,
`schedule:<name>` in the queue's unique-key namespace,
is held while its prior job is queued, running, retrying, or backing off. If the
next occurrence arrives during that period, it is skipped and counted; it is
not delayed into an accumulating backlog.

Use `every_allowing_overlap` only when concurrent occurrences are safe and
the queue budget can absorb them. This choice does not make a handler
idempotent and does not lift the queue's capacity.

Scheduled dispatch never waits for queue space. A full queue skips that
occurrence and records it. This keeps a scheduler timer from becoming an
unbounded producer. Unknown, closed, or otherwise rejected dispatches are
recorded as failures.

When a process sleeps, stalls, or starts late, missed occurrences are
coalesced. Rahti schedules the next interval from the current observation time
rather than replaying every missed tick in a burst. A daily schedule that
sleeps through several days dispatches once on waking, and its next occurrence
is the first one after that moment. Over a memory queue, a daily occurrence
missed while the process is stopped is not replayed.

## Durable Schedules

Over a queue with a job store, each schedule has a mark in that store: the
instant it last fired, kept under the schedule's name. The store
`cargo rahti generate job-store` writes keeps marks in the `job_schedule`
table. A scheduler works from the mark, not from when its process started:

- **A restart resumes.** The next occurrence is counted from the mark. An
  hourly schedule that fired at 10:00 fires at 11:00 whether or not the
  process restarted at 10:40, and an interval longer than any one process's
  life still comes due.
- **Downtime is caught up once.** An occurrence that came due while no process
  was running fires when one starts. Several missed occurrences are one
  dispatch, and the schedule then waits a whole interval again.
- **Several processes submit one job.** Each process moves the mark before it
  submits, and only the one that moved it submits. The rest count the
  occurrence in `claimed_elsewhere` (`claimedElsewhere` in JSON) and wait for the next one. Three web
  replicas running the same schedule enqueue one daily job.
- **A schedule seen for the first time owes nothing.** Its mark starts at that
  moment, so a schedule added today does not fire for yesterday.
- **A one-shot is marked with its instant.** `once` at an instant that already
  fired does nothing on a later start or in another process. A different
  instant under the same name is a new occurrence, so an instant computed
  from the start time, such as `SystemTime::now() + delay`, runs on every
  start.

A schedule's name is its identity in the store. Renaming a schedule starts a
new mark and leaves the old row behind; changing its cadence keeps the mark,
and the next occurrence is counted from it.

The mark moves first and the job is enqueued second. A process that dies
between the two loses that one occurrence; nothing ever submits it twice. An
occurrence skipped for overlap or a full queue is still marked, exactly as a
memory schedule skips it. A store that cannot be read or written is recorded
as a failure and asked again after five seconds, and no occurrence is
submitted on a guess. The first failure is logged as an `error` that names the
schedule, repeats at most once a minute while it keeps failing, and the
recovery once as `info`; the failure counter counts every one.

A queue whose store was not ready at startup runs in memory (see "Before the
Tables Exist" in `background-jobs.md`), and a scheduler over it keeps
process-local timers like any memory schedule: occurrences fire, but missed
ones are not made up after a restart and each process submits its own copy.
Apply the job migrations before deploying a schedule that relies on its marks,
or start the queue with `.require_store()`.

## Shutdown

Each timer subscribes to Rahti shutdown before it starts. Shutdown stops future
dispatches immediately. `rahti::jobs::finish_shutdown()` first waits for all
schedulers to stop and only then closes and drains job queues, so a timer cannot
race the queue boundary. The scaffolded `src/main.rs` calls that function
after HTTP graceful shutdown and after a static export.

A test can stop only one scheduler with:

```rust
scheduler.shutdown().await;
queue.shutdown().await;
```

Always stop the scheduler before its queue. `Jobs::install()` starts no queue
during a static export, so a scheduler built from `rahti::jobs::queue()` does
not start there, and static rendering must not depend on scheduled side
effects.

## Observability

`scheduler.metrics()` returns process-local counters for:

- due occurrences;
- successfully enqueued jobs;
- occurrences skipped to prevent overlap;
- occurrences another process on the same store submitted first
  (`claimed_elsewhere`, always zero over a memory queue);
- occurrences skipped because the queue was full;
- other enqueue failures, and schedule-mark reads or writes a store refused.

Production events and development diagnostics use the `schedule` target and
include the stable schedule name, target job name, and job id when dispatch
succeeds. Payload values are never logged.

Metrics have fixed cardinality and reset on restart. Alert on queue-full and
dispatch-failure growth when scheduled work matters operationally.

## Deployment Boundary

Over a memory queue, every application process that starts a scheduler owns
an independent copy. With three web replicas, the same daily schedule
enqueues three jobs, and the overlap guard coordinates only within one
process. Run scheduling in exactly one designated replica, or give the queue
a store.

Over a job store, replicas sharing the database coordinate through the marks,
and a schedule survives restarts and downtime. On SQLite that is every
process on one machine; on Postgres or MySQL it includes several machines.
Clocks on those machines should agree to within the schedule's tolerance,
because each process decides an occurrence is due from its own clock.

Use a durable external scheduler when work needs cron or calendar
expressions, a replay of every missed occurrence rather than one, a
dead-letter queue, or an exactly-once business guarantee. Handlers must stay
idempotent in every arrangement, because a crash can happen after a side
effect and before acknowledgement.
