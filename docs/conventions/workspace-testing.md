# Workspace Testing Conventions

This document describes **this workspace's** test suite — the framework
crates — and is deliberately not shipped by `cargo rahti new`. The shipped
counterpart is `testing.md`, which teaches a scaffolded application's suite.

## Test Locations

- `crates/<crate>/src/tests/*.rs` - unit and module-level behavior, included
  from the crate/module using `#[path = "tests/..."]`. `rahti-js` keeps its
  tests in `src/tests.rs`, `src/tests/names.rs` and `src/tests/template.rs`
  (the template grammar), and `rahti-mcp` keeps
  them inline in `#[cfg(test)] mod tests`.
- `crates/rahti/tests/router.rs` - the framework end to end, through a
  router built by hand the way codegen builds one, using only the public
  API.
- `crates/rahti/tests/sessions.rs` - revocable sessions through the real
  guard, a test binary of its own because the auth policy is process-wide.
- `crates/rahti/tests/diagnostics.rs` - the wording of the compile errors a
  value of the wrong type gets in `html!`, a `<script>`, a spread, and an
  `#[rpc]`, `#[job]` or `#[socket]` signature. It compiles a crate of
  mistakes under `target/ui-diagnostics/` with `cargo check --offline` and
  reads what rustc printed; a new trait diagnostic adds its case there.
- `crates/rahti/tests/client_origins.rs` - the file and line `html!` records
  for each binding, handler and script of a real template, which a
  development diagnostic names; none is recorded in a release build.

The workspace has no JavaScript test suite; the browser runtime is a prebuilt
asset, tested in its own repository. Rahti's browser-test driver,
`rahti::browser`, is tested against a real headless browser in
`crates/rahti/src/tests/browser.rs` with
`cargo test -p rahti --features browser-test browser::`; those tests skip,
passing, on a machine with no Chrome, Chromium or Edge.

Follow the existing placement instead of creating ad hoc test binaries.

Behavior that only shows up in a full application — the generated router, the
auth guard in front of real routes, database RPCs — is verified by
scaffolding a throwaway project against this checkout and driving it:

```text
cargo run -p cargo-rahti -- new smoke --local <path-to-this-checkout>
```

A suite that drives a generated router must install the auth policy the way
an application's `initialize_application` does —
`rahti::auth::configure(...)` and `rahti::authorization::configure(...)` — or
it exercises private routes that nothing protects.

## Verification by Change Type

### Compile-time browser code

Run `cargo test -p rahti-js` for the JavaScript compiler and RPC call
analysis, and `cargo test -p rahti-macros` for template integration.
MCP tests use a temporary project with a generated-contract inventory;
scaffold tests verify that applications receive the embedded browser assets.

### Rendering or macro change

Run:

```text
cargo test -p rahti-macros
cargo test -p rahti
```

Add parser/emitter tests for syntax and runtime HTML tests for escaping/value
semantics.

### Routing, generated code, configuration, or CSS change

Run:

```text
cargo test -p rahti-build
```

Scaffold a local project and inspect its regenerated `src/routes.rs` and
`.rahti/manifest.json`.

### Authentication change

Run:

```text
cargo test -p rahti --lib auth
cargo test -p rahti-macros
```

Cookie encoding and route matching are unit-tested in
`crates/rahti/src/tests/auth.rs`; the guard, the redirects, and
`#[rpc(auth)]` are driven through a scaffolded application's router.

### RPC, streaming, upload, CSRF, or errors

Run:

```text
cargo test -p rahti
```

Test success, malformed payloads, missing values, wrong types, limits,
serialization failures where possible, and boundary isolation.

### Refusal, code, or agent tooling change

Run:

```text
cargo test -p rahti-js
cargo test -p rahti-build
cargo test -p cargo-rahti
cargo test -p rahti --test diagnostics
```

A refusal carries a code and ends with `run: cargo rahti explain <CODE>`.
`rahti-js`' `tests/explain.rs` scans the sources of `rahti-js`,
`rahti-macros` and `rahti` and fails on a code with no entry, an entry
nothing emits, and a refusal in `authoring.rs` with no code of its own;
`rahti-build`'s `tests/explain.rs` holds each entry to a section heading
that exists in `docs/conventions/`. `rahti-js`' `tests/infer.rs` and
`rahti-build`'s `tests/template_scripts.rs` cover the event and rpc-error
types the script check writes. `cargo-rahti`'s tests cover `check`, the
`generate page` output being formatted and cast-free, and the scaffold
guide: its length, the commands it names, and that it and `rules.md` name
only documents the project has. A change to what a generator or the guide's
page writes is proved in a fresh scaffold with `cargo rahti check`.

A new refusal lands with tests for the refusal and for the ordinary code it
must not catch. A contract the documents teach lands on the demo page
`src/app/contracts/page.rs` (or a page under it) with its check in
`src/tests/browser.rs`. A new condition in `cargo rahti status` is a failure
or a note on purpose, decided in `rahti_build::dev_server::judge`, and lands
with a test of the exit code.

### Database change

Run:

```text
cargo test -p rahti-build
cargo test -p cargo-rahti
```

Cover generated module wiring, migration ordering in the `Migrator`, and
config parsing and its refusals.

Use a *file* database in tests, not `:memory:`. Every `#[tokio::test]` builds
and drops its own runtime, and an in-memory database exists only while
something is connected to it — so it disappears with the first test's runtime
and the rest fail with `no such table`. The symptom is tests that pass alone
and fail together. See `database.md`.

### Native packaging change

Native packaging is a separate package — `rahti-native` and
`cargo-rahti-native` — with its own repository and its own tests. What is
verified *here* is only the framework side it depends on:

```text
cargo test -p rahti --lib shutdown
cargo test -p cargo-rahti native
cargo test -p cargo-rahti
```

`begin_shutdown`, the `dev-watch` feature and the scaffold's
`initialize_application` are a published package's API whether or not this
workspace calls them. Renaming one compiles cleanly here and breaks something
that is not in this repository to fail with it.

### Scaffold or upgrade change

Formatter changes also run `cargo test -p cargo-rahti`. Cover idempotence,
unchanged expressions and raw strings, rendered output, comments, Unicode,
CRLF, generated-file exclusions, and read-only `--check`. Exercise authored
sources in a scaffolded project with
`cargo run -p cargo-rahti -- fmt --check <application-path>/src`.

Run:

```text
cargo test -p cargo-rahti
```

Cover fresh generation, local/version dependencies, dry run, unchanged owned
files, edited files, deleted files, asset copying, and each database backend's
cargo feature.

A change that replaces a documented form deletes the old form in the same
change (`stability.md` "One Rahti"): no alias, shim, or test that exists
only for the old form stays. It is an entry in `BREAKING` in
`crates/cargo-rahti/src/changes.rs`, with a function that finds the
construct in a project's source, and the same title under `### Breaking`
in `changelog.md`, both under the version the change will be released as; a `cargo-rahti` test holds the two
together.

### PulsePoint runtime change

Install the new bundle at
`crates/cargo-rahti/assets/js/pp-reactive-v2.min.js`, then verify:

- a freshly scaffolded project's pages retain their bindings/scripts;
- `public/js/main.js` in that project still mounts the exposed global runtime;
- a deliberate browser warning/error reaches its `.rahti/dev.log`;
- Rust workspace tests remain green.

## Workspace Gate

For MCP changes, run `cargo test -p rahti-mcp --all-features` first. Its tests
use an isolated temporary Rahti project and cover the stdio server's advertised
capabilities, bounded diagnostics, generated RPC authentication metadata, HTTP
discovery, bearer protection, and the Streamable HTTP transport. Scaffold
integration belongs to `cargo-rahti` tests as well: they verify that `--mcp`
writes and ledgers `.mcp.json` and `public/llms.txt`, records and wires the
feature, provisions HTTP protection in `.env`, and leaves all MCP pieces
entirely absent when not selected.

For A2A changes, run `cargo test -p rahti --features a2a-client a2a` first:
those tests drive the Agent Card, named credentials, the message contract,
tasks, streams, and each documented error through the mounted routes, and the
client against a real loopback listener. `rahti-build` tests cover the
generated module and merge, the reserved paths and the manifest entry; `cargo-rahti` tests cover
the `--a2a` scaffold files, the feature wiring, the generated `.env` token,
and the guide's A2A entries.

Before completing a framework-wide change:

```text
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
```

A build of the workspace has no warnings. `#[allow(dead_code)]` is written
nowhere by hand, in the framework crates as in the application; an item
kept ahead of its caller takes `#[expect(dead_code, reason = "…")]`.

Do not “fix” unrelated user changes or generated diffs without tracing their
inputs. Document intentionally unrun checks and the reason.

## Documentation Coverage Gate

When a new feature changes an author-facing convention, update:

1. the relevant document in `docs/conventions/`;
2. the inventory in `architecture.md`;
3. `AGENTS.md` if the rule is non-negotiable or changes document routing;
4. `rahti.schema.json` if configuration changed.
