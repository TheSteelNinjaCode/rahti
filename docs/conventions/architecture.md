# Architecture and Feature Inventory

## Ownership

Rahti renders the initial response on the server. `html!` compiles every
piece of client code a template writes when the application is built; the
browser loads that client registry and PulsePoint binds it to the document
after it loads. The browser compiles nothing.

```text
src/app + src/components + src/models + src/migrations
        |
        v
rahti-build scans conventions
        |
        +--> src/routes.rs              (generated, checked in)
        +--> src/components/**/mod.rs   (generated, checked in, one per directory)
        +--> src/models/mod.rs          (generated, when a db is configured)
        +--> src/migrations/mod.rs      (generated, carries the Migrator)
        +--> .rahti/manifest.json       (generated tooling metadata)
        +--> .rahti/rpc-shapes.tsv      (generated rpc response shapes for html!)
        +--> .rahti/contracts.d.ts      (generated rpc and socket contracts for a type checker)
        +--> .rahti/check/*.js          (template scripts as the type checker reads them, written by restart/status)
        +--> .rahti/script-check.json   (the type check's last result, written by restart/status)
        +--> .rahti/build-output.json   (cargo's build directories as last swept, written by restart/clean)
        +--> public/css/styles.css      (built/copied according to config)
        |
        v
Rust handlers render Html
        |
        v
browser loads js/main.js, which imports the client registry
        |
        v
PulsePoint v2 mounts reactive blocks with the registered code
```

The generated router is ordinary Rust compiled into the application. Rahti
does not discover routes at runtime.

An application's startup lives in its `src/lib.rs`, behind
`initialize_application`: the application timezone, the database, the
migrations it chooses to run, the auth policy, the application request
pipeline, the production-observability policy, and the generated router.
`src/main.rs` calls it and binds the public
listener. A native package calls the same function and binds a loopback one —
see `native-packaging.md` — which is why the sequence is in a library rather
than in a `main` Android would have no way to reach.

```text
src/lib.rs::initialize_application
        |
        +--> src/main.rs        binds HOST:PORT, the web deployment
        +--> native/src/lib.rs  binds 127.0.0.1, the packaged application
```

## Workspace Crates

### `rahti`

The server runtime exports:

- `Html`, `Render`, and `RenderJs`. A fixed placement can share its markup,
  import list, script-safe JSON and final page SSR projection. The compiler
  registers client definitions for lazy serialization by identity. Each
  prepared definition records direct imports so recursive edges stay finite.
  The response writer still selects reachable definitions and composes
  request-dependent server calls once per response.
- `Metadata`, `Page`, and `Robots`: static and request-specific route
  metadata (see `metadata-and-seo.md`);
- `load_env`: the process's one `.env` reader;
- `client`: the client registry `html!` fills through `inventory` — every
  binding, handler and component script compiled ahead of time — served as
  `/_rahti/client.js` and written by static export;
- `Attrs`, `Attributes`, `AttrList`, `Presence`, and `attribute`: whether an
  attribute is written at all, and what a `@{..spread}` puts on a tag;
- `client` also holds what a client component is: its `Definition` (key,
  template, imports and optional per-response composition), the `Uses` a template carries to its route,
  `Callback<T>`, `ToProp` and the traits (`ClientComponent`,
  `TakesClientCode`, `RendersOnServer`, `Nests`) whose unmet bounds are the
  compiler's refusals; the description writer, `write_description`, is in
  `definition.rs`;
- `compression`: the Brotli/gzip layer the generated router applies over
  every response, which also keeps the compressed copy of each public file;
- `middleware` (internal): the form the framework's own request layers take —
  observability, security headers, the rate limiter, CSRF, the session guard
  and the application request pipeline — each a service that calls the rest
  of the router directly;
- `document` (internal): the framework's own markup — module preloads,
  managed metadata, the description, the development client —
  decided against a rendered document and written into its buffer together;
- `asset`, `install_assets`, and `asset_routes`: versioned URLs for public
  files and the client registry, the startup hash that versions them, the
  `/_rahti/v/` route that serves them as immutable, and the entry script's
  imports for the root layout to preload in each document's head;
- layout and error-boundary response layers, including the root-layout layer
  that names the document a response was rendered in;
- `Error`, `ErrorInfo`, and `Result`: nested page boundaries, production-safe
  message redaction, Problem Details fallbacks, RPC-preserving JSON failures,
  request correlation, and non-cacheable error responses;
- RPC parsing, serialization, CSRF, streaming, and upload types;
- `auth`: a signed session cookie, a route-protection policy, the guard
  layer that applies it, and an optional `SessionStore` contract with a
  conformance test that makes sessions revocable — no user storage, no
  password handling, no providers, no roles;
- `authorization`: application-defined named abilities, typed session and
  resource policies, optional before hooks, and fail-closed 401/403 decisions;
- `security`: application-wide browser security headers, a PulsePoint-compatible
  CSP, production-only HSTS, opt-in cross-origin isolation headers, and
  validated application overrides that preserve response-owned values;
- `rate_limit`: a bounded process-local sliding-window request budget keyed by
  validated client IP, with real-public-file exemptions, proxy opt-in, 429 RPC
  compatibility, and limit/reset response headers; and `Budget`, a `const`
  per-key budget a handler spends (a sign-in keyed by account) that refuses
  with a public 429;
- `request_pipeline`: ordered application middleware around matched pages,
  APIs, and RPCs, with owned request mutation, reverse response unwinding, and
  deliberate short circuits inside framework security boundaries;
- `observability`: production request ids, JSONL request/application events,
  fixed-cardinality process metrics, and framework-owned liveness/readiness
  probes with concurrent dependency checks. Only navigation requests carry
  the negotiated plan header in their response future;
- `jobs`: typed `#[job]` handlers registered at link time, one installed queue
  in memory or over a `JobStore`, explicit backpressure, retry/backoff and
  attempt timeouts, leased claiming, a store conformance test, a unique job
  that joins a transaction on every backend, request-origin
  correlation, fixed-cardinality counters, timed removal of kept failures,
  a checked install that asks the store whether it is ready and falls back to
  memory (or refuses, after `require_store`), a `job-store` readiness check,
  rate-limited store-failure logging, and grace-bounded shutdown;
- `schedule`: interval, application-timezone/UTC daily, and one-shot timers
  that submit registered jobs, prevent overlap by default, coalesce missed
  ticks, and stop before job queues drain; process-local over a memory queue,
  and over a `JobStore` driven by a stored mark per schedule, which catches
  up one missed occurrence after a restart and lets one process of several
  submit each occurrence;
- `time`: validated IANA application time, aware local `now`/`today`, UTC
  conversion and half-open local-day query bounds, kept deliberately separate
  from absolute expiry and duration clocks;
- `i18n`: immutable embedded Fluent catalogs, request-task-local locale
  selection, fallback lookup, plural/select formatting, `NUMBER` (`icu_decimal`
  with its compiled Unicode data), localized path
  construction, document direction, and `Content-Language`;
- `cache`: typed JSON caching over a replaceable asynchronous byte-store
  contract, with expiration and invalidation plus a bounded process-local LRU
  default; pages can opt into anonymous complete-document caching with TTL,
  tags, and path/tag revalidation;
- `validation`: deterministic field-error collection, common typed-input
  rules, custom checks, and structured HTTP 422 RPC failures that compose with
  `rahti::Result`;
- link-time component RPC registration;
- behind the optional `ws` cargo feature: `rahti::ws` — the socket endpoint,
  the `Socket`/`TypedSocketSender` conversation types, link-time socket
  registration, same-origin handshake check, bounded queues that drain
  replies under input pressure, and PulsePoint heartbeat replies (see
  `websockets.md`);
- behind the optional `mcp` cargo feature: the bearer-protected Streamable
  HTTP endpoint, its relative canonical redirect, and public discovery;
- behind the optional `a2a` cargo feature: `rahti::a2a` — the public Agent
  Card and the bearer-protected A2A 1.0 JSON-RPC endpoint for the
  application's declared skills and handler, with named caller credentials,
  text and data parts, in-memory tasks, and streamed task updates, mounted
  only when its origin and a credential are configured (see `a2a.md`);
- behind the optional `a2a-client` cargo feature: `rahti::a2a::Client`, which
  discovers another agent through its Agent Card and exchanges messages and
  tasks with it over HTTPS;
- public-directory resolution;
- in-process static export through the real application router, including
  guarded output ownership, public-asset copying, and a route-by-route report;
- `stalled`: how long a browser may leave a socket frame or a streamed rpc's
  event unread, and the watch that lets go of such a stream;
- `listen`: the server's listener — `PORT` and `HOST` override the configured
  address so a deployment needs no code change, a configured wildcard binds
  the loopback in dev mode so a development server stays on its machine, and
  a busy port falls forward to the next free one in dev mode while release
  treats it as an error;
- `local_url`: where to open a browser for a listener, printing a wildcard
  bind address as the loopback of its own family (`127.0.0.1`, `[::1]`)
  because `0.0.0.0` is not a destination and `localhost` names both families;
- `serve`: answering on that listener until the process is told to stop, with
  the peer's address on every request; a client that stops
  reading its response or sending its request never holds the shutdown, and a
  request that may change something is finished when its client leaves;
- development reload routes, the token-protected status and shutdown routes
  tooling reads from `.rahti/dev-server.json`, and graceful-shutdown
  coordination — `shutdown_signal` for Ctrl+C, a service manager's signal or a
  request from inside the process, and
  `begin_shutdown` for a host that says when instead of waiting to be told,
  which is every native package;
- in the development client, a simulated native bridge: `?rahti-native=android`
  or `?rahti-native=windows` publishes `window.rahtiNative` with that
  platform's allowlist in a browser tab, records each `invoke` in
  `.rahti/dev.log` as a `native` entry, and runs the web fallback. It never
  replaces a real bridge and does not exist outside development mode;
- in the development client, a reload as soon as a replaced server listens
  (`/__rahti/dev/boot`, asked several times a second once the event stream
  ends), and the state of the build that will replace the server
  (`/__rahti/dev/build`): a badge while it runs and the compiler's output
  over the page when it fails;
- behind the default `dev-watch` cargo feature: the `public/` filesystem
  watcher. A Windows native debug run serves the checkout and uses the same
  fast asset reload as the web host. Android cannot read the host directory
  and stages the tree embedded in its package, which a content fingerprint
  replaces when a new build carries different files. A release host forces
  development mode off, leaving the reload routes and watcher inert. A file
  a `.gitignore` leaves out of Git is stored data and reloads nothing, unless
  it is a stylesheet or a script;
- `testing::Client`: a cookie-keeping browser over the generated router for
  application tests — sessions, CSRF tokens and `pp.rpc` calls carried from
  one request to the next (see `testing.md`);
- behind the optional `browser-test` cargo feature: `rahti::browser`, a
  headless Chrome, Chromium or Edge driver for application tests — `serve`,
  `Browser::launch`, trusted input, `eval`, `wait_for`, `settle` (every
  request the page sent has been answered), and `errors` (see `testing.md`);
- the macros re-exported from `rahti-macros` — `html!`, `#[component]`,
  `#[rpc]`, `#[job]`, `shapes!`, and `#[socket]` only when `ws` is
  enabled, so the error for a socket without the feature names the feature
  rather than generated code.

### `rahti-macros`

- `html!` reads a template written as tokens — markup, quoted text, `{…}`
  bindings and `@{…}` values — with each `<script>`/`<style>` body one raw
  string, so JavaScript and CSS never meet the Rust lexer. The grammar is
  `rahti-js`' `template.rs`, which refuses authoring mistakes
  (`authoring.rs`) on the token that caused them. It separates
  Rust and client expressions and escapes interpolated data. It classifies
  each template (`template::kind`): a route file's, written per request; a
  client component's, written once as its definition by `into_client`, which
  turns `@{param}` into `{pp.props.param}`, another `@{…}` into a prop worked
  out per tag and `@{children}` into `<slot>`; or server markup, inlined
  into its writer's. Within a client definition Rust resolves nested
  calls to browser tags or server markup. Fixed server calls compose once
  per response with their imports and reactive children. A server leaf with
  Rust expressions travels in a named slot on each server-created instance. An uppercase-named
  tag is a component call: props map to the function's parameters by name,
  `on_…={…}` fills a `Callback`, other `{…}` values are written on a client
  component's tag, and the tag's children become its `children` argument. A
  `<>…</>` fragment roots a server component's siblings, written as they are.
- In an open tag it also decides attribute *presence*: an `@{…}` value writes
  its own name, so `None` writes no attribute, and a `bool` on one of the
  names HTML reads by presence writes `name=""` or nothing. The list of those
  names is in `template.rs`, consulted at compile time — the same `false` means
  opposite things on `disabled` and on `aria-hidden`. `@{..expr}` spreads an
  attribute set onto the element, and a tag carrying one builds its whole open
  tag through `rahti::AttrList` so that a later attribute replaces an earlier
  one instead of being written beside it. `{...object}` in the same place is
  the client spread: it is compiled as a binding of the block and served as
  the attribute the runtime spreads from. On a client component's tag the
  same spread is written on its `x-` tag, where the runtime makes each key a
  prop, and the script check types the object as `Rahti.Spread<Props>`.
- `html!` emits authored `on…` handlers as inert `pp-on*` metadata, so neither
  initial parsing nor re-rendering asks the browser to compile inline code.
  PulsePoint installs registered listeners and removes the metadata.
- `html!` compiles every `{…}` binding, `on…` handler, `pp-for` collection
  and bare `<script>` body through `rahti-js` and registers the result under
  the source the runtime reads back off the page. A component script leaves
  only `<script pp-script="…" pp-data='[…]'>` in the markup, its `@{…}`
  values rendered as JSON. Client code that is not JavaScript, and a `{…}` expression
  hidden in quoted text, are compile errors.
- Each `pp.rpc("name", …)` call in that client code is checked against the
  `#[rpc]` it names: `html!` emits constants that reference the rpc's hidden
  signature by name in the template's own module, and evaluates
  `rahti::rpc_check` over the payload's object-literal keys and conservative
  literal value shapes. An unknown name,
  an unknown key, a missing required parameter, and a name that is not a
  string literal are compile errors on the template. Nothing reaches the
  client registry or the runtime.
- `html!` refuses a name client code reads that nothing supplies
  (`rahti-js`' `scope.rs`, which `cargo rahti restart` and `dev` run on an
  edited template before they build): a script's own declarations, `pp` and
  the window for a script; the file's script, the enclosing `pp-for` rows,
  `pp`, the event and the window for a binding or handler in a route file or
  a client component. A template built in a `let` or a function, and a
  server component's markup, land in whichever template places them, and
  are read there by the build's script check.
- `#[component]` validates a PascalCase function and generates the hidden
  named-props companion the tag form calls through. For a client component
  it also writes the static `Definition`, keyed `file#Function`, renders the
  function's body as its tag from its parameters, checks the components its
  markup places, and implements `ClientComponent`, `TakesClientCode`, and
  `Nests` when it works out no value per tag; a server component implements
  `RendersOnServer`.
- `#[rpc]` preserves the Rust function and generates its request shim,
  registry entry, and the hidden `__RAHTI_RPC_<name>` signature constant
  (`rahti::rpc_check::Signature`) that `pp.rpc` calls are checked against. `#[rpc(auth)]` adds a session check to the shim, ahead of
  reading the payload; `auth` is the only argument the attribute takes.
  The shim runs the function with its request's extensions readable through
  `rahti::rpc_extension::<T>()`.
- `#[job]` preserves the Rust function and adds a shim that reads its stored
  arguments, a link-time `JobEntry`, and a variant-less enum of the same name
  whose `enqueue`, `enqueue_at`, `enqueue_after`, `enqueue_unique`,
  `request`, `payload` and `NAME` make an enqueue a checked call. It refuses a job outside `src/jobs.rs` or `src/jobs/`.
- `#[socket]` preserves the Rust function and generates the shim that reads
  the connection's first frame into the parameters, plus its registry entry.
  `#[socket(auth)]` marks the entry so the handshake is refused with a 401
  before the upgrade; `auth` is again the only argument.

### `rahti-js`

Owns the template grammar: `template::parse` reads the tokens inside
`html! { … }` into the writes a page is made of and the list of its client
code — each binding, handler, `pp-for` collection and script, with the loops
it is written in and where it was written. `html!` calls it to render;
`rahti-build`'s script check calls it to hand the same code to a type
checker, so the two never read a template differently.

Compiles client code ahead of time for `html!`: parses a binding, handler or
component script with a JavaScript parser, finds the names it reads, and
returns the registry function — `(scope) => value`, `function (scope,
event)`, or `function (pp, __pp_server)` returning the script's top-level
bindings. `rpc_calls` lists the `pp.rpc` calls in a piece of client code —
the name, the payload's keys and conservative literal shapes, and their byte
spans — for `html!` to check. `free_names` lists the names a piece of client
code reads without declaring, and `is_global` says which of them the window
supplies.
Used at compile time only; `rahti` does not depend on it.

### `rahti-build`

On every relevant Cargo build it:

- reads `rahti.config.json`;
- scans route convention files and `src/components/`, nested directories
  included;
- validates route, RPC, and socket-name conflicts;
- parses RPC declarations into the versioned `rpcContracts` agent inventory: source
  locations, scoped URLs, parameters, response types, auth, transports, and
  explicit checking limits; and follows each parameter and response type
  through `use` declarations and module files to write its JSON as a
  TypeScript shape, with the named declarations in `rpcTypes` per file;
- reads `src/jobs.rs` and `src/jobs/` into the manifest's `jobs` inventory and
  refuses two jobs sharing a stored name;
- generates routes, modules, `.rahti/manifest.json`,
  `.rahti/rpc-shapes.tsv`, and `.rahti/contracts.d.ts` — every `#[rpc]` and
  `#[socket]` as TypeScript declarations, one namespace per file under
  `Rahti`, in the form the runtime's `PulsePoint.ComponentRuntime` takes,
  with `Rahti.Response<"name">` and `Rahti.Payload<"name">` naming any rpc's
  response and payload, `Rahti.Frame<"name">` what a socket's script
  receives, and each socket's frames typed from its handler's
  `recv::<T>()` and `send(&…)`;
- when `db` is configured, generates `src/models/mod.rs` and
  `src/migrations/mod.rs` — including the `Migrator` — without depending on
  SeaORM or reading any of its code. The files they declare are read from
  `db.models` and `db.migrations`; a directory other than the default is
  reached by a `#[path]` on each declaration, so `src/lib.rs` never changes;
- compiles or copies CSS;
- validates configured locale identifiers and Fluent catalogs, then embeds
  their sources into the generated router;
- emits Cargo watch directives for every relevant path.

It also exports `dev_server`, the one reading of a running development server:
liveness, source files changed since boot, the per-boot browser report, and job
health. `cargo rahti status` and the MCP tools both go through it.

It also exports `build_output`, which measures cargo's build directories
(`target/`, wherever `CARGO_TARGET_DIR` puts it, and `native/target/`) and
removes the build variants and incremental caches nothing has written for
three days, sparing every variant the build that just ran reported. It
records each sweep in `.rahti/build-output.json`, which `dev_server` reports
as `buildOutput`. Only a directory cargo marked — `CACHEDIR.TAG`, or the
`.rustc_info.json` it rewrites on every build — is swept; one with neither is
reported as `unrecognized`, never measured as empty.

It also exports `script_check`, which runs the TypeScript compiler
(`tsc -p jsconfig.json`, the project's own or one on `PATH`, never downloaded)
over the scripts in `public/js/` and records the result in
`.rahti/script-check.json`. Every error is listed. Without TypeScript the
check fails and says how to install it. A change
to `.rahti/contracts.d.ts` makes a recorded result stale, as a script edit
does. A passed result records a hash of everything the compiler read, and a
later check that would read the same reuses it instead of running `tsc`.

Generated Rust goes through rustfmt before it is written, and only when it
has to: the build's `OUT_DIR` remembers, per file, the text `codegen`
produced and the formatted text, and a build that produces the same text
over an untouched file spawns no formatter.

It also exports `template_scripts`, which the check runs first: every
`<script>` of every template under `src/` (test directories aside) is written
to `.rahti/check/` as the function the runtime runs it as, typed with its
file's contracts, and a compiler error in one is mapped back to the Rust
file, line and column. `server_values` gives each `pp.props` value a route
file's code reads a type
when the enclosing function binds the name once and plainly — a parameter,
an extractor's pattern, a declared type, a call to a function of the crate
with a declared return type or to one of the Rahti functions it lists, a
`let Some(…) = … else`, a struct literal — and leaves every other value `any`, recording for each
one the file, line and column of its read, the line its name is bound on,
and which of those forms it is not, which `status` and `check` list. MCP lists source locations. `markup` writes each
`{binding}`, handler and `pp-for` collection of a block as one line after
its script, inside the loops it is written in, for the blocks whose scope
`html!` itself treats as certain: those with exactly one script of their
own, and a client component's template with none, which is written as an
empty script of its own. A client component's `pp.props` is typed from its
`#[component]` parameters, closed, and exported from its module as `Props`;
each `{…}` prop on a tag of that component is checked against it from the
file the tag is written in.

### `cargo-rahti`

- `cargo rahti fmt [--check] [path...]` formats authored `html!` nesting and
  attribute lists while preserving expressions, raw strings, comments, and
  attribute order. It excludes generated sources and leaves a block the
  build refuses for unquoted text as authored. It runs rustfmt over the same
  files first, so it is the one formatting command.

- MCP diagnostic summaries restrict output to categories and template
  sites. CLI screenshot capture respects `data-rahti-no-screenshot`.
- `cargo rahti security [table]` and MCP context kind `security` use the
  same manifest projection for guards, database locations and unknowns.
- `cargo rahti restart`, `stop` and `status` are the agent's apply step:
  build beside the running server, stop it gracefully, start a detached
  server from its own copy of the binary, print how long each phase took, and
  report whether it runs the current source. On Windows the server is created
  through WMI so it outlives an agent's job object. `restart` and `stop` take
  `--timeout <seconds>` (60 by default); `status --json` prints the report as
  JSON. The server's output goes to `.rahti/dev-server.log`, and both quote
  its end for a server that crashed. `restart` and
  `status` also report the type errors `tsc -p jsconfig.json` finds in the
  templates' scripts and in `public/js/` modules, and exit non-zero on one.
  `status` exits `0` exactly when its report is `ok`: a failure is no server,
  a server that crashed, source that does not compile, stale source, a script
  type error, an error a loaded page reported, a route with an error not
  loaded since, a backend error, a failed job store, or a visit that reached
  nothing or a named path that answered with a 4xx, and a note is never one. `restart` ends by sweeping
  stale build output and the build directories of dependency versions
  `Cargo.lock` no longer names.
- `cargo rahti clean [--dry-run] [--older-than <days>] [--all]` runs that
  sweep on request; `--all` is `cargo clean`.
- `cargo rahti check [--test <name-filter>] [--json]` is one verdict: `cargo check` over every
  target with warnings as failures, the formatter in check mode,
  `cargo test` (optionally filtered by test name), the script type-check, the search for a script function
  or a block of markup with its handlers written in more than one place,
  and what a running server's pages
  reported, as one list of problems, each with a file and line, a code and
  a next step. A server on older source is a note, which fails nothing.
- `cargo rahti docs [words...] [--in <document>]` prints one section of the
  project's convention documents. Exact headings, recognized symptoms and
  diagnostic codes, then ordinary search guide CLI and MCP lookup
  (`rahti-build`'s `conventions.rs`); `cargo rahti explain <CODE>` prints a
  refusal code's entry (`rahti-js`' `explain.rs`): the rule, a wrong form
  beside the right one, and the section that teaches it.
- `cargo rahti generate page <route> [--rpc <name>]` writes a `page.rs`, the
  `#[rpc]` its form calls, and a test module, all of which compile,
  type-check and pass as written.
- `cargo rahti generate job <name> [--params name:Type,...]` adds a `#[job]`
  to `src/jobs.rs`, declares the module, and installs the queue. `cargo rahti generate job-store` adds the
  application-owned SeaORM adapter and the entities and migrations of its
  `job` and `job_schedule` tables, and `cargo rahti generate session-store`
  adds the session adapter with its `session` entity and migration, from
  `crates/cargo-rahti/assets/templates/`, which a test holds byte-identical to
  the copies this workspace proves.
- `cargo rahti new <name>` scaffolds a project and records hashes of owned
  scaffold files. `--tailwind`, `--db [backend]`, `--ws`, `--mcp`, and `--a2a` answer its
  questions from the command line. `--local <path>` depends on a Rahti checkout by path. The scaffold includes
  `jsconfig.json` and `public/js/pp.d.ts`, which type the runtime for
  `// @ts-check` scripts; `jsconfig.json` also brings in the application's
  own `public/js/**/*.d.ts`, the generated `.rahti/contracts.d.ts`, and the
  template scripts under `.rahti/check/`.
- Opted-in A2A projects carry an application-owned text skill in
  `src/a2a_agent.rs`. The generated router mounts Agent Card discovery and
  a bearer-protected A2A 1.0 JSON-RPC endpoint when runtime settings are present.
  See [Agent2Agent](a2a.md).
- `cargo rahti build --static` runs the application binary in export mode,
  writing fixed pages and declared dynamic paths to `dist/` (or `--out`) and
  copying public assets without binding a listener.
- Every scaffolded project carries its own documentation, including a
  `README.md` with startup and test instructions, `AGENTS.md`, `CLAUDE.md`,
  and the applicable convention documents under
  `docs/conventions/`. The documents are embedded from copies in
  `crates/cargo-rahti/assets/docs/`, which a test holds byte-identical to
  the canonical set here.
- Every scaffolded project also carries a `.cargo/config.toml` whose `dev`
  alias makes `cargo dev` run `cargo rahti dev`: an edit inside a template
  is applied to the running server without a build and compiled afterwards,
  and any other Rust edit rebuilds and replaces the server.
- Every scaffolded project also carries a `.vscode/settings.json` that gives
  rust-analyzer its own build directory, so the editor never holds a file
  `cargo build` or `cargo rahti restart` has to replace; when a linker is
  refused anyway, restart names the file, the process holding it, and the fix.
- Every scaffolded project starts with a passing, area-organized test suite:
  `src/tests/mod.rs` collects focused modules, while `support.rs` drives the
  generated router in-process. The suite is included from `src/lib.rs` and
  run by `cargo test`. A database project also gets `database.rs`; its shared
  setup connects a file SQLite database and runs the migrations. The
  dev-dependencies the harness needs are written into the manifest, and
  `testing.md` is the shipped document for the structure.
- `cargo rahti upgrade` replaces only scaffold files whose recorded hashes
  still match, preserving user-edited files.
- `cargo rahti upgrade --force` takes edited files back: bare, the framework's
  own, leaving everything under `src/` except `src/main.rs` and `src/lib.rs`;
  with paths, only
  those. `Cargo.toml` is never forced, and an unknown path is refused. A file
  the ledger has no entry for is taken only when named.
- `cargo rahti upgrade` moves the `rahti` and `rahti-build` version pins to
  the running tool's version — forward only, never onto a `--local` path
  dependency or a floating requirement — because the framework ships in
  lockstep and a stale pin runs the new files against an older runtime.
- `cargo rahti upgrade --db`/`--ws`/`--mcp`/`--a2a` add a feature to a project that started
  without it. `Cargo.toml` and `.env` are never regenerated from a template,
  but `crates/cargo-rahti/src/wiring.rs` amends them — the version pins, the
  SeaORM dependencies, the test suite's dev-dependencies, the `ws`, `mcp` and
  `a2a` features on `rahti`, `DATABASE_URL`, a missing `RAHTI_A2A_TOKEN` — so the files the upgrade just wrote compile and
  run. Additive and idempotent, driven by
  `rahti.config.json` so a half-wired project is repaired by running it
  again.
- `--dry-run` previews an upgrade.
- `cargo rahti native <command>` is forwarded to `cargo-rahti-native`, a
  separately installed executable. The forwarding is a `Command` spawn and adds
  no dependency; a missing helper prints the line that installs it. Nothing
  else in `cargo-rahti` knows native packaging exists.

### `rahti-mcp`

The read-only MCP server uses the official Rust MCP SDK. Its tools are
`project_summary`, `list_projects`, `context`, `list_routes`, `list_components`, `list_rpcs`,
`list_sockets`, `list_jobs`, `list_database_artifacts`, `site_info`,
`validate_manifest`, `recent_diagnostics`, `server_status`,
`browser_status`, `explain`, and `docs`. Local clients launch
its stdio executable through `.mcp.json`; an opted-in application compiles the
same tools behind bearer-protected Streamable HTTP at `/mcp/`. It reads
`rahti.config.json`, generated `.rahti/manifest.json`, convention documents,
test references, the public `llms.txt`, and a bounded tail of `.rahti/dev.log`; it never mutates
the project or inherits a browser session. Generated RPC and socket auth
metadata is visible to tools, while private route policy remains runtime-owned
application code. Projects without the feature compile neither the HTTP
transport nor its routes. MCP projects live observations onto known route
patterns, source sites, failure codes and numeric measurements.

### `rahti-native`

In the separate `rahti-native` repository, with `cargo-rahti-native` beside it.
Optional, and Tauri-free so that it compiles and tests in an ordinary
workspace run:

- `AppPaths`: where an installed application's data, config, cache, database,
  uploads, spill directory, logs and staged assets are, per platform — and the
  rule that none of them is inside the installation directory;
- `EmbeddedServer`: a `127.0.0.1` listener on the port of the last launch, or
  an OS-assigned one when that is taken, with no API to bind anything else, and `RunningServer` with a bounded graceful shutdown
  that also fires Rahti's shutdown broadcast;
- the per-installation session key: generated on the device at first launch,
  DPAPI-encrypted on Windows, restored into `AUTH_SECRET` before the auth
  policy is built;
- `NativeConfig`: `rahti.native.json`, and the validation that refuses an
  identifier Android would reject before a build starts;
- the loopback gate, the security headers, and the `window.rahtiNative` bridge script —
  which attaches to the PulsePoint runtime without the bundle being touched.

### `cargo-rahti-native`

- `init` writes the application-owned Tauri shell under `native/` and
  `rahti.native.json` beside it. Additive, idempotent, and non-destructive:
  an edited file is left alone and reported, `--force` takes it back.
- `doctor` checks only what the selected target needs, installs nothing, and
  says what is missing, why, and which command supplies it.
- `icon` draws the application's icon set from one logo, inside each
  platform's safe zone.
- `build` checks the prerequisites, delegates to `cargo tauri build` or
  `cargo tauri android build`, and prints the absolute path of every
  artifact.
- `dev` runs the application under the framework's development server
  (`cargo rahti restart`, then `cargo rahti dev` unless `--detach`) and
  builds only a debug shell that opens that server: on Android an installed
  package reached through `adb reverse`, on Windows a window built with
  `cargo build` in `native/`. An edit is applied by the development server,
  as for a browser tab; the shell is rebuilt only when `native/` or
  `rahti.native.json` changes.

Neither crate is reachable from a web-only project: `native/` is excluded from
the project workspace, and `cargo-rahti-native` is a separate install.

## Implemented Feature Inventory

The current implementation covers:

- client code compiled ahead of time: a per-application registry of every
  binding, handler and component script, so the default Content-Security-
  Policy carries no `'unsafe-eval'` and requires Trusted Types with
  PulsePoint's single `pulsepoint` policy, and injected `{…}` markup cannot
  run new code — it is looked up as a name or a compiled binding's source,
  which is why values are escaped;

- dead-code reporting for application code: the generated router and
  component modules leave rustc's `dead_code` lint on, so an unused component,
  helper, or type under `app/` or `src/components/` is a `cargo check`
  warning, with `#[expect(dead_code, reason = "…")]` as the only exemption;

- optional server-side localization with configured Unicode locale
  identifiers, build-validated and binary-embedded Fluent catalogs,
  request-local lookup and fallback, named arguments, locale plural rules,
  `[locale]`/`[lang]` route validation, language direction, localized auth
  policy matching and redirects, `Content-Language`, and automatic static
  expansion when locale is a page's only dynamic segment;

- response compression in the generated router: Brotli or gzip by
  `Accept-Encoding` over pages, RPC and API answers, the client registry and
  public files, leaving event streams, small bodies and already-compressed
  media untouched. A body in memory is compressed in one call, and a public
  file once per process, after which it is answered from memory at the
  highest compression level;
- one layer stack per router: the generated router applies the framework's
  layers in a single `layer` call, written outermost first, and each route
  group's session guard and request pipeline in another, so a request passes
  them without the router copying its remaining layers at each one;
- versioned asset URLs: `rahti::asset(path)` puts a hash of the public
  directory and the client registry in a file's URL, served `immutable` for a
  year under the current version and `no-cache` under any other, with plain
  paths in development and static export;
- `public/js/app.js`, the application's file for its own client imports,
  which the scaffold's `main.js` imports before the first mount;
- module preloads: the static imports of `public/js/main.js` and of the
  `app.js` it imports, read once at
  startup and written as `<link rel="modulepreload">` into every document
  that loads the entry, under the entry's version when it has one;

- static, dynamic, catch-all, optional catch-all, and route-group paths;
- static site generation through the application's real startup and generated
  router: fixed pages automatically, dynamic pages through async
  `static_paths()`, request-resolved metadata intact, public assets copied,
  a redirect to an exported page written as a redirect document, and every
  other redirect, private routes, non-HTML responses, failures, and
  server-dependent browser calls named with their reason in the build report;
- shared layouts keep their DOM across app navigations. `pp.pathname()` follows
  the current path without query or fragment. `pp.searchParams()` exposes a
  read-only query snapshot. `pp.params()` reads the matched segments from
  the route description with types inferred from the route directories.
  History restores named scroll
  panes including positions at the origin. Rebuilt panes can opt into
  preserving their offset on push with `data-preserve-scroll="true"`.
- `Browser::expect_no_errors` waits for settling before checking console
  errors, uncaught exceptions and requests answered with 500 or more.
- nested layouts, nearest error boundaries, root 404, and unwrapped API routes;
- typed static and request-specific metadata inherited from root layout through
  nested layouts to the page, including titles and templates, descriptions,
  canonical links, language alternates, robots directives, Open Graph and Twitter fields, with the
  managed head synchronized after same-document navigation;
- `loading.rs` files: static markup rendered once at startup, listed in
  every description with its folder path, and shown in the browser for the
  deepest folder covering the path being opened, a dynamic segment matching
  any one segment;
- a page served with browser-safe server-rendered HTML in `<body>`
  (`<!--pp-ssr-->…<!--/pp-ssr-->`, omitted on `X-PP-Navigation: true` SPA
  fetches) beside one `<script type="application/json" pp-app>` holding the
  route's templates and inline definitions. In a versioned production build
  the client module supplies immutable definitions by import key. PulsePoint
  resolves only the reachable graph. The root layout's `<head>` is served as written.
- compiler-generated plans for mixed templates with one to four dynamic
  text or attribute writes. Ordinary templates need 192 literal bytes or
  a fixed tag, with exceptions for single-value components and nested
  placements. A parent joins eligible child plans by identity with a
  single cached structure per placement. Four
  16-bit offsets into the current HTML buffer locate request values.
  Route serialization reuses fixed JSON bytes and the initial page reuses
  projections where the sanitizer can handle each run independently.
- versioned browser plans for at least 160 fixed bytes. A full template
  supplies UTF-16 lengths and a 128-bit prefix of a SHA-256 digest of the
  asset prefix and length-delimited runs. Matching navigation sends the
  template values only. Explicit page caches retain complete templates.
- opt-in `data-rahti-hydrate="visible"` wrappers around projected client
  leaves. An intersection or early interaction activates each instance.
- direct assembly of the server projection and route JSON in the response
  buffer. The JSON writer uses SSE2 on x86-64 to locate possible escapes
  and applies the same escaping rules on every target. Adjacent
  byte-identical empty projected hosts share the work of
  sanitizing their markup within a single response.
- selective hydration of compatible layout and page DOM, including projected
  leaf component bodies. The runtime adopts elements during native connection
  and builds missing or incompatible nodes from the trusted template.
- first-paint layout classes from server-computed div wrappers around a default slot,
- multiple root layouts, told apart by the first route file of the next
  description, and the full browser load PulsePoint performs when a
  navigation crosses two of them;
- server components rendered into their writer's markup, and client
  components defined once as custom elements (`x-` plus the function's name),
  with Rust parameters as typed props, `Callback<T>` callbacks, children at
  `<slot>`, and a component `<style>` scoped to its tag;
- Axum extractors in page handlers, including path parameters and query
  strings — with extractor rejections landing outside the error boundary;
- server HTML interpolation, browser expression passthrough, safe script
  seeding, trusted `Html`, optional fragments, concatenated fragments, `@{children}`;
- server values that can never become client code: braces escaped one
  layer in every value and spread, a value client code reads sent as JSON
  data beside the script and never into its source, a non-string prop
  written as a JSON binding the runtime reads without running anything,
  compile-time refusal of Rust code in a `{…}` binding, and a
  render-time refusal of a handler from a data spread;
- local and dependency-provided components, nested components, and children;
- nested component module directories with Rust-valid module names;
- isolated component instances and component-owned RPCs;
- PulsePoint state and the complete v2 hook/runtime surface documented in
  `pulsepoint.md` and its companion guides (hooks, performance, web APIs,
  navigation), with native event bindings evaluated only when events fire,
  including long names such as `onlostpointercapture`;
- JSON RPCs, fallible RPCs, component dispatch, CSRF, server streaming whose
  producer can wait for its reader to leave,
  uploads with progress, a limit of files per request,
  buffered/spilled files, direct streaming uploads, and `attachment` for a
  download's name;
- optional WebSockets behind rahti's `ws` feature: `#[socket]` functions in
  pages and components, one app-wide endpoint dispatching by name from the
  link-time registry, arguments as the connection's first frame, a same-origin
  handshake check, `#[socket(auth)]` refusing the upgrade without a session,
  shutdown-aware connections, a size limit per message, a drop of browsers
  that went silent or stopped reading, cloneable `TypedSocketSender`s, and rooms
  over a `tokio::sync::broadcast` channel of `Encoded` frames, each written
  as JSON once, which each handler reads — chosen at
  `cargo rahti new --ws`, and absent from a project that did not ask;
- static asset fallback, configurable public directory, development reload,
  CSS hot swapping, browser/backend diagnostic capture, graceful shutdown;
- Tailwind, plain CSS, and externally managed CSS modes;
- the Tailwind scaffold supplies the browser `twMerge` global for explicit
  class-conflict resolution; plain CSS has no helper and Rust has no merger
  dependency;
- loading a JSON data file with a generated migration (`generate data`): the
  file checked against the entity's columns before anything is written, one
  transaction, taken keys refused, and a rollback of the rows it added.
  Text keys ignore case and surrounding spaces unless given `--exact`.
  The database's own equality checks still apply. Keys
  that belong to another table fill it from the same file (`--link`). The
  generator reads the entities through `rahti_build::db_catalog`;
- an optional SeaORM database: a scaffold choice of backend, generated module
  wiring for `src/models/` and a generated `Migrator` for `src/migrations/`,
  and a process-wide connection reached without handler state, with pool
  settings for a file or for a server across a network — the framework
  itself depends on no ORM. The application forwards development metrics
  to bounded per-operation summaries. Agent context includes static query
  candidates, measured samples and advisory database findings. The build
  indexes model declarations, relation attributes, migration builders and
  direct table usages for CLI and MCP table inspection. Database tooling
  generates entities, migrations and tests, checks isolated SQLite schemas
  and plans, verifies PostgreSQL public schema metadata through read-only
  psql queries, summarizes saved PostgreSQL and MySQL plans, compares bounded
  snapshots, counts reported rows and times explicit pool and transaction
  futures. Browser traces flag rapid repeats of the same RPC in one step.
- authentication as a signed session cookie, stateless or recorded in an
  application-owned store for sign-out and per-account revocation, plus an app-owned route
  policy: public-first or private-first, subtree-covering route scopes,
  `?next=` round-tripping with open-redirect refusal, and `#[rpc(auth)]` for
  the call as opposed to the page — user storage and password checking are the
  application's (a `user` table and argon2id in `src/auth.rs`, typically), and
  the framework stores no users, sees no password, and ships no OAuth provider
  and no role system; session lifetime comes from `SESSION_LIFETIME_HOURS`,
  while the application explicitly chooses fixed or sliding expiry;
- authorization through application-defined named abilities, typed session and
  resource policies, optional before hooks, and fail-closed decisions that
  distinguish an unauthenticated caller from an authenticated but forbidden
  one without inventing a role or permission model;
- application-wide security middleware around the complete generated router:
  a PulsePoint-compatible content security policy, browser security headers,
  production-only HSTS, and validated startup overrides that cannot silently
  replace a response-owned header;
- a bounded process-local sliding-window rate limiter outside application,
  authentication, and CSRF work, with validated client-IP selection, explicit
  trusted-proxy opt-in, exemptions for real public files and framework health
  traffic, RPC-compatible 429 failures, and limit/reset headers;
- an ordered application request pipeline around matched pages, APIs, and
  RPCs: middleware can mutate the owned request, unwind over the response in
  reverse order, or short-circuit application work without escaping the
  framework's CSRF, rate-limit, security-header, or observability boundaries;
- production observability through request correlation, bounded JSONL request
  and application events, fixed-cardinality process metrics, and
  framework-owned liveness/readiness endpoints whose named dependency checks
  run concurrently under a common timeout;
- error handling that sends page failures and panics to the nearest boundary,
  preserves the RPC error wire format, emits Problem Details for unbounded HTTP
  failures and, to a client that asks for JSON, for the 404, 405 and 429 no
  handler answers, redacts private server diagnostics in production, correlates the
  response with its request, and prevents failures from being cached; the
  bundled PulsePoint client exposes structured `RuntimeRpcError` fields and client
  component error boundaries;
- deterministic typed-input validation through `Validator`, including common
  rules, custom checks, named field messages that call a field by its label
  (`label`, or the humanized wire name), and structured HTTP 422 RPC
  failures while malformed or mistyped payloads remain HTTP 400;
- application-data caching through a backend-neutral async `CacheStore`, a
  typed JSON facade, explicit expiration/removal/clear operations, and a
  bounded in-memory LRU default; a public deterministic page can separately
  opt into anonymous complete-document caching with TTL and tags, and
  successful authoritative writes can explicitly revalidate a concrete path
  or tag; no distributed adapter or implicit caching is implied;
- typed background jobs through `#[job]`, with compile-checked enqueues, a
  bounded memory queue or an application-owned durable store, transactional
  enqueue, a job's own run time (`enqueue_at`, `enqueue_after`), leased
  claiming with crash recovery, retries and backoff, attempt
  timeouts, unique keys, request-origin correlation, fixed-cardinality metrics,
  failures retained for a set time, a memory fallback with a failing
  `/ready` check when the store's tables are missing at startup, and
  grace-bounded shutdown;
- task scheduling for intervals, one-shot instants, and daily
  application-timezone or UTC wall times, submitting registered jobs with
  overlap prevention by default, missed-tick coalescing, bounded-queue
  behavior, and shutdown ordering ahead of job-queue drain; durable over a
  job store, with catch-up after downtime and one submission per occurrence
  across processes;
- application time fixed once at startup from a validated IANA
  `APP_TIMEZONE`, defaulting to UTC, with aware local `now`/`today`, UTC
  conversion, DST-correct half-open local-day query bounds, and deliberate
  separation from absolute expiration and duration clocks;
- one public origin, `APP_URL`, read with `rahti::app_url()` and by every
  feature that names the application's address — the Agent2Agent card, with
  the bound address standing in for it in development mode, and the HTTP MCP
  endpoint's admitted host and browser origin, which the generated router
  passes to `rahti::mcp::http_routes` before the listener binds, so without
  `APP_URL` it admits the loopback host and no browser origin;
- generated manifest metadata for routes, layouts, errors, loading regions,
  components, RPCs, sockets, jobs, and the database;
- RPC wire shapes: each `#[rpc]`'s payload and response read from source as
  TypeScript, Serde attributes included, with a status saying how much of
  the shape the source accounted for;
- payloads followed at compile time: a `pp.rpc` payload a script builds from
  its own helper function or `const` object is followed to its literals, so
  a required parameter it no longer sends is refused at the call;
- response reads checked at compile time: a field a component script reads
  directly off an awaited `pp.rpc` result, or off one a helper of the script
  hands back, is refused when the response's shape does not have it;
- state reads checked at compile time: a state that only ever holds one
  rpc's response has each field read off it — in the script, in bindings and
  handlers, and in the rows of a `pp-for` over it or over a list a script
  function filters or picks from it — refused when the response does not
  have it. A state that starts from a server value holds that value or the
  response it is then given, and a field neither has is refused;
- server value reads checked at compile time: a field read off a script's
  `const name = pp.props.value`, or off a row of it, is refused by the compiler when
  the struct the value is made of has no such field. The build lists every
  `pub` struct of the application that derives `Serialize`, and
  `rahti::shapes!()`, written at the end of the generated `src/routes.rs`,
  gives each a shape the compiler can follow a read through. A read off a
  server value whose struct its file keeps private is a
  `RAHTI_PRIVATE_SERVER_VALUE` warning naming the struct;
- props as the signature, per component: every prop is a `#[component]`
  parameter, a value the server knows, a `rahti::client::Prop<T>` for a
  `{…}` value, or a `rahti::client::Callback<T>`. Every prop on a tag,
  `{…}` ones included, is a field of the component's props struct, so a
  name no parameter has is rustc's "no field named" at the tag; a `{…}`
  handed to a value the server knows fails `FromBinding`; a `Prop` or
  `Callback` outside an `Option` that a tag leaves out is a const panic at
  the tag (`RAHTI_PROP_MISSING`, from the component's
  `rahti::client::Required` list); a `pp.props.name` no parameter declares
  is refused in the component (`RAHTI_PROP_UNDECLARED`), any `pp.props`
  read in a route file (`RAHTI_PROPS_IN_ROUTE_FILE`), `pp.props.children`
  anywhere (`RAHTI_CHILDREN_AS_PROP`), and so is a
  script's `@typedef … Props` (`RAHTI_PROPS_TYPEDEF`) and a `Prop` or
  `Callback` on a server component (`RAHTI_BINDING_ON_SERVER_COMPONENT`).
  A tag's Rust value is held to its parameter's type where it is written,
  and coerced as a call would coerce it;
- rpc calls held to their file: a `pp.rpc` naming an rpc another file
  declares is refused with that file (`RAHTI_RPC_OTHER_FILE`), and an rpc or
  socket name two files claim where one namespace holds both is a compile
  error in the generated router naming both files;
- names checked at compile time: a name a script, a binding or a handler
  reads that the block's script does not declare, no enclosing `pp-for`
  supplies, and the window does not have is refused on the name, with the
  nearest declared name when there is one;
- an agent apply loop: `cargo rahti restart`, `status` and `stop`, with stale
  source detection, per-boot browser and job reports, and matching MCP tools;
- bounded build output: `cargo rahti restart` removes the cargo build
  variants of dependency versions an upgrade replaced, and the variants and
  incremental caches nothing has written for three days,
  `cargo rahti clean` does so on request, and `status` reports the measured size, with a `build-output` note past
  `buildOutput.warnAtGiB`;
- a status verdict: `cargo rahti status` exits `0` exactly when nothing
  failed, and its report carries `ok`, `failures` and `notes`;
- a verdict that says what it covers: `browser.coverage` and `note[untested]`
  list the manifest's pages nothing loaded under the boot,
  `note[answered-early]` those application middleware answered for, and a route's
  errors are carried across a restart as `carried` records, failing `status`
  as `unresolved` until the route loads again;
- browser problems listed once each, errors first, with a count, the routes,
  and the frames of the stack that are the application's;
- the Rust line of failing client code: `html!` records the file and line of
  every binding, handler and script in a build with debug assertions
  (`rahti::client::ClientOrigin`), and the development server writes the
  matching places into a browser record as `at`;
- page visibility in the development diagnostics: each load records whether
  the page was shown and whether an animation frame ran, and `status`,
  `check` and MCP `browser_status` note the routes tested on a page that was
  not painted (`no-frame`, with the cause `hidden`, `left` or `visible`);
- component tags in a layout: on each painted page the development client also
  finds a component's or a route's tag that is the item of a flex or grid
  container in place of its root, where a root's `flex-grow` or grid
  placement does nothing or a scroller grew past the container;
  `component_box_note` in `rahti-build` words the note and the rule to write;
- collapsed content: the development client measures each painted page and
  `status`, `check` and MCP note an element of almost no height over its own
  content (`collapsed`), with the flex column that shrank it as the cause;
- unreadable text: the development client compares each text's colour with the
  one behind it, `status --visit` shows each page in both colour schemes, and
  `unreadable_note` in `rahti-build` names the element and its surface;
- rounded integers: a development server reads what it sends to scripts
  (`exact.rs`), and `rounded_note` in `rahti-build` names an integer past the
  browser's limit with its Rust type and field;
- streams that leave a browser no connection: `crates/rahti/src/open_streams.rs`
  counts what each browser holds open while a development server records;
- calls production would refuse: a development server counts the calls of each
  page's scripts against production's default budget, and `over_budget_note` in
  `rahti-build` names the page;
- API coverage: the development server counts the answers of each declared
  endpoint, and `status` and MCP `server_status` say which nothing called;
- routes typed in Git Bash on Windows, which rewrites them into file paths,
  read by the CLI as they were typed;
- pages loaded on request: `cargo rahti status --visit` opens the untested
  and unpainted routes, or the paths it is given, in a headless Chrome or
  Edge driven over the DevTools protocol, localized ones in the default
  locale, then reports, failing when it reached nothing it was sent to; `--sign-in` signs it in first through the
  application's own sign-in rpc, `--browser-session` requests a temporary
  in-memory local session handoff approved in the user's open browser tab
  (redeemed via single-use localhost token, revocable with `--revoke-session`
  or the browser badge), and `--screenshot` (with optional `--full-page` and
  `--viewport <WxH>`) captures PNGs under `.rahti/screenshots/` for painted
  pages only;
- native-picker state in browser tests: `rahti::browser` reads `:open` and
  calls `showPicker()`, and `cargo rahti check` notes picker behaviour no
  test reads;
- a release record: `changelog.md`, which stays in this workspace, lists
  each release's breaking changes, `stability.md` the surface an application
  builds on, and `cargo rahti upgrade` names the
  project files a crossed change touches;
- browser-script type-checking: a `public/js/` script that starts with
  `// @ts-check` is checked against the scaffolded `jsconfig.json` and
  `public/js/pp.d.ts` by the installed TypeScript compiler, and its errors are
  reported by `cargo rahti restart` and `status`. MCP gives the count;
- template-script type-checking: every template's `<script>`, with its
  block's bindings, handlers and `pp-for` rows, is written to `.rahti/check/`
  and checked by the same compiler against the file's `#[rpc]`s and the
  application's `#[socket]`s, with errors reported at the Rust file, line and
  column; `@{…}` server values are typed from the function that binds them,
  a client component's parameters type `pp.props`, closed, and the props on
  its tags, a component with no `<script>` included,
  and the report counts typed and open values;
- compile-time authoring refusals in `html!`: JSX forms, directives that do
  not exist, a name nothing supplies, a prop no parameter declares, a
  second `<script>` in a block, and a field an rpc response, a state holding
  one, or a server value does not have;
- `<>…</>` fragment roots — components with their own state inside table
  rows and sections and inside `<svg>`, and unnamed grouping where no
  wrapper can live (`<select>`) — and single-component composition roots;
- attribute presence from the value — `Option::None` and a `false` on an
  HTML boolean attribute write nothing — and `@{..expr}` attribute spreads;
- the client spread `{...object}` of a JavaScript object into an element's
  attributes, and `style={cssText}` for a dynamic style;
- `cargo rahti fmt` for Rust and authored `html!` markup, and
  `cargo rahti generate page`, `generate component`, `generate job`,
  `generate table`, `generate data`, `generate db-probe`, `generate
  job-store`, `generate session-store` and `generate native-routes`, with
  read-only help
  at any argument position after `generate`;
- debug locations for bindings and component calls in renderer failures,
  including the writer of forwarded children when known;
- client code written once: `cargo rahti check` reports a script function
  or a block of markup with its handlers written in more than one place
  (`RAHTI_DUPLICATE_CLIENT_CODE`), a
  caller's binding spread below the root of a component that has a script
  reaches the element as a prop its root carries, evaluated in the caller's
  scope, and shared functions live in a typed module
  under `public/js/`;
- fields that lose what is typed: `cargo rahti check` notes a field that
  shows a bound value with no handler to take an edit
  (`RAHTI_UNHANDLED_FIELD`);
- an agent's working loop in the CLI: `cargo rahti check` for one verdict
  with a next step per problem, `cargo rahti docs` for one section of the
  convention documents, and `cargo rahti explain` for a refusal's code, with
  the MCP `docs` and `explain` tools giving the same answers;
- a code on every refusal: `html!`, `#[component]`, `#[rpc]`, `#[job]` and
  `#[socket]` report `rahti[RAHTI_…]` and end with the command that explains
  it, and a type that cannot stand where it was written is reported through
  `#[diagnostic::on_unimplemented]` with the fix and its code;
- script types the template already states: the event of a handler's
  function and the error a `pp.rpc` call throws are typed by the script
  check, so neither is cast;
- a short scaffold guide: `AGENTS.md` is the command loop, one page in one
  file, the eleven rules broken most often, optional collection design
  guidance in `application-design.md` and a reading index, and the
  complete rules are the project's `docs/conventions/rules.md`;
- browser tests through `rahti::browser`, behind the `browser-test` cargo
  feature: the installed Chrome, Chromium or Edge driven headless over the
  DevTools protocol against the application's own router;
- agent context from the generated manifest, test references and browser
  evidence through `context`, `inspect`, `diagnose` and MCP, including
  private-page sign-in candidates and authenticated visit confirmation,
  task ranking, runtime session classifications, cache dependency hints,
  explicit performance budgets, linked browser RPC and database timelines,
  saved execution plan comparisons, transport-aware capability discovery,
  reverse file impact and route
  verification plans with test filters, callable guards and paint gaps,
  short reports that start with ranked findings (`--full` for the rest),
  queries followed through awaited helpers, methods and joins to whole-table
  reads, reads that could go together and writes that commit one by one,
  development page timings by pattern and
  mode, document size, advisory performance findings, component declarations,
  Rust calls and candidate references, script
  bindings, same-module socket helpers, typed delegated frames and typed stream event schemas; `cargo rahti check`
  names each line that leaves a socket's frames untyped, as
  `note[socket-frames-open]`.
  Stdio callers can select a project configured by the launcher;
- a simulated distance to the database for one `profile`, which counts the
  trips each request made and how many waited for an earlier one;
- explicit local browser exercises through `stress`, `profile` and
  `test --journeys` for bounded calls, browser and process memory, render
  samples, cross-document UI assertions, opt-in failure replay and
  failure minimization, opt-in large allocation tracking, local MCP
  history with regression flags, failure triage, Windows allocation
  stacks and traces linking RPC identity, scope reads, DOM changes,
  component candidates and sockets (see `testing.md`);
- optional read-only MCP project inspection over local stdio and secured
  Streamable HTTP, selected with `cargo rahti new --mcp`, with public
  `llms.txt` and well-known discovery, and absent from an application that did
  not ask;
- optional Agent2Agent support, selected with `cargo rahti new --a2a` or
  `upgrade --a2a`: public Agent Card discovery and a bearer-protected A2A 1.0
  JSON-RPC endpoint where application-owned skills answer text and data
  messages directly or as tasks, with per-caller credentials, task reading,
  listing, cancellation and streamed updates, reserved `/a2a` and
  `/.well-known/agent-card.json`, an `a2a` entry in the manifest, and an
  optional client for calling other agents; absent from an application that
  did not ask;
- scaffold creation — including each project's own `AGENTS.md`, `CLAUDE.md`,
  convention documentation, and a passing test suite in `src/tests/` — and
  non-destructive upgrades;
- optional native packaging for Windows and Android: the existing application's
  Rust backend compiled for the platform, serving the existing generated router
  on a loopback socket to a system WebView, with packaged application paths, a
  per-installation session key, a launch-scoped loopback gate, and a thirteen-entry
  native command allowlist, and development reload for application Rust and
  assets — opt-in through a separate `cargo-rahti-native` install and an
  application-owned `native/` shell, and absent from a project that did not
  ask. Not a translation of HTML into platform widgets: see
  `native-packaging.md`.

## Source-of-Truth Order

Use this order when behavior is unclear:

1. executable tests;
2. implementation in `crates/`;
3. generated output (`src/routes.rs`, `.rahti/manifest.json`);
4. examples in `src/app/` and `src/components/`;
5. these convention documents.

Generated output is evidence, not an editing surface.

## The Browser Runtime Asset

PulsePoint ships as a prebuilt bundle; building the application does not
rebuild or bundle that runtime. `html!` compiles authored client bindings and
scripts ahead of time through `rahti-js` into `/_rahti/client.js`. Both the
shipped runtime asset and that generated registry are needed to mount a
page.

The canonical runtime asset in this workspace is:

```text
crates/cargo-rahti/assets/js/pp-reactive-v2.min.js
```

A scaffolded application's `public/js/main.js` imports the minified runtime and the client registry
(`/_rahti/client.js`) by relative paths, so both follow the entry's versioned
URL, and calls `pp.mount()` once the DOM is ready. The
Tailwind entry also imports the bundled class-merging helper and publishes
`globalThis.twMerge` before mounting; the plain entry does not. This does not
automatically merge static class attributes. The agent contract and a
compiled binding example are in `configuration-and-tooling.md`.
