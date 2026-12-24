# Rahti Agent Guide

## Purpose

This repository is the Rahti framework workspace: the crates under `crates/`,
the canonical convention documentation under `docs/conventions/`, and the
scaffold assets that `cargo rahti new` ships into every new application. No
application lives here — users scaffold their own with `cargo rahti new`, the
way `npx create-next-app` scaffolds a Next.js project. Treat the
implementation and the crate test suites as the source of truth, and keep the
convention documentation synchronized whenever a framework rule changes.

Rahti is a server-rendered Rust framework with:

- file-system routing under `src/app/` of an application;
- typed HTML through `html!`;
- ordinary Rust functions as components;
- browser reactivity supplied by the bundled PulsePoint v2 runtime;
- typed Rust RPCs, streaming responses, and uploads;
- generated routing, component modules, manifests, and CSS integration.

## Required Reading

Read this file first, then only the documents the change touches.

| Document | For |
| --- | --- |
| `architecture.md` | repository architecture, generated files, the feature inventory |
| `routing.md` | pages, layouts, route groups, dynamic routes, APIs, errors, 404s, loading regions |
| `rendering-and-components.md` | `html!`, interpolation, escaping, components, children, attributes |
| `metadata-and-seo.md` | titles, descriptions, social cards, canonical URLs, robots |
| `static-generation.md` | static builds, dynamic export paths, output safety |
| `caching.md` | cache stores, expiry, invalidation, page caching |
| `localization.md` | locales, Fluent catalogs, fallback, localized routes, direction |
| `validation.md` | typed input, field errors, HTTP 422 |
| `pulsepoint.md` | PulsePoint markup (not JSX), directives and APIs, bindings, lists, props, names a block reads, "Typed Scripts", "Reading a Runtime Message" |
| `pulsepoint-hooks.md` | every `pp.*` hook with an example |
| `pulsepoint-performance.md` | slow inputs or lists, re-renders, keyed rows, large pages |
| `pulsepoint-web-apis.md` | WebGPU, Canvas, workers, WebAssembly, media, libraries, native pickers |
| `pulsepoint-navigation.md` | SPA navigation, scroll, loading regions, `pp.redirect`, Back |
| `diagnostics.md` | `.rahti/dev.log`, what `status` exits with, hidden pages, `status --visit` |
| `stability.md` | what an application builds on, upgrading |
| `changelog.md` | what each release changed (this workspace only) |
| `rpc-and-uploads.md` | `#[rpc]`, errors, component RPCs, streams, files, call checking |
| `a2a.md` | inbound Agent2Agent |
| `websockets.md` | `#[socket]`, `pp.socket`, the `ws` feature |
| `authentication.md` | sessions, route protection, `#[rpc(auth)]` |
| `authorization.md` | abilities, resource policies, 401/403 |
| `security-middleware.md` | CSP, security headers, HSTS |
| `rate-limiting.md` | request budgets, client IPs, proxies, 429 |
| `request-pipeline.md` | application middleware, order, short circuits |
| `production-observability.md` | request ids, JSON logs, metrics, liveness and readiness |
| `background-jobs.md` | `#[job]`, durable stores, retries, shutdown |
| `task-scheduling.md` | intervals, daily and one-shot schedules |
| `application-timezone.md` | `APP_TIMEZONE`, UTC storage, local days |
| `error-handling.md` | error privacy, boundaries, Problem Details, RPC failures |
| `database.md` | SeaORM entities, migrations, the connection, database tests |
| `security.md` | escaping, CSRF, redirects, upload trust, development exposure |
| `configuration-and-tooling.md` | `rahti.config.json`, CSS, Tailwind, static files, the CLI, environment, build output |
| `workspace-testing.md` | this workspace's test placement and verification |
| `testing.md` | an application's test suites |
| `native-packaging.md` | Windows/Android packaging, native screens, building in a browser |

When documentation and code disagree, verify the behavior in source and tests,
fix the documentation in the same change, and call out the mismatch.

## Application design recommendations (optional)

Follow user preferences and existing patterns. For growing lists, consider
fetching one batch at a time. Prefer pagination for tables and lookup,
Load more or infinite scroll for browsing. Adapt layout to available space.
Small fixed lists can load in full. See `docs/conventions/application-design.md`.

## Non-Negotiable Conventions

1. Never edit a generated file by hand: `src/routes.rs`, every `mod.rs` under
   `src/components/`, `src/models/mod.rs` and `src/migrations/mod.rs`, the
   configured `css.output`, and everything under `.rahti/`.
   → configuration-and-tooling.md "Generated Artifacts"
2. Routes live under the configured `app.dir` (`src/app` by default); a `_private`
   directory is ignored by the router.
   → routing.md "Filesystem Router"
3. `page.rs`, `layout.rs`, `error.rs`, `loading.rs`, `not-found.rs` (the root
   404) and `route.rs` (an unwrapped API); one segment never holds both
   `page.rs` and `route.rs`.
   → routing.md "Filesystem Router"
4. A template is markup written as Rust tokens; only a `<script>` or
   `<style>` body is a string, always `r##"…"##`. Text is quoted, a binding is
   braced JavaScript with double-quoted strings, and `html!` has one authored
   root: an element, one component tag, or `<>…</>` (server components
   only).
   → rendering-and-components.md "Templates", "Fragments"; pulsepoint.md "Template Literals"
5. A server value is `@{rust}` and a client expression is `{javascript}`;
   never interchange them.
   → pulsepoint.md "Server Values and Client Code"
6. Runtime values are escaped, braces included; `Html::from_raw` is for
   trusted markup and never carries request data. Client code is written in
   `html!` only.
   → rendering-and-components.md "Escaping and Trusted Markup"
7. An `@{…}` attribute value decides whether its attribute is written at
   all. `@{..attrs}` spreads server attributes; `{...object}` spreads a
   JavaScript object, once per element or client component tag. The
   boolean-attribute list is in `rahti-js`' `template.rs`.
   → rendering-and-components.md "Whether an Attribute Is Written", "Spreading Attributes"
8. A component is a `#[component]` PascalCase function returning `Html`,
   tag written by name, props as Rust names them (`user_name=@{name}`).
   With no `<script>` or `pp.props` read it is a server component (no `{…}` on its tag);
   otherwise a client one. Parameters are props: a serializable value
   (optional, via `Default`), `Prop<T>` for `{…}`, or `Callback<T>` (both
   required unless `Option`).
   → rendering-and-components.md "Components", "Server and Client Components"; pulsepoint.md "Typed props"
9. Children are an explicit `children: Html` argument placed with
   `@{children}`, in either kind of component; an authored `<slot>` is
   refused. Children read the scope of the file that writes them.
   → rendering-and-components.md "Children"
10. A route file or client component has one `<script>`, inside its root;
    its code reads only its script's names, a `pp-for` row, `pp`, a
    handler's event and the window. A server component's markup and
    children carry no `<script>`.
    → pulsepoint.md "Names a Block Can Read"; rendering-and-components.md "One Script, Inside Its Block", "Children"
11. A page's `#[rpc]` is in that `page.rs` and a component's in its file, and
    `pp.rpc("name", …)` calls one of its own file. After changing an rpc, run
    `cargo check` and read its `rpcContracts` entry before writing the
    caller. A struct a template reads is `pub` and derives `Serialize`.
    → rpc-and-uploads.md "RPC Placement and Dispatch", "Compile-Time Call Checking", "Agent RPC Workflow", "Server Value Reads"
12. RPC parameters are owned, deserializable types; return values serialize;
    failures are `rahti::Result<T>`.
    → rpc-and-uploads.md "Rust Signature"
13. A template writes two `pp-` attributes, `pp-for` on a `<template>` and
    `pp-ref`. Every other `pp-` or `__pp_` name, and every `x-` tag but
    `<x-dynamic is={…}>`, is the runtime's or the compiler's.
    → pulsepoint.md "Runtime-managed — never author"
14. PulsePoint is the shipped bundle `public/js/pp-reactive-v2.min.js`,
    mounted by `public/js/main.js`. Describe it by its behaviour; documents
    and comments name the bundle or nothing: no module filenames, no lines
    inside it, no path outside the repository.
    → pulsepoint.md "Role in Rahti"
15. Keep `crates/cargo-rahti/assets/js/pp-reactive-v2.min.js` byte-identical
    to the public bundle; replace both together and never hand-edit either.
    → architecture.md "The Browser Runtime Asset"
16. A layout that owns a document declares `pub const ROOT_LAYOUT: bool =
    true;` (`src/app/layout.rs` is a root without it) and places the page
    with `@{children}`. Its `<head>` is served as written; Rahti writes the
    body: server-rendered HTML, then the description.
    → routing.md "Root Layouts"
17. A `loading.rs` takes no arguments and is static markup: no binding,
    handler, `<script>` or client component.
    → routing.md "Loading Regions"
18. Development browser and backend failures are written to `.rahti/dev.log`;
    read it when diagnosing, never commit it.
    → diagnostics.md "Outcome"
19. The database is the application's SeaORM; `rahti` does not depend on it.
    One flat file per table in `src/models/`, one per change in
    `src/migrations/`; the migration is the schema.
    → database.md "Layout"
20. Reach the connection with `crate::db::db()`, guard with
    `db::is_connected()` where an app may start without one, and never run
    `db::migrate()` automatically. Inside a transaction use only it, and a
    change that may happen once carries its condition in the `UPDATE`.
    → database.md "Reaching the Connection", "Migrations Are Not Automatic", "Transactions"
21. A connection string is a credential: `DATABASE_URL` in the ignored
    `.env`, never `rahti.config.json`.
    → database.md "Turning It On"
22. Authentication is a signed session cookie and a route policy: `rahti::auth`
    owns the cookie and guard, `src/auth.rs` the policy. A store failure never
    admits a session.
    → authentication.md "Ownership", "Revocable Sessions"
23. Install the policy once with `rahti::auth::configure(auth::settings())`
    in `initialize_application`, and in a test suite; read
    `rahti::auth::settings()` everywhere else.
    → authentication.md "The policy", "Read the installed policy, not a rebuilt one"
24. `#[rpc(auth)]` and `private_routes` never replace each other; mark every
    rpc that touches something private.
    → authentication.md "Protecting an RPC"
25. Authentication says who is calling; a sensitive handler then calls
    `authorize` or `authorize_resource`. Unknown abilities fail closed, and
    `allows` only hides a control.
    → authorization.md "Enforce inside the handler"
26. Auth reads exactly `AUTH_SECRET`, `AUTH_COOKIE_NAME` and the optional
    `SESSION_LIFETIME_HOURS`, from the ignored `.env`; add no fourth.
    → authentication.md "Environment"
27. `rahti::load_env()` is the only `.env` reader; write no second.
    → configuration-and-tooling.md "Environment Reference"
28. The session payload is signed, not encrypted: an id and what the UI
    needs, never a hash or a token.
    → authentication.md "The session"
29. Startup is `initialize_application` in `src/lib.rs`, returning a
    `StartupError`; `src/main.rs` and a native package both call it.
    → native-packaging.md "Your application has to expose its startup"
30. Native packaging is optional: until `cargo rahti native init` runs,
    nothing compiles, downloads or depends on Tauri, an Android SDK or
    `rahti-native`.
    → native-packaging.md "`native/` is yours"; configuration-and-tooling.md "Native Packaging CLI"
31. A packaged application binds `127.0.0.1`, keeps its port when free, writes
    nothing into its installation directory, and generates its session key
    on the device at first launch.
    → native-packaging.md "Where a packaged application keeps things", "The session key"
32. The native command bridge is a short allowlist; nothing on it runs a
    program or reads a path the page names.
    → native-packaging.md "The native command bridge"
33. MCP is `"mcp": true` and the `mcp` feature together; `/mcp` and
    `/.well-known/mcp.json` are reserved while it is enabled.
    → configuration-and-tooling.md "Model Context Protocol"
34. Metadata merges root layout, nested layout, page; `Page::new(content,
    metadata)` overrides it per request. Rahti writes the SEO tags.
    → metadata-and-seo.md "Ownership"
35. `cargo rahti build --static` renders the real router; a dynamic page
    exports its URLs from `static_paths()`. Keep `dist/` generated.
    → static-generation.md "What Is Exportable", "Output Ownership and Safety"
36. `rahti::cache` holds derived data, never authority; a key carries every
    dimension that changes the value.
    → caching.md "Cache Safety"
37. Page caching is an explicit `pub fn cache() -> PageCache` on a public,
    deterministic page; revalidate only after the write succeeds.
    → caching.md "Page Caching"
38. Deserialize into owned types, then validate with `rahti::Validator`
    before side effects: 422 for invalid input, 400 for a malformed payload.
    → validation.md "Boundary"
39. Security headers cover every response. `script-src` stays `'self'`;
    never add `https:`, `'unsafe-inline'` or `'unsafe-eval'`.
    → security-middleware.md "Content Security Policy"
40. The rate limit is per process and per client IP; never trust
    `X-Forwarded-For` without a proxy that replaces it.
    → rate-limiting.md "What is counted", "Client identity and proxies"
41. Install application middleware once with
    `rahti::request_pipeline::configure(...)`; it runs inside the framework's
    security layers and cannot bypass them.
    → request-pipeline.md "Exact Scope and Order"
42. A job is a `#[job]` in `src/jobs.rs` or `src/jobs/`, enqueued with
    `crate::jobs::name::enqueue(args).await` after the commit. Delivery is at
    least once; a payload is ids, never secrets.
    → background-jobs.md "Enqueue a Job", "Durable Jobs"
43. Scheduling submits registered jobs and never runs them another way.
    → task-scheduling.md "Durable Schedules"
44. `APP_TIMEZONE` sets calendar days, never stored instants: store UTC and
    query a local date with `rahti::time::day_bounds_utc`.
    → application-timezone.md "Configuration", "Local-Day Database Queries"
45. Localization is opt-in; catalogs are checked at build time, and a root
    `[locale]` segment is authoritative.
    → localization.md "Routes and Locale Selection"
46. Observability is the outermost layer: request ids, JSONL records,
    metrics, `/health` and `/ready`. Never log credentials or bodies.
    → production-observability.md "Request Correlation", "Liveness and Readiness"
47. A 4xx may carry a public message; a 5xx shows diagnostics only in
    development. `Error::public` is for deliberately safe text.
    → error-handling.md "Choosing an Error"
48. A component script is browser JavaScript and uses every web API
    directly; PulsePoint wraps none of them.
    → pulsepoint-web-apis.md "Rules"
49. A function handed to a library is a plain function subscribed in
    `pp.effect` with the dependencies it reads, and a library mounts into an
    empty `<div pp-ref={host}></div>`.
    → pulsepoint-web-apis.md "DOM Ownership for Games, Three.js and Widgets"
50. PulsePoint markup is HTML with bindings, never JSX, and its directive,
    hook and utility lists are closed. A refusal reads `rahti[RAHTI_…]` and
    names the form to write; a new one lands with its `explain` entry and
    tests for it and for the code it must not catch.
    → pulsepoint.md "PulsePoint Is Not JSX", "The Model"; workspace-testing.md "Refusal, code, or agent tooling change"
51. The browser compiles nothing: `html!` compiles client code into
    `/_rahti/client.js`, and the runtime runs registered code only. Never add
    an eval path.
    → pulsepoint.md "Role in Rahti"
52. Resolve Tailwind conflicts by calling the scaffold's browser `twMerge`
    explicitly; add no other merger.
    → configuration-and-tooling.md "Tailwind class merging: agent contract"
53. An edit is real once the running server runs it: `cargo rahti restart`,
    load the routes, `cargo rahti status`. Never force-kill a server or start
    a second one.
    → configuration-and-tooling.md "Applying an Edit"; diagnostics.md "What `status` Exits With"
54. Dead code is deleted, not silenced: never write `#[allow(dead_code)]`;
    an item kept ahead of its caller takes `#[expect(dead_code, reason = "…")]`.
    → configuration-and-tooling.md "Dead Code"
55. A template's `<script>` is type-checked: give each function parameter a
    JSDoc `@param`, type a server value in Rust, and fix an error at the
    `file.rs:line` it is reported on. Never add `// @ts-nocheck`.
    → pulsepoint.md "Typed Scripts", "Typed server values"
56. `target/` only grows: `cargo rahti clean` trims it. Never delete it by
    shell, and never `cargo clean` to repair a compile error.
    → configuration-and-tooling.md "Build output"
57. Every response is compressed once by `rahti::compression()`; add no
    second layer and commit no `.br` or `.gz` copies.
    → configuration-and-tooling.md "Response compression"
58. Link a public file with `rahti::asset("/css/styles.css")`; never write a
    versioned URL or a preload link by hand.
    → configuration-and-tooling.md "Versioned asset URLs"
59. A2A is `"a2a": true`, the `a2a` feature and `src/a2a_agent.rs` together;
    `message.caller` is the only verified field.
    → a2a.md "Enable and configure", "What the handler receives"
60. A hidden page gets no animation frames. Test a shown page: `cargo rahti
    status --visit` paints `note[no-frame]`/`note[untested]` or named paths,
    `--screenshot` saves PNGs for painted pages only, `--browser-session`
    requests in-browser local session approval, and `--sign-in <path> <rpc>
    '<json>'` uses a seeded test account, never a real one.
    → diagnostics.md "A Hidden Page Runs No Animation Frames", "Visiting Pages", "Visual Verification (`--screenshot`)"
61. Read whether a native picker is open with `element.matches(":open")`,
    never a flag, and prove it with a browser test.
    → pulsepoint-web-apis.md "Native Pickers and Controls"
62. Beta keeps one form: a change that replaces a documented form deletes
    the old one with it (no alias, shim, or reader of an earlier shape) and
    records a `BREAKING` entry and a changelog `### Breaking` title under
    its release.
    → stability.md "One Rahti", "The Surface"; workspace-testing.md "Scaffold or upgrade change"

63. Before copying UI, look for an existing component. Extract one for cards,
    rows or sections sharing structure and purpose; pass differences as props
    or children. Plan a page's sections first: each is a component from the
    start, private in `page.rs` until another page needs it in
    `src/components/`. In large existing pages, split only the section you
    change. Split where state splits. Keep small elements inline.
    → rendering-and-components.md "Reuse repeated UI", "Split a Growing Page"

## Repository Map

- `crates/rahti/` - server runtime: HTML values, layouts, metadata, errors,
  RPC, streaming, uploads, authentication/authorization, caching, validation,
  security, rate limiting, request middleware, observability, jobs,
  scheduling, application time, localization, sockets, statics, live reload,
  shutdown, a template edit applied to a running development server
  (`hot.rs`), and the wording of a `page` or `route.rs` function the router
  cannot serve (`convention.rs`).
- `crates/rahti-macros/` - `html!`, `#[component]`, `#[rpc]`, `#[job]`, `#[socket]`, and `shapes!`.
- `crates/rahti-js/` - the template grammar (`template.rs`, with the
  refusals it words in `authoring.rs` and the entry for each refusal's code
  in `explain.rs`), the compile-time JavaScript
  compiler, shared by `html!` and by the build's script check, and the shape
  of each function a script declares (`duplicates.rs`), which the duplicate
  check compares, and the names a block's client code can read
  (`scope.rs`); the browser compiles nothing.
- `crates/rahti-build/` - configuration, filesystem scan, router/component
  generation, manifest, CSS, the template-script type-check, the sweep
  of stale cargo build output, the search for client code written twice
  (`duplicates.rs`), the lookup of one convention section
  (`conventions.rs`) or one refusal code (`explain.rs`), and the patch that
  applies a template edit to a running development server without a build
  (`hot.rs`).
- `crates/cargo-rahti/` - `cargo rahti new`, `upgrade`, `dev`, `restart`, `status`,
  `check`, `fmt`, `docs`, `explain`, `generate page`, `generate component`,
  `clean` and the rest of the
  CLI, plus
  the scaffold assets under `assets/` (documents, templates, the PulsePoint
  bundle). `cargo rahti native` is forwarded from here to a separately
  installed `cargo-rahti-native`; the forwarding is a `Command` spawn and adds
  no dependency.
- `crates/rahti-mcp/` - read-only MCP server for generated project metadata,
  public site information, conventions, database artifacts, and development
  diagnostics; stdio is the default transport and Streamable HTTP is optional.
- `docs/conventions/` - the canonical convention documentation.
- `rahti.schema.json` - the JSON schema for `rahti.config.json`.

## Commands

Run from the repository root.

```text
cargo check --workspace
cargo test --workspace
cargo fmt --all -- --check
```

During implementation, run the narrow package or test first, then the
workspace suite before handing off a framework-wide change.

After changing authored `html!` markup in an application, run the Rahti
formatter, which runs rustfmt and then formats markup. Keep four-space
nesting, expand nested tags, and wrap long attribute lists. Preserve
expressions and script/style raw strings; put visible spaces inside quoted
text. See the formatting rules in
`docs/conventions/configuration-and-tooling.md`. Exercise this checkout's
formatter with `cargo run -p cargo-rahti -- fmt [--check] <application-path>`;
`cargo fmt --all` covers the framework crates.

`cargo rahti check` is the one verdict an application gets: formatting, the
build, the tests, script types, and client code written twice
(`RAHTI_DUPLICATE_CLIENT_CODE`: a script function, or a block of markup with
its handlers).

The scaffold CLI is exercised from this checkout with:

```text
cargo run -p cargo-rahti -- new <name> --local <path>
cargo run -p cargo-rahti -- upgrade --dry-run
```

`--local <path>` points the generated project's dependencies at this
checkout instead of crates.io — scaffold a throwaway app into a temporary
directory and `cargo run` it there to verify a change end to end.

## Documentation Maintenance

Documentation under `docs/conventions/` is written for coding agents and
maintainers. State rules, supported shapes, ownership, generated behavior,
and failure modes. Prefer a small verified example over a broad promise.

Write every convention document for a reader inside a **scaffolded
application**, not inside this repository. Teach each feature with an inline
example the reader can paste. `architecture.md` and `workspace-testing.md`
are the two exceptions — they describe this workspace and say so.
`testing.md` is the shipped counterpart of `workspace-testing.md`: it
teaches a scaffolded application's suite, and follows the same
no-workspace-references rule as every other shipped document.

Every convention document except `architecture.md`, `workspace-testing.md`
and `changelog.md` ships into new applications through `cargo rahti new`, embedded from copies in
`crates/cargo-rahti/assets/docs/`. A cargo-rahti test holds each copy
byte-identical to its canonical file here, so after editing a shipped
document, copy it over its `assets/docs/` twin in the same change.

Document Rahti as it works today: no document says what an earlier version
did, what "new" versus "existing" projects get, or a plan; an agent cannot
tell such a sentence from a rule. Beta keeps one form (rule 62): a change that
replaces a documented form deletes the old one.

`changelog.md` is the one place for history. It stays in this workspace and
ships into no application. A code comment says what the code does, never what
it replaced.

When adding a feature:

1. add or update implementation tests in the relevant crate;
2. update the applicable convention document;
3. update the feature inventory in `docs/conventions/architecture.md`;
4. update `rahti.schema.json` when configuration changes;
5. update scaffold assets/templates when new applications need the change.

## Release Loop

This checkout is stage 1 of the release loop, whose canonical description is
`PUBLISHING.md` in `../rahti-dev`. Changes are made in `rahti-dev` first and
carried here as a patch; nothing originates here except the intentional
differences (the `rahti-mcp` test fixture, `cargo-rahti`'s `new.rs`, and the
demo-free `architecture.md` and `workspace-testing.md`). The version bump
moves `[workspace.package] version` and the five `[workspace.dependencies]`
pins together; publish `rahti-js`, `rahti-macros`, `rahti-build`,
`rahti-mcp`, `rahti`, `cargo-rahti` in that order, only with the owner's
go-ahead. Stage 2 (`rahti-icons`, `rahti-native`, `rahti-ui`) follows.
