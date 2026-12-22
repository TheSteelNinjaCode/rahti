# Changelog

## Outcome

One entry per release, newest first, of what changed for an application.
This is the workspace's release record: it is the one document that tells
history, it ships into no application, and nothing in it is a form to write.

- **Breaking** lists every change that makes code written from the
  documents of the release before behave differently, or be refused. Each
  one says what the release does and names the section that teaches the form
  to write.
- **Added** and **Changed** list what a release brought that needs no edit.

The `BREAKING` table in `cargo-rahti` carries each Breaking entry in the same
words, and describes Rahti as it is: when a later change replaces an entry
there, the entry is rewritten, and the history is kept here.

`cargo rahti upgrade` prints the Breaking entries between the version a
project was last upgraded with and the tool's own, with the `file:line` of
every place the project uses the construct; see "Scaffold CLI" in
`configuration-and-tooling.md`.

## 0.3.12

### Changed

- `cargo rahti generate data` takes text keys that differ only in capitals or
  the spaces around them as the same row, and refuses them inside the file and
  against the table. `--exact` loads both. A migration already generated is
  not affected. See "Load a data file" in `database.md`.
- It refuses before it writes what a database refuses when the migration runs:
  a key given twice in one row, a blank key, a NUL character, text longer than
  the entity's `column_type`, `--set` on a unique column, a key the database
  does not number and the file does not give, and rows that share a unique key,
  also one of several columns or one a link fills in.
- Its migration also refuses a row the database takes as equal to one it holds,
  such as `Leon` and `León` on MySQL. Rolling back removed both. Regenerate or
  edit a load that has not run yet on a MySQL database that holds such rows.
- `--skip <column>` leaves the column out when the file writes it in camelCase.
- Numbers with a fraction are read from JSON as exactly the number written, in
  a data file and in an rpc. The last digit of one with 16 or 17 digits could
  be another.
- It loads fewer rows to a statement when they are large, so they fit the
  packet a MySQL server takes.
- `--link` follows a relation to a column that is not the id. It adds rows that
  have to name the loaded one also when a third table names both, and looks up
  those that only may. The relation fields of SeaORM's
  `HasOne`, `HasMany` and `BelongsTo` are read as relations, and an entity's
  `rename_all` and names like `type_` as SeaORM names their columns, here and
  in `cargo rahti db verify` and `inspect table`.
- `cargo rahti generate table` and `generate data` keep a table or column name
  with a single letter in it: the migration creates `x_y`, and not `xy`.
- Migrations can be generated in the same second, and on a day that has one
  named for the clock. Two files of one name, or one file for two tables, each
  get a migration.

## 0.3.11

### Added

- `cargo rahti generate data` fills linked tables from the same file.
  `--link <key>=<table>.<column>` looks a value up and keeps its id in the row
  or in a join table, or adds the values to a table of the row's own, and
  `--lines <key>` stores a list as lines of one text. See "Linked tables" in
  `database.md`.

## 0.3.10

### Added

- `cargo rahti status` and `check` note content that is on the page and
  cannot be seen: an element of almost no height over its own content, with
  its classes, the viewport and, when a flex column shrank it, that cause.
  See "Content That Collapsed" in `diagnostics.md`.
- `cargo rahti status` lists the API endpoints called under this boot, with
  their last status, and the ones nothing called. `--json` and MCP
  `server_status` carry it as `api`. See "What the Verdict Covers" in
  `diagnostics.md`.
- `cargo rahti generate data <table> <file.json> --key <column>` writes a
  migration that loads a JSON file of rows, and its test. The file is checked
  row by row first; the load is one transaction, is refused when a key is
  taken, and rolls back. See "Load a data file" in `database.md`.

### Fixed

- A route given to `cargo rahti` in Git Bash on Windows is read as it was
  typed. See "Scaffold CLI" in `configuration-and-tooling.md`.
- A failing binding in a page is reported with the page's file as its
  `component`. See "Browser Record" in `diagnostics.md`.

## 0.3.9

### Added

- A page can refuse CLI screenshots with `data-rahti-no-screenshot`.
  Security reports flag stale manifests and match database sites to
  RPC declarations by source file and function.
- `cargo rahti security [table]` and MCP context kind `security` locate
  declared guards and database access candidates using static metadata.
  MCP masks additional credential keys. Framework crates that depend on
  serde_json require at least 1.0.157.
- `pp.redirect(url, { replace: true })` puts the next page in the place of
  the history entry the reader is on, so Back passes a page that only
  forwards. See "`pp.redirect(url)`" in `pulsepoint-navigation.md`.

### Changed

- A generator rescan refreshes manifest freshness evidence even when the
  contracts are identical.
- MCP status and route views summarize runtime evidence with route patterns,
  counts and source sites. Detailed diagnostics stay in the local CLI.
- MCP `recent_diagnostics` returns categories and known source locations
  instead of raw log records. Local logs retain detailed diagnostics.
- The PulsePoint bundle is smaller and mounts long lists faster. Every
  message is said in full, in development and in production, as before.
- A bound control shows its binding's value again after an edit no handler
  took, `checked={…}` as `value={…}` does, and after its form's reset; a
  handler that rewrites what is typed keeps the caret in place. See "Form
  Controls" in `pulsepoint.md`.
- A cleanup that runs because a dependency changed reads the props its
  effect ran with; `pp.props` is the newest everywhere else. An error
  boundary is given a thrown `null`, `0` or `""` as an `Error`. See
  `pulsepoint-hooks.md`.
- A navigation that starts while another is loading takes its place. See
  "Loading Regions" in `pulsepoint-navigation.md`.

### Fixed

- Generator help flags print usage without writing a route, registering
  tests or requiring a project.
- A renderer refusal in forwarded children can name the writer, parent,
  rejected binding and component calls. Conflicting textarea bindings
  are diagnosed by `html!` as `RAHTI_UNRENDERABLE`.

## 0.3.8

### Added

- `cargo rahti native dev --target android|windows --detach` runs the
  application under the project's development server on a device or in a
  window, so an edit is applied with `cargo rahti restart` and the page
  reports in `cargo rahti status` without rebuilding a package.
- `cargo rahti native status`, `devices`, `screenshot`, `open` and `logs`
  report the device session, take a PNG, open another screen and read the
  device's or window's log.
- The scaffold's agent rules teach the device development loop.

### Changed

- A `native/` shell generated before 0.3.8 is refreshed with
  `cargo rahti native init` after `cargo rahti upgrade`; `native dev`
  refuses an older shell. See "A new application, and one from before
  0.3.8" in `native-packaging.md`.

## 0.3.7

### Added

- The development workspace checks the demo's migrations, entities, session
  and job stores on SQLite, PostgreSQL, MySQL and MariaDB. It reports query
  measurements for page loads, navigation and CRUD RPCs on each engine. The test runner
  stays in the development checkout.
- `cargo rahti db verify postgres` compares model declarations with the
  public schema of a PostgreSQL database selected through libpq.
- `cargo rahti check --test <name-filter>` runs a focused test selection.
- `Browser::expect_no_errors` waits for the page to settle before checking errors.
- Rebuilt panes with matching ids and `data-preserve-scroll="true"` on both
  pages keep their scroll offsets on app navigation.

### Changed

- Updated Rust dependencies, including Oxc 0.163 for JavaScript analysis
  and windows-sys 0.101 for the CLI's process memory readings.
- Rahti checks and database probes serialize access to test executables.
- The SQLite probe's fixture test runs independently of application migrations.
  Explicit schema verification and lookup plans still run the migrations.

## 0.3.6

### Added

- Agent guides suggest bounded queries, pagination and progressive loading
  for growing collections. Layout and interaction choices remain optional.
- Missing private page paints surface sign-in RPC candidates and local
  session options. Browser visits identify confirmed authenticated paints
  and suggest recovery steps for failed sign-ins.
- Agents can rank task candidates, trace cache invalidation and callable
  guards, check live page session policies, set measurement budgets, link
  browser RPCs to server and database events, and compare saved plans.
- CLI and MCP expose capability discovery, file impact and route verification
  plans. Exact manifest pattern lookups distinguish catch-all routes from
  single-parameter routes at the same level.
- Database projects can generate a table with a round-trip test, compare
  migrated SQLite schemas, try indexes on a scratch database, inspect saved
  PostgreSQL and MySQL plans, compare query snapshots and measure pool
  acquisition and transaction overlap. Samples support explicit result
  counts and browser traces link possible repeated RPC fetches.
- `inspect table` and MCP table context expose declared columns, relations,
  migration index evidence and direct reader and writer candidates.
- Development database samples for pages, RPCs and jobs, query candidates
  in CLI and MCP context, advisory slow, repeated, failed and possible N+1
  query findings, and isolated query-count measurements for tests.

- Nested components can share a combined rendering plan. Navigation can
  send just the current template values when PulsePoint holds the fixed
  pieces. Projected leaves under `data-rahti-hydrate="visible"` can wait
  for visibility or interaction before mounting.
- Release builds prepare fixed sections of eligible mixed templates once,
  including their JSON escaping and safe initial HTML. Dynamic text and
  attributes retain their evaluation order and escaping.
- Versioned production assets carry immutable client component templates.
  Full documents and SPA navigation responses reference them by import key.
  PulsePoint reuses compatible server-rendered elements, including projected
  leaf components, and builds mismatches locally.

### Changed

- Ordinary requests keep navigation plan state out of the response future.
  Request logs and development timings share one copy of the request URI.
  On x86-64 with SSE2, page descriptions scan 16 bytes at a time for JSON
  escapes while preserving the same script-safe output.
- Pages write their initial markup and route description into the final
  document buffer. Adjacent identical empty client tags with a projected
  leaf reuse the same sanitized markup within that render.
- Release builds reuse fixed markup and eligible page projections. Rahti
  prepares immutable client definitions and their direct imports once per
  process. Rust values and server composition still run for each render.
- Page caching separates full documents and PulsePoint navigation responses
  so a navigation cannot remove the initial HTML from a later full load.

## 0.3.5

### Changed

- Full page loads now apply a slotted wrapper's server-computed class before
  PulsePoint mounts, keeping flex layouts such as sidebars in place.

## 0.3.4

### Changed

- Initial documents reserve room for the route description and validate the
  description's UTF-8 once. Document assembly inserts head markup before
  the body. Whole-response Brotli uses the smallest supported window that
  covers the input, up to the encoder's maximum. Each worker reuses one
  bounded Brotli command buffer, released with its other encoder memory
  after idleness.

## 0.3.3

### Added

- Route context identifies directly awaited Rust helpers and reports
  development server timings for documents and PulsePoint navigation.
  `diagnose`, `status` and `check` flag slow routes, increases in median
  server time and large documents. See "Route performance" in `diagnostics.md`.

## 0.3.2

### Added

- `cargo rahti status --visit` now supports `--browser-session` (with `--wait`
  and `--revoke-session`) for zero-credential, in-browser approved local dev
  session handoff, and `--screenshot` (with `--full-page` and `--viewport`)
  to capture PNGs of painted pages under `.rahti/screenshots/`. See
  "Visiting Pages" and "Visual Verification (`--screenshot`)" in
  `diagnostics.md`.

## 0.3.1

### Added

- Client components can place server icons, badges and wrappers directly.
  Children keep the enclosing script and row scope. Self-closing server
  calls can read instance values when Rust places the parent.
  See "Server components inside a client template" in
  `rendering-and-components.md`.

## 0.1.0

The first beta. What an application builds on is "The Surface" in
`stability.md`, and every release after this one records here what it
changes.
