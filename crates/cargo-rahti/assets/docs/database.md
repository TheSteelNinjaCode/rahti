# Database

Rahti does not have a database layer. It has a place to put one, and wiring
that keeps it from drifting.

The database is [SeaORM 2](https://www.sea-ql.org/SeaORM/), and it is the
*application's* dependency. `rahti` does not depend on it, `rahti-macros`
does not know it exists, and `rahti-build` generates the module files without
reading a line of SeaORM code. Nothing in this document can be assumed to
happen magically: if it is not listed under "What the build generates", the
application wrote it.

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
stem becomes a module name, so it is ASCII letters, digits and `_`, does not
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

On SQLite, `connect_to` turns on write-ahead logging (`PRAGMA
journal_mode=WAL`) once it has connected. In the default rollback-journal
mode every reader waits behind each commit, and an application that writes on
every request runs several times slower for it; with WAL, reads go on while
a write commits. The mode belongs to the database file, which then keeps
`-wal` and `-shm` files beside it: copy all three, or back up with
`VACUUM INTO`. Each connection waits up to five seconds for a lock before a
write fails with `database is locked`.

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
database at startup and nothing is read at build time — an entity that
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

## The Manifest

`.rahti/manifest.json` reports what is wired in:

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
| `no such table` after a migration was written | The migration ran but the table is not there: almost always an in-memory SQLite that outlived its runtime. See Testing. |
| `unresolved import sea_orm` | The config has a `db` object and `Cargo.toml` does not have the dependency. Run `cargo rahti upgrade`, which adds it. |
| `… is a directory, and src/models is flat` | An entity in a subdirectory. Move it up. |
| A migration file exists but never runs | It cannot — the `Migrator` is generated from the directory. Check the file is `.rs`, is not `mod.rs`, and does not start with `.`. |
| An entity compiles but every query fails | The entity and the schema disagree. Nothing checks them against each other; read the migration. |
