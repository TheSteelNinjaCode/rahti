# Database

Rahti does not have a database layer. It has a place to put one, and wiring
that keeps it from drifting.

The database is [SeaORM 2](https://www.sea-ql.org/SeaORM/), and it is the
*application's* dependency. Neither `rahti` nor `rahti-macros`
depends on SeaORM. `rahti-build` wires the module files by filename
and reads Rust declarations separately for agent context. The application
owns the connection, entities, queries and migrations.

## Paginated queries

For a growing list, consider limiting the query before calling `.all()`.
For example, with a numeric `Id` column and a validated `page_size: u64`,
the next batch after `last_id` can use the same order as the first.

```rust
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};

let rows = Entity::find()
    .filter(Column::Id.gt(last_id))
    .order_by_asc(Column::Id)
    .limit(page_size)
    .all(conn)
    .await?;
```

Omit the cursor filter on the first request. Keep any authorization and
search filters on every request. See `application-design.md` for page sizes
and how to decide whether more rows exist.

`Column::Name.contains(text)` is a `LIKE`, in which a `%` or `_` that someone
typed matches anything. To search for the text itself, escape it:

```rust
use sea_orm::sea_query::LikeExpr;

let text = text.replace('!', "!!").replace('%', "!%").replace('_', "!_");
let named = Column::Name.like(LikeExpr::new(format!("%{text}%")).escape('!'));
```

## Turning It On

At scaffold time:

```text
cargo rahti new my-app --db sqlite      # or postgres, or mysql
cargo rahti new my-app --db             # bare --db is sqlite
cargo rahti new my-app                  # no database
```

The flag adds a database, so leaving it out is how you say no. Without it an
interactive run asks — defaulting to no, so pressing enter agrees with
omitting the flag — and a run with nowhere to ask takes the command line at
its word.

`cargo rahti upgrade --db` adds a database to a project that has none:

```text
cargo rahti upgrade --db sqlite
```

It writes `src/db.rs` and no table, records the backend in
`rahti.config.json`, and then finishes the job in the two files it never
regenerates: `sea-orm` and `sea-orm-migration` are appended to
`[dependencies]`, pinned to major version 2 with the feature for your backend
(`sqlx-sqlite`, `sqlx-postgres`, `sqlx-mysql`), and a `DATABASE_URL` is added
to `.env`.

Those two are additions, not rewrites. Everything else in the manifest stays
as it is — your dependencies, your versions, and a `--local` project's path
dependency — and everything else in `.env` stays where it was, with the
connection string above it. Nothing is added twice, so running the command
again changes nothing.

The modules and the connect call live in `src/lib.rs`. An unedited one is
rewritten with them. An edited one is left alone, and the command prints what
to add: `pub mod db;`, `pub mod migrations;` and `pub mod models;`, and
`db::connect_if_configured().await` in `initialize_application` before the
router is built.

For a backend other than SQLite the connection string is an example for an
account no server has, so it is written commented out: the application starts
without its database, says so, and pointing `DATABASE_URL` at your server is
the one step left. Left in place uncommented, the example is refused at
startup by name rather than tried. The same project also gains `sqlx-sqlite`
in `[dev-dependencies]` for both crates, because its tests run on a SQLite
file (see Testing); the application binary keeps its one driver. If the manifest
is in a shape the addition cannot read — a `[dependencies.rahti]` table, say —
it says so and prints the line for you to add.

`backend` decides one thing: which cargo feature the manifest needs. A
misspelling is refused by the build rather than defaulted, for the same reason
`css.engine` is — falling back to SQLite would wire a database nobody is
talking to, and falling back to none would leave `crate::models` undeclared
with nothing to explain it.

### Changing Backend

The backend is written in three places, and a switch changes all three:

1. `db.backend` in `rahti.config.json`.
2. The `sqlx-…` feature of both `sea-orm` and `sea-orm-migration` in
   `[dependencies]`: `sqlx-sqlite`, `sqlx-postgres` or `sqlx-mysql`. A
   project leaving SQLite also adds the test driver to `[dev-dependencies]`,
   which `cargo rahti upgrade` writes:

   ```toml
   sea-orm = { version = "2", default-features = false, features = ["sqlx-sqlite"] }
   sea-orm-migration = { version = "2", default-features = false, features = ["sqlx-sqlite"] }
   ```

3. `DATABASE_URL` in `.env`. A SQLite path is relative to the directory the
   server runs in: `sqlite://./app.db?mode=rwc`.

`cargo rahti check` refuses a project whose `[dependencies]` do not enable the
driver `db.backend` names (`[db-backend]`). Raw SQL written for one engine's
`DbBackend` is not translated: search for `DbBackend::` and change it with the
rest.

There is no connection string in `rahti.config.json`. That file is committed
and a connection string is a credential. The URL is read from `DATABASE_URL`.

## Layout

```text
src/
├── db.rs                                  the connection — yours
├── models/
│   ├── mod.rs                             generated — do not edit
│   └── invoice.rs                         one file per table — yours
└── migrations/
    ├── mod.rs                             generated — do not edit
    └── m20260101_000001_create_invoice.rs one file per change — yours
.env                                       DATABASE_URL — gitignored
```

A new project has `src/db.rs` and no tables: the scaffold writes no entity and
no migration, so `invoice.rs` above stands for the first table you add. The
build creates both directories and their `mod.rs` files.

Both directories are **flat**. A table name is a flat namespace — there is no
`users::billing` table — and a subdirectory is refused by the build rather
than quietly given a module path the database has no counterpart for. A file
stem becomes a module name, so it is lowercase ASCII letters, digits and `_`, does not
start with a digit, and is not a Rust keyword; the build refuses any other
name. A file whose name starts with `.` is ignored.

## What the Build Generates

`rahti-build` writes two files, from the contents of the two directories, on
every build. Neither is edited by hand.

**`src/models/mod.rs`** declares every entity file. Saving
`src/models/invoice.rs` is the whole of making `crate::models::invoice`
exist.

**`src/migrations/mod.rs`** declares every migration file *and* writes
the `Migrator`:

```rust
pub struct Migrator;

impl ::sea_orm_migration::MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn ::sea_orm_migration::MigrationTrait>> {
        vec![
            Box::new(m20260101_000001_create_invoice::Migration),
        ]
    }
}
```

This is the one that matters. SeaORM's migrator is normally a `Vec` you
maintain by hand, and a migration written but never pushed into it is the
quietest failure available: the file is there, the table is not, and nothing
anywhere says why. Generated from the directory, that state cannot be reached.

Order is filename order, and filename order is application order. **Name a
migration for the moment it was written** —
`m20260101_000001_create_invoice.rs`
— so the two agree.

Both directories are created if missing, because `src/lib.rs` declares the
modules unconditionally once a project has a database.

### Keeping the Files in Another Directory

`db.models` and `db.migrations` in `rahti.config.json` name the directories
the entity and migration files are in, relative to the crate root; they are
`src/models` and `src/migrations` unless changed:

```json
"db": {
  "backend": "sqlite",
  "models": "src/data/entities",
  "migrations": "db/changes"
}
```

The two generated files stay at `src/models/mod.rs` and
`src/migrations/mod.rs`, and declare each file with a `#[path]` to where it
is. Nothing else changes: `src/lib.rs` keeps `pub mod models;` and
`pub mod migrations;`, an entity is `crate::models::invoice`, and the
migrator is `crate::migrations::Migrator`. Write no `#[path]` by hand.
`cargo rahti generate job-store` writes into the configured directories.

## Reaching the Connection

```rust
use crate::db::db;
use crate::models::invoice;

let rows = invoice::Entity::find().all(db()).await?;
```

`db()` is a process-wide `OnceLock<DatabaseConnection>`, installed by
`db::connect_if_configured()` before the listener binds when `DATABASE_URL`
is configured; a blank value counts as absent. A deployment can start without the variable, which lets its
owner choose and add their connection string later; database-using pages and
RPCs must check `db::is_connected()` and return a useful unavailable state
instead of calling `db()` while no connection exists.

It is a global rather than a handler argument because **Rahti handlers take no
state**. A `page()` is a plain function, an `#[rpc]` is a plain function, and
the generated router calls `Router::new()` with no state type — so there is
nowhere for a pool to be threaded through. This is not a workaround:
`DatabaseConnection` is an internally-pooled handle that is cheap to clone and
meant to be shared.

`src/db.rs` is yours. Pool size, statement timeouts, a read replica — they go
there.

On PostgreSQL and MySQL every statement crosses a network, and `connect_to`
sets the pool for that. `min_connections(4)` keeps four connections open, so
a page that sends four reads together does not wait while they are opened.
Each running copy of the application holds that many: lower it where the
server allows few, and raise it to the most reads one page sends at once.
The pool asks a connection whether it still works only when it sat idle for
a minute, with `before_acquire`. SQLx asks before each use by default, which
adds a trip to every query. A connection the server closed sooner than that
fails one query: lower the minute where a proxy closes idle connections
early.

On SQLite, `connect_to` turns on write-ahead logging (`PRAGMA
journal_mode=WAL`) once it has connected. In the default rollback-journal
mode every reader waits behind each commit, and an application that writes on
every request runs several times slower for it; with WAL, reads go on while
a write commits. The mode belongs to the database file, which then keeps
`-wal` and `-shm` files beside it: copy all three, or back up with
`VACUUM INTO`. Each connection waits up to five seconds for a lock before a
write fails with `database is locked`.

SQLite lets one connection write at a time, and each commit waits for the
disk, so many small writes are slow however fast the disk is: about 1,300
single inserts a second in a release build, against 30,000 rows a second sent
100 to an `insert_many`. Put rows that arrive together in one statement or one
transaction first. An application that must commit many small writes can let
the disk catch up later, for about six times as many, and keep waiting writers
from taking every connection the readers need:

```rust
use sea_orm::sqlx::sqlite::SqliteSynchronous;

// In `connect_to`, beside `min_connections`.
options.max_connections(4);
options.map_sqlx_sqlite_opts(|sqlite| sqlite.synchronous(SqliteSynchronous::Normal));
```

A power failure can then lose the last commits, though it never damages the
file and a crash of the application loses nothing. Leave it out where an
answered request is a promise: payments, or work queued with `job-store`.

**Work the processor between queries off the request's thread.** A used
connection goes back to the pool in a task of its own, which waits while the
same thread computes. On SQLite's pool of one, a password hash, a large parse
or an image resize written after a query stops every other query in the
application until it ends: twenty sign-ins at once then take turns, each for
as long as one hash. Wrap it in `tokio::task::spawn_blocking(…).await?`.

## Transactions

Writes that belong together commit together:

```rust
use sea_orm::{SqliteTransactionMode, TransactionOptions, TransactionTrait};

let transaction = crate::db::db()
    .begin_with_options(TransactionOptions {
        // SQLite's; PostgreSQL and MySQL ignore it.
        sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
        ..Default::default()
    })
    .await?;
let last = last_number(&transaction, project_id).await?;
insert_invoice(&transaction, project_id, last + 1).await?;
transaction.commit().await?;
```

A transaction dropped before `commit`, by a `?` for example, is rolled back.

- **Everything inside goes through `&transaction`.** A call to `db()` there
  asks the pool for a second connection. SQLite's pool has one unless
  `max_connections` says otherwise, so the handler waits for itself and fails
  after 30 seconds with `Connection pool timed out`. A helper that is called
  inside a transaction takes `&impl ConnectionTrait`. A larger pool on any
  database runs out the same way under load.
- **One that reads before it writes begins `Immediate`.** `begin()` takes
  SQLite's write lock at the first write. On a pool of several connections,
  when another request writes at the same time, that write fails at once with
  `database is locked`: the five seconds do not apply to it. `begin()` is
  enough on the one connection of the default pool, and for a transaction
  whose first statement writes.
- **The transaction does not stop two requests on PostgreSQL or MySQL from
  reading the same last number.** A unique index does: the second insert
  fails, and the handler answers 409 or tries again. Add the index on every
  database.
- **On PostgreSQL a failed statement ends the transaction.** Every later one
  is refused, and `commit()` rolls back **and returns `Ok`**: what was
  written is gone with no error. Never catch an error inside a transaction
  and go on. Insert what may already exist with its conflict named, as under
  "Validation Is Still Yours", or return the error and start again.
- **A state that changes once changes with its condition in the `UPDATE`**:
  filter on the status that was read, and `rows_affected == 0` means someone
  else was first. A check before the write lets both through.
- **Import `ExprTrait` inside the function that needs it.** For a whole file
  it makes `max` and `min` on an integer ambiguous (`E0034`).
- **Nothing slow happens inside**: no request to another service, no file, no
  hashing. On SQLite every other query waits for it.

A job that follows the write joins the transaction; see "In the Same
Transaction" in `background-jobs.md`.

## Adding a Table

Four steps, always the same. Copy the two files below rather than writing
from memory; they are the complete worked example.

**1. The migration**, in `src/migrations/mYYYYMMDD_NNNNNN_<what>.rs`:

```rust
use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Invoice::Table)
                    .if_not_exists()
                    .col(pk_auto(Invoice::Id))
                    .col(string(Invoice::Reference))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Invoice::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Invoice {
    Table,
    Id,
    Reference,
}
```

Write `down`. A `down` you never run costs a minute; the one time you need it
you need it badly.

The `DeriveIden` enum stays beside the migration rather than being shared with
the entity. It describes the table *as it was at this version*, and a later
migration that renames a column must not change what an earlier one did.

**2. The entity**, in `src/models/<table>.rs`, named in snake_case after the
table:

```rust
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, Serialize, Deserialize)]
#[sea_orm(table_name = "invoice")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub reference: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
```

`Serialize` and `Deserialize` are not optional in practice: they are what let
an `#[rpc]` return `Model` directly, so there is no second struct to keep in
step with the table.

**The entity does not create the table.** Nothing is checked against the
live database at startup or build time. An entity that
disagrees with the schema compiles cleanly and fails on the first query. The
migration is the schema; the entity is how Rust talks to it.

**3. Nothing.** Both `mod.rs` files regenerate on the next build.

**4. A test.** See below.

## Migrations Are Not Automatic

`db::migrate()` exists and is never called by `db::connect_if_configured()`.

A framework that changes your schema because you started the server is the
same class of surprise as one that downloads a compiler you did not ask for,
and the production version of that surprise is much worse. Call it
deliberately — from `initialize_application` behind an argument or an
environment check, or from a test.

The one defensible exception is a demo whose database is a throwaway SQLite
file a fresh clone does not have — where the point is that `cargo run` works
on the first try — and its `initialize_application` should say so in a
comment.

## Errors

`DbErr` needs no conversion:

```rust
#[rpc]
pub async fn list() -> Result<Vec<invoice::Model>> {
    Ok(invoice::Entity::find().all(db()).await?)
}
```

`rahti::Error` implements `From<E>` for every
`E: std::error::Error + Send + Sync + 'static`, so a
database failure becomes a 500 the moment it is returned. Its message reaches
the client only in development mode; otherwise the response carries the
generic server-error text. See `error-handling.md`. Nothing was written to
make this work.

Use a real status where you have one. A missing row is a 404, not a 500:

```rust
let existing = invoice::Entity::find_by_id(id)
    .one(db())
    .await?
    .ok_or_else(|| Error::new(StatusCode::NOT_FOUND, "no invoice with that id"))?;
```

A `page()` returning `Html` has no way to report a failure. Either return
`rahti::Result` so the nearest `error.rs` catches it, or decide what an
unreachable database renders — an empty list is often the honest answer.

## Validation Is Still Yours

A database that would accept an empty string is not a reason to store one.
Use `rahti::Validator` in the `#[rpc]` before the query. Invalid typed input
returns a structured 422 response; see `validation.md`. Keep database
constraints for invariants such as uniqueness because two valid requests can
still race after an application-level check.

**A row made on first use** is two statements, and two first requests both
find nothing. Insert it with the conflict named, then read it:

```rust
use sea_orm::sea_query::OnConflict;

player::Entity::insert(player::ActiveModel { name: Set(name.to_string()), ..Default::default() })
    .on_conflict(
        OnConflict::column(player::Column::Name)
            // The primary key, which MySQL's form of this needs.
            .do_nothing_on([player::Column::Id])
            .to_owned(),
    )
    .exec_without_returning(db())
    .await?;
let player = player::Entity::find().filter(player::Column::Name.eq(name)).one(db()).await?;
```

The column is one with a unique index. A plain `insert` answers the slower
request with a 500, `UNIQUE constraint failed`.

## Testing

SQLite needs no server, so a whole suite runs against a real engine. Connect
once for the test binary:

```rust
async fn database() {
    static READY: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

    READY
        .get_or_init(|| async {
            let path = std::env::temp_dir().join("my-app-tests.db");
            let _ = std::fs::remove_file(&path);

            let url = format!("sqlite://{}?mode=rwc", path.display());
            crate::db::connect_to(&url).await.expect("a test database");
            crate::db::migrate().await.expect("the migrations");
        })
        .await;
}
```

**Use a file, not `:memory:`.** This is the trap, and it costs an hour if you
walk into it. The connection is a process-wide static, but every
`#[tokio::test]` builds its own runtime and drops it when the test ends — so
the pool that opened the database belongs to a runtime that is gone by the
time the next test runs. An in-memory database exists only while something is
connected to it, so it disappears with that runtime and every later test fails
with `no such table` on a table the migration certainly created. Worse, the
tests pass one at a time and fail together, which reads like a bug in the code
under test.

Delete the file on the way in, not on the way out: a test binary has no
reliable teardown, and starting from nothing is what makes a run repeatable.

`connect_to` is a no-op once a connection is installed, so calling the setup
from every test is safe.

Call the setup from the request helpers rather than from each test — pages
that touch the database are reached by tests that are not about the database
at all.

With each table, add a round-trip test: insert through the entity and read
the row back. An entity that disagrees with its migration fails here, on the
first query, instead of in a page.

```rust
#[tokio::test]
async fn the_invoice_table_round_trips() {
    use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait};

    use crate::models::invoice;

    database().await;

    let saved = invoice::ActiveModel {
        reference: Set("INV-1".to_string()),
        ..Default::default()
    }
    .insert(crate::db::db())
    .await
    .expect("the insert");

    let found = invoice::Entity::find_by_id(saved.id)
        .one(crate::db::db())
        .await
        .expect("the query")
        .expect("the row");

    assert_eq!(found.reference, "INV-1");
}
```

## Security

- `DATABASE_URL` lives in `.env`, which is gitignored. Nothing is committed in
  its place — the environment reference at
  <https://rahti.tsnc.tech/docs/environment> says what a clone has to supply,
  so there is no second copy of it to go stale.
- A real environment variable always beats the file. `src/db.rs` reads `.env`
  without overriding what is already set, so a deployment that exports
  `DATABASE_URL` cannot be silently redirected by a stale file on the same
  machine.
- SeaORM parameterises queries. If you drop to raw SQL, bind values — do not
  format them into the string.
- What a page renders is escaped by `html!` regardless of where the value came
  from. A row read from the database is not trusted markup; `Html::from_raw`
  is still the only way to say otherwise, and a database is a poor reason to
  say it.

## Database query evidence

To count queries, reproduce **one** operation on the instrumented development
server. In `cargo rahti context /orders --json` select the matching
`database.samples` entry and check `last.httpStatus` before `last.queries`.
A sign-in redirect can hide the work. Missing samples mean unknown. The
short report's `database.queries` counts source candidates only.

For example, if five parent rows cause six queries, repeat with ten rows.
Eleven queries suggest a read per parent. Confirm the call in `--full`,
inspect its filter and permissions and try a bounded batch. Compare both
result sets and query counts at the same fixture size. A `query-in-loop`
finding alone cannot establish that the loop ran. See "Comparing database
runs" for saving a baseline and "Database performance" in `diagnostics.md`
for the measured notes.

After a build, open the page, exercise its RPCs, then read
`cargo rahti context /orders`. It starts with the queries most worth a look;
see "Findings" in `configuration-and-tooling.md`. With `--full`, or `"full":true`
in MCP route context, the `database`
object separates static `candidates` from measured `samples`. A candidate
names a file, function, line and awaited method, and `calledFrom` when a
helper sends it. `inLoop` marks lexical loop nesting and `concurrent` a
query inside a `join!`. An entity module is a
source hint. `allWithoutLimit` means the visible chain has no explicit
`.limit()`, and `wholeTable` that it has no filter either;
`sometimesNarrowed` says that only a branch adds one. `sequential` lists
reads that wait for each other and need not, and `splitWrites` writes that
commit one by one. Aliases, raw SQL and dynamically built filters can
hide work or bounds. The index covers the route's files and the functions
they await, including
branches and RPCs that might never run. Never infer a query count from it.

The application owns the metric callback. To instrument a custom
`src/db.rs`, install it after connecting, before sharing the connection.
If a callback is already installed, forward from it instead of replacing it.

```rust
#[cfg(debug_assertions)]
let connection = {
    let mut connection = connection;
    if rahti::database_metrics::enable() {
        connection.set_metric_callback(|info| {
            rahti::database_metrics::record(
                &info.statement.sql,
                &info.statement.values,
                info.elapsed,
                info.failed,
            );
        });
    }
    connection
};
```

### A database that is further away

A database on this machine answers in well under a millisecond, and one in
another region in tens. Reads that wait for each other then add up, which a
local run does not show. Measure a page as if the database were 50 ms away:

```text
cargo rahti profile /orders --db-delay 50
```

Each connection the pool hands out waits that long, on the running
development server and only until the profile ends. `database.requests` lists
what ran, slowest first: `trips` counts the waits, `inARow` how many of them
waited for an earlier one, and `withoutDelayMs` what is left of `elapsedMs`.
Lower `inARow` by sending independent reads with `tokio::try_join!`. The
statements of one transaction use one connection and count as one trip, so a
long transaction costs more on a real network than it shows here.

Use `--browser-session` or `--sign-in` for a private page, as
`cargo rahti status --visit` does; see "Visiting Pages" in `diagnostics.md`.
What is measured under the delay is not added to the server's other samples.

The delay is a call in the pool's options in `src/db.rs`. A project whose
file was edited adds it, with `sqlite` or `mysql` in the method's name on
those backends:

```rust
options.map_sqlx_postgres_pool_opts(|pool| {
    pool.before_acquire(|_, _| {
        Box::pin(async {
            rahti::database_metrics::simulated_trip().await;
            Ok(true)
        })
    })
});
```

`before_acquire` holds one function: put the call into the one that is there.
Outside a profile, and in a release build, it returns at once.

### What a sample holds

In a debug build with development enabled, each manifest page pattern
has separate document, navigation, POST and dispatched RPC samples.
For a registered job handler, look in `server.database.samples` from
`cargo rahti diagnose --full`. Request work includes middleware and
layouts. Worker polling, detached tasks, cancelled handlers and work
after response creation can be absent. The server keeps the last completed
sample and count for up to 128 groups in memory. Restarting or applying
a template patch clears them. Missing instrumentation or samples mean
unknown. Zero means no observed callbacks, with partial coverage.

- Check `last.httpStatus` on requests. A redirect to sign-in can have
  zero queries without running the page. Jobs have no HTTP status.
- `last.queries`, `failures`, `sumMs` and `slowestMs` describe completed
  callbacks. Timings can overlap and exclude pool acquisition on the
  SQLx SQLite path. Unprepared SQL can bypass the callback. These figures
  cannot establish row counts, engine time or lock waits.
- To locate a callback in a traced RPC, wrap the awaited operation with
  `rahti::database_metrics::at_site(async { invoice::Entity::find().all(db()).await }).await`.
  The timeline's `site` identifies the wrapper's Rust file and line. Place
  the wrapper around one query for precise attribution. See testing.md
  "Runtime dependency traces". Unwrapped operations can lack a site.
- To report result sizes, call `rahti::database_metrics::record_rows(rows.len())`
  once per successful read inside a measurement scope. `returnedRows` sums
  only those lengths. Zero means an empty reported result. An absent field
  means no lengths were reported. Compare equivalent instrumentation.
- `groups` lists up to eight statement shapes by cumulative duration.
  `firstQuery` is the execution ordinal within that sample only.
  Grouping compares exact SQL text. Only counts, timings, ordinals and
  operation categories are reported. No SQL, bind values, hashes or rows
  are saved. Detail covers the first 512 callbacks, statements up to
  16 KiB and bind debug output up to 4 KiB. Check `truncated`.
- Successful statements starting with SELECT are compared using temporary
  keyed hashes of SQL and formatted binds. A non-SELECT or failed callback
  resets read comparison. `duplicateReads` counts repeated pairs and
  `maxDistinctReads` is the largest number of different bind sets for
  one SELECT in such a run. Transaction boundaries, volatile functions,
  and concurrent writes can make repeated reads necessary.

For a deterministic test, seed a file database first. Measure only the
operation under test, with the callback installed and development enabled.

```rust
let (rows, sample) = rahti::database_metrics::measure(
    invoice::Entity::find().all(crate::db::db())
).await;
let rows = rows.expect("read invoices");
assert_eq!(sample.queries, 1);
assert_eq!(sample.failures, 0);
```

Repeat with increasing input sizes. Check identical results and ordering
before comparing counts. Compare runs on the same backend, authorization
scope and cache state. See diagnostics.md "Database performance".

## Generate a table

In a database project, run these commands at the application root.

```text
cargo rahti generate table invoice reference:string:unique amount:i64 paid:bool note:text:nullable
cargo check
cargo test --lib table_invoice
cargo rahti inspect table invoice --json
cargo rahti db verify --json
```

The generator writes a flat entity, a dated create migration with a down
method, and a round-trip test registered in the test collector. The id
is an auto-incrementing i32. Use snake_case names and the types string,
text, i32, i64, f64 or bool. Use nullable for Option and unique for a
single-column constraint. Choose string for a unique string. The generator
refuses duplicate fields, existing files, migration order conflicts and
paths outside the project. Check for a differently named model of the same
table first. It leaves serialization, foreign keys, relations, public wire
types and application validation to the author. Review the migration before
applying it to any persistent database.

## Load a data file

Rows an application ships with, a catalog, a list of countries, are loaded by
a migration, so every database gets them once, in order with the changes
around them. Write the file as a JSON array of objects, one to a row, and run:

```text
cargo rahti generate data country data/countries.json --key iso_code
cargo check
cargo test --lib load_countries
```

`country` is a table that has an entity. `--key` names the column that tells
one row from another: required, text or a whole number, and in the file. A
key of the file is the column of that name, written `iso_code` or `isoCode`.

Capitals and the spaces around it do not make a text key a different one:
`Pocket` and `pocket ` are refused as the same row, inside the file and
against the table, also on a database that would store both. A blank key is
refused. Every other sign counts: `arrow-up` and `arrowup` are two rows. What
the database itself takes as equal is refused against the table as well, such
as `Leon` and `León` on MySQL.

The whole file is checked before anything is written, and each problem names
its row, counted from 1:

```text
error: data/countries.json has 2 problem(s). Nothing written.
  row 14: `isoCode` "FR" is also row 3
  row 90: `area` is "wide", not a f64
```

It loads `String`, `i32`, `i64`, `f64` and `bool` columns, and the `Option` of
each. Text longer than the entity's `column_type` allows is refused; without
one the command cannot know, and a MySQL `string` column holds 255
characters. Nothing is left out unnamed: a key with no column and a required
column with no value are both refused until the command says what to do with
them, and an optional column left empty is named in a note.

- `--set created_at=1700000000000` gives every row the same value. Repeat it
  for another column.
- `--skip source,notes` leaves out keys of the file, or columns the database
  fills in by itself.
- `--link` puts a key in the table it belongs to; see "Linked tables" below.
- `--exact` loads text keys that differ only in that as two rows. Use it
  when both are meant, or when the table is too large to read every key of:
  without it the migration reads the whole key column once.

The command writes a migration and a test of it, and both are yours to edit.
The migration:

- compiles the file into the program, so a deployment needs no data beside it;
- refuses to run when the table already holds one of the keys, naming it as
  the table and the file each write it;
- inserts in one transaction, a hundred rows to a statement or fewer when they
  are large, so a failure part way leaves no row behind;
- removes the rows with the file's keys when it is rolled back, so make the
  key a unique column where the application adds rows as well;
- names the table's columns itself and does not use the entity, which changes
  with the table while a migration must keep doing what it did.

The test brings a database of its own to the migration before this one, loads
the file, sees a second load refused, and rolls back. It runs on SQLite until
you name a server; see "Generated tests on PostgreSQL or MySQL".

**Commit the file with its migration and leave both alone once the migration
has run anywhere.** A database that has run it never reads the file again, so
an edit reaches new databases only. Load later rows from a file of their own,
and correct loaded rows with a migration that updates them.

### Linked tables

One file can fill the tables around the loaded one. `--link` names where a key
that is not a column belongs, as `key=table.column`:

```text
cargo rahti generate data icon data/icons.json --key name \
    --link category=category.name \
    --link keywords=icon_search.keywords --lines keywords
```

The entities say how the two tables meet, and the command prints what it chose
with the number of rows. An id column is found by a `belongs_to` relation or by
its name, `category_id` for the table `category`. A relation to another column
than the id keeps that column's value.

| The tables | What the migration does |
| --- | --- |
| `icon` has a `category_id` | Looks the value up in `category` and keeps its id in the row. |
| `icon_category` has an `icon_id` and a `category_id` | Looks up each value and adds a row to `icon_category`. The key holds one value or a list. |
| `icon_search` has an `icon_id` | Adds the value to `icon_search`. A list adds a row for each value. |

- A row to look up has to be there before this migration runs, from an earlier
  one. A value the table does not hold, or holds twice, refuses the load by
  name before anything is written. `--link` does not add the missing row.
- When the tables meet in more than one way, a row that has to name the loaded
  one is added to its table. One that only may, a `tag` with an optional
  `icon_id`, is looked up. Read the line the command prints before you go on.
- `--lines keywords` stores a list of strings as one text, a value to a line.
  It works for a column of the loaded table as well.
- `--set icon_category.added_at=1700000000000` and `--skip icon_category.note`
  settle the other columns of a table a link adds rows to.
- A key that is absent or `null` in a row links nothing. The command says how
  many rows that is. One kept in a required column is refused instead.
- Rolling back removes the loaded rows with every row of those tables that is
  linked to them, also one added later. Rows that were looked up stay.

What a link cannot say is refused with the reason: two tables that both join
the pair, two keys for one table, a row that points at another row of the same
file. Leave such a key out with `--skip`, add the field to the migration's
`Row`, and write the insert at the end of the same `up`, and its delete first
in `down`. It is all one transaction, so a failure there undoes the rows too.

For a file over 32 MiB, or one that arrives while the application runs, use a
job that reads it in parts; see `background-jobs.md`.

## PostgreSQL schema verification

Run `cargo check` to refresh the manifest, then `cargo rahti db verify postgres --json`
from a PostgreSQL project. Install PostgreSQL 11+ client and server tools.
Export a simple database name as `PGDATABASE`. Set `PGHOST`, `PGPORT` and
`PGUSER` for your test server and use a libpq password file when needed.
Use an account with permission to read the catalog. For example, in PowerShell,

```powershell
$env:PGHOST = "localhost"
$env:PGDATABASE = "orders_test"
cargo rahti db verify postgres --json
```

This explicit CLI command runs a fixed catalog query through `psql` in a
read-only transaction. It does not load the application, read its .env,
run migrations, query application rows or prompt for a password. The output
contains schema names, columns and index metadata. The selected database is
real (`isolated: false`). No connection string belongs in the command.

The comparison covers ordinary and partitioned tables in public, excluding
child partitions and seaql_migrations. It checks columns, primary key
membership, nullability, common Rust type mappings, and declared indexes
and uniqueness. Included index columns are excluded from keys. Look at
`gaps` for ambiguous schemas, custom types and raw migration statements.
A clean report cannot prove defaults, relationships, precise numeric limits,
or other schemas. A difference exits nonzero.

## Isolated verification and query plans

For suspected schema drift, run `cargo rahti db verify --json` in a trusted
test checkout. Inspect `differences` and `gaps` against the model and migration.
This probe checks an isolated migrated schema. To investigate a deployed
PostgreSQL schema, read "PostgreSQL schema verification" first.

The test module `src/tests/db_probe.rs` belongs to the application. If it is
absent, run `cargo rahti generate db-probe`. The default fixture test uses an empty scratch database. For SQLite
verification and lookup plans the CLI runs the filtered
library test using the project's dependencies and its own Migrator on
a new SQLite file. This executes application Rust and migrations, so use
a trusted project whose migrations use the supplied connection. The probe
does not start the application or read DATABASE_URL. It uses SQLite even
when the application uses Postgres or MySQL. Read engine and
configuredBackend separately. A backend-specific migration can fail here.

### Generated tests on PostgreSQL or MySQL

SQLite takes what another engine refuses: text longer than its column, `é`
beside `e` in a unique one. The tests that `generate table` and
`generate data` write run on a server when the shell names one:

```powershell
$env:RAHTI_TEST_DATABASE_URL = "postgres://tester@localhost:5432/postgres"
cargo rahti check
```

```powershell
$env:RAHTI_TEST_DATABASE_URL = "mysql://root@127.0.0.1:3306"
cargo rahti check
```

Each of these tests creates a database named `rahti_test_` and a number, runs
in it and drops it, also when the test fails. It touches no other database.
Name a test server all the same, with an account that can create databases.
Keep the address in the shell and out of the project, and use the engine the
project is configured for, whose driver is compiled in.

A test of your own does the same with `super::db_probe::isolated`, which has
every migration applied, or `empty`, which has none:

```rust
#[tokio::test]
async fn a_name_is_taken_once() {
    super::db_probe::isolated(async |db| {
        // Query through `db`.
    })
    .await;
}
```

The rest of the suite, which goes through `crate::db::db()`, runs on the
SQLite file `setup()` connects, and so do the commands below.

### Commands

- `cargo rahti db verify --json` compares model declarations with the
  migrated tables and shows SQLite column and index metadata. It exits
  nonzero for detected differences in tables, columns, primary key membership,
  non-key nullability, supported type families and missing declared indexes
  or uniqueness. Inspect gaps for unknown Rust types or ambiguous schemas.
  No detected difference proves only the checks performed. This does not
  check deployed schema, key order, defaults, every constraint or exact
  numeric precision. Deliberate extra tables or columns also need review.
- `cargo rahti db explain invoice reference --json` plans a synthetic
  SELECT of all columns with bound equality predicates for the supplied
  identifiers (one to sixteen). For a scan the probe creates a candidate
  index in the requested column order, prepares the plan again in the
  same transaction and rolls back. Compare plan with candidate.plan.
  A search on an empty test table says nothing about selectivity, latency
  or the cost of writes. Repeat with representative data before adding
  an index. The CLI accepts no SQL or bind values.
- `cargo rahti db plan postgres --json` and `cargo rahti db plan mysql --json`
  read a saved JSON EXPLAIN plan from standard input. Supply a PostgreSQL
  Plan or a MySQL query_block. The offline summary reports recognized
  operation types, simple table and index identifiers, available estimates,
  actual rows and loops. It omits predicate strings. The parser accepts
  up to 1 MiB and 512 operations. No connection is opened.

Use `cargo rahti db compare-plans postgres before.json after.json --json`
or substitute `mysql` for saved plans from the same workload. Each regular
file has the same limits as standard input. `scanDelta` counts recognized
scans after minus before. PostgreSQL plans with execution statistics can
flag estimates differing by at least tenfold (larger count at least ten,
denominator floored at one) and repeated loops. MySQL can report rows
produced per join and filtered percentages. These are engine estimates or
observations from the supplied plan. Measure actual latency separately.

## Comparing database runs

Exercise the route or RPC, then run `cargo rahti db snapshot --json` on
the current instrumented development server. Repeat the operation after
editing and restarting, then run `cargo rahti db compare --json`.
Comparison reads the latest snapshot without replacing it. A new snapshot
also records its comparison. `cargo rahti db history --json` or local
stdio MCP context kind `database-history` reads the saved reports.

The snapshot contains the last sample per operation, not an average.
The backend, route pattern, mode (including RPC name) and HTTP status must
match. A null comparison means no match. `newSample: false` means no new
completion was seen on this boot. Delta is current minus baseline.
Check increases in queries, duplicate reads and failures first. Keep input,
account, cache state, engine and fixture sizes comparable. A patch resets
in-memory counts, so take a fresh sample after restarting when uncertain.
Local history is bounded to 12 snapshots and 256 KiB in
`.rahti/database-history.json`, separate from browser exercises.
It contains numeric evidence and operation labels, never SQL or arguments.

## Pool waits and transactions

`cargo rahti db contention --json` measures a synthetic pool wait by holding
both connections and releasing one after 25 ms. It then overlaps two
SQLite writers on a scratch table and rolls back both. Compare acquisition
and transaction durations separately. The deliberate delay is part of the
test. These timings cannot establish production lock waits.

For actual application measurements, wrap a pool acquisition or the whole
transaction future explicitly. These wrappers forward the result unchanged
and collect timing within the current measurement scope.

```rust
let connection = rahti::database_metrics::acquire(pool.acquire()).await?;
drop(connection);
let result = rahti::database_metrics::transaction(async {
    let tx = db.begin().await?;
    // Perform the work through tx.
    tx.commit().await
}).await;
```

The pool is the application's SQLx pool. Import sea_orm::TransactionTrait
for begin. Include commit or rollback in the future. The optional acquisition
and transactions fields record completed, failed and cancelled operations,
cumulative and maximum completed time, and peak overlap in this scope.
A missing field means unmeasured. Acquisition includes setup and driver
checks. Transaction time can include waiting, execution and application
work. Do not add these times to query durations. An error result counts as
a failure even when deliberately rolling back for a business rule.

## Table inspection

Run `cargo check` after editing a model, migration or query. Then use
`cargo rahti inspect table invoice --json` or MCP `context` with
`{"kind":"table","target":"invoice"}`. Use the literal database table
name. The result keeps every match across schemas. MCP
`list_database_artifacts` includes the complete source catalog.

| Field | What an agent can check |
| --- | --- |
| `columns` | Rust field, declared type, column rename, direct Option, primary key, unique and indexed flags. Ignored fields are omitted. |
| `relations` | Literal belongs_to, has_one and has_many declarations on Relation variants and on `HasOne`, `HasMany` and `BelongsTo` fields of the Model, with source and target columns when given. |
| `migrations` | Locations inside up, recognized column helpers and explicit create_index calls in declaration order. Check the ordered columns of a composite index before proposing another. |
| `readers` and `writers` | Direct awaited calls with file, function, line, terminal method and the route patterns declared by that file. |
| `gaps` | Catalog-wide unresolved source and migration operations that need manual inspection. |

The catalog describes Rust source. It never connects to a database or runs
migrations. Compare the entity and migration independently. A field flag
does not prove a constraint exists. Later alterations, conditional code,
custom identifiers, raw SQL and helper-built statements can change the
schema. Verify it in an isolated test database before relying on it.

In `cargo rahti context /orders --json`, `database.tables` lists table names.
Use `cargo rahti context /orders --full` for objects with `name`, `model`,
`readSites` and `writeSites`. These count candidate sites in route files,
components and resolved direct awaited helpers. One site inside a loop can
execute many times. Check `database.samples` for measured activity across
the operation. The usage index covers
routes, components, job files and Rust files read during contract analysis.
It recognizes explicit model imports, aliases, simple local bindings and
typed ActiveModel values. Dynamic dispatch, wildcard imports, joins, macros,
hooks and indirect helpers can be missed. An empty list cannot prove that
a table is unused. A static site is never matched to a runtime query by
position or assumed to be reachable by every caller.

## The Manifest

`.rahti/manifest.json` reports what is wired in. Alongside the following fields, `db.catalog` contains the table evidence above:

```json
"db": {
  "backend": "sqlite",
  "models": ["src/models/invoice.rs"],
  "migrations": ["src/migrations/m20260101_000001_create_invoice.rs"]
}
```

`null` when the project has no database. A directory listing answers "what
files are there"; this answers "what did the build actually wire up".

## Failure Modes

| Symptom | Cause |
| --- | --- |
| `db.backend is "…", which is not a backend` | Misspelled in `rahti.config.json`. Not defaulted, deliberately. |
| `the database has not been connected` | `db()` was reached while `DATABASE_URL` is absent, or before `initialize_application` called `db::connect_if_configured()`. Guard the page or RPC with `db::is_connected()`. |
| `DATABASE_URL is not set, so the application runs without its database` | Allowed, and said at startup. The app runs without persistence until its owner sets a connection string and restarts it. |
| `DATABASE_URL is still the scaffold's example` | The commented-out example was uncommented unchanged. Point it at your server. |
| `[db-backend] rahti.config.json says the database is …` | `db.backend` and the manifest's driver disagree. See Changing Backend. |
| `has no supporting driver` in a test | The tests' SQLite driver is missing from `[dev-dependencies]`. Run `cargo rahti upgrade`, which adds it. |
| `Connection pool timed out` after 30 seconds, from one handler | It calls `db()` while its own transaction holds the connection. Use `&transaction` for everything inside. See Transactions. |
| Requests that query take turns, while one that does not is quick | Something computes on the request's thread after a query and holds the connection. Move it into `spawn_blocking`. See Reaching the Connection. |
| `database is locked` at once, with `max_connections` above 1 | A transaction read before it wrote. Begin it `Immediate`. See Transactions. |
| `no such table` after a migration was written | The migration ran but the table is not there: almost always an in-memory SQLite that outlived its runtime. See Testing. |
| `… already holds … Nothing was loaded` | A data file's migration found one of its keys in the table. Nothing was written. Take the row out of the file, or remove the stored one if it is the same data. |
| `unresolved import sea_orm` | The config has a `db` object and `Cargo.toml` does not have the dependency. Run `cargo rahti upgrade`, which adds it. |
| `… is a directory, and src/models is flat` | An entity in a subdirectory. Move it up. |
| A migration file exists but never runs | It cannot — the `Migrator` is generated from the directory. Check the file is `.rs`, is not `mod.rs`, and does not start with `.`. |
| An entity compiles but every query fails | Run `cargo rahti db verify` to compare the model with the migrated test schema. Check the deployed schema separately. |
