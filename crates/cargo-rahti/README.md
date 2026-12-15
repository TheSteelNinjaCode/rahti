# cargo-rahti

Create and maintain [Rahti](https://crates.io/crates/rahti) projects.

```bash
cargo install cargo-rahti
```

## `cargo rahti new`

```bash
cargo rahti new my-app [--tailwind] [--db [sqlite|postgres|mysql]] [--ws]
```

Every flag adds a feature, and leaving it out is how you say no; an
interactive run asks about whatever was not named. A bare `--db` is SQLite.

A new project compiles and serves on the first `cargo run`. It carries:

- a working page with a server RPC, a root layout, and a stylesheet for the
  engine you chose (Tailwind or plain CSS);
- the PulsePoint browser runtime as a prebuilt asset — there is no
  JavaScript build step;
- a generated, gitignored `.env` with a per-project session signing secret and
  cookie name; what a clone has to supply is documented at
  <https://rahti.tsnc.tech/docs/environment>, and a release build
  refuses to start on a placeholder secret;
- with `--db`: SeaORM dependencies, a worked example entity and migration,
  and the process-wide connection in `src/db.rs`;
- with `--ws`: the `ws` feature on the `rahti` dependency, which compiles
  `#[socket]` and `rahti::ws`;
- its own documentation: `AGENTS.md` — a project guide written for coding
  agents and the people beside them — and the framework's convention
  documents under `docs/conventions/`.

## `cargo rahti upgrade`

```bash
cargo rahti upgrade [--dry-run] [--db [backend]] [--ws]
```

Every file the scaffold writes is recorded in `rahti.config.json` with its
hash at the moment of writing. `upgrade` compares: a file whose hash still
matches is the scaffold's and is brought up to date; one you edited is yours
and is left alone with a note; one you deleted stays deleted. `Cargo.toml` is
never regenerated from the template — your dependencies and a `--local` path
dependency are yours.

`--db` and `--ws` add a feature to a project that started without it, and
finish the job: the files are written, the choice is recorded, and the
manifest and `.env` are amended with the dependency, feature and connection
string the new files need. Additions only, and never twice — running it again
changes nothing.

## `cargo rahti restart`, `status`, `stop`

The apply step for coding agents. `restart` builds while the old server stays
up, stops it gracefully, starts a detached server from its own copy of the
binary, and prints how long each part took. `status`
says whether that server is running the current source, which routes loaded with
what browser errors, and how jobs are doing.

```bash
cargo rahti restart
```

```bash
cargo rahti status
```

## `cargo rahti generate`

```bash
cargo rahti generate component DateField --field
```

Writes `src/components/date_field.rs`: with `--field`, a labelled input that
follows its caller's `value` and reports changes through `on-change`; without
it, a component that places its children. Markup or a script function needed
in a second place goes here, because `cargo rahti check` fails on client code
written twice.

```bash
cargo rahti generate job send_receipt --params order_id:i64
```

```bash
cargo rahti generate job-store
```

The first adds a typed `#[job]` to `src/jobs.rs`. The second keeps jobs in the
application's database. See `docs/conventions/background-jobs.md`.

```bash
cargo rahti generate native-routes
```

Adds a route tree for each native package beside the website's:
`src/app/android/` and `src/app/desktop/`, each with a root layout of its own.
See `docs/conventions/native-packaging.md`.

## `cargo rahti fmt`

```bash
cargo rahti fmt
cargo rahti fmt --check
cargo rahti fmt src/app/page.rs src/components
```

Formats authored `html!` markup with four-space nesting and wrapped long
attribute lists. Expressions, quoted values, script/style raw strings,
comments, and attribute order are preserved. The same command runs rustfmt
first, so it is the only formatting command a project needs.
The default scope is `src/` plus a configured `app.dir` outside it; explicit
paths select Rust files or directories. Generated sources are excluded.
Blocks with bare text are left untouched because their whitespace can affect
rendered output. `--check` reports differences without writing and exits
unsuccessfully if formatting differs.

## Inspect and exercise an application

Run `cargo check` to generate the manifest. Use a concrete path to see
the owning files, contracts, binding reads, test references and evidence
from the running development server.

```text
cargo rahti context /orders/7 --json
cargo rahti inspect component OrderCard
cargo rahti inspect file src/app/orders/[id]/page.rs
cargo rahti diagnose
```

These queries accept `--project <directory>`. The local development server
also supports explicit browser exercises with `cargo rahti stress`,
`cargo rahti profile` and `cargo rahti test --journeys <file.json>`.
Add `--server` to profile or stress to sample the server working set.
Use `navigate` and `waitPath` for multi-page journeys.
Use `--trace` with profiles or journeys for runtime reads and RPC timing.
Use `--repro` only with repeatable test data. It can execute writes twice.
Journey `--minimize` can run a case up to ten times. Use `--share` to
save a summary for local MCP `context` with `kind: exercise`. See
`cargo rahti docs local browser exercises` for examples.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your
option.
