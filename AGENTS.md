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

Read only the documents relevant to the change, but read this file first.
The convention documents describe the framework from inside a scaffolded
application, which is the perspective every rule below serves.

| Work area | Canonical document |
| --- | --- |
| Repository architecture and generated files | `docs/conventions/architecture.md` |
| Pages, layouts, route groups, dynamic routes, APIs, errors, 404s | `docs/conventions/routing.md` |
| `html!`, interpolation, escaping, components, children | `docs/conventions/rendering-and-components.md` |
| Page titles, descriptions, social cards, canonical URLs, robots | `docs/conventions/metadata-and-seo.md` |
| Static HTML builds, dynamic export paths, output safety | `docs/conventions/static-generation.md` |
| Cache stores, page caching, expiration, invalidation | `docs/conventions/caching.md` |
| Locales, Fluent catalogs, fallback, localized routes, language direction | `docs/conventions/localization.md` |
| Typed input rules, field errors, HTTP 422 validation failures | `docs/conventions/validation.md` |
| PulsePoint markup: not JSX, the closed directive and API list, bindings, events, forms, conditionals, lists, props | `docs/conventions/pulsepoint.md` |
| Type errors in a `<script>`: what is checked, JSDoc casts, `// @ts-expect-error` ("Typed Scripts") | `docs/conventions/pulsepoint.md` |
| Every `pp.*` hook with an example: `pp.event`, effects, context, refs, portals, error boundaries, external stores | `docs/conventions/pulsepoint-hooks.md` |
| Slow inputs or lists, re-renders, keyed rows, identity, splitting a large page | `docs/conventions/pulsepoint-performance.md` |
| WebGPU, Canvas/WebGL, workers, WebAssembly, media, third-party libraries, games and widgets (DOM ownership) | `docs/conventions/pulsepoint-web-apis.md` |
| SPA navigation, scroll, loading regions, `pp.redirect` | `docs/conventions/pulsepoint-navigation.md` |
| Browser/backend development diagnostics and `.rahti/dev.log` | `docs/conventions/diagnostics.md` |
| What `cargo rahti status` exits with; a page tested while hidden | `docs/conventions/diagnostics.md` |
| What an application builds on, what is experimental, upgrading | `docs/conventions/stability.md` |
| What each release changed (this workspace only, never shipped) | `docs/conventions/changelog.md` |
| `#[rpc]`, errors, component RPCs, streams, files | `docs/conventions/rpc-and-uploads.md` |
| Inbound Agent2Agent discovery, authentication, and application skills | `docs/conventions/a2a.md` |
| WebSockets: `#[socket]`, `pp.socket`, the optional `ws` feature | `docs/conventions/websockets.md` |
| Sessions, route protection, `#[rpc(auth)]` | `docs/conventions/authentication.md` |
| Abilities, resource policies, 401/403 decisions | `docs/conventions/authorization.md` |
| CSP, browser security headers, HSTS, policy overrides | `docs/conventions/security-middleware.md` |
| Request budgets, client IPs, proxy trust, HTTP 429 | `docs/conventions/rate-limiting.md` |
| Application middleware, ordering, short circuits | `docs/conventions/request-pipeline.md` |
| Request ids, JSONL events, metrics, health checks | `docs/conventions/production-observability.md` |
| Boundaries, Problem Details, redaction, correlation | `docs/conventions/error-handling.md` |
| Bounded queues, retries, timeouts, graceful drain | `docs/conventions/background-jobs.md` |
| Intervals, daily/one-shot schedules, overlap | `docs/conventions/task-scheduling.md` |
| IANA application time, conversion, DST-safe day bounds | `docs/conventions/application-timezone.md` |
| SeaORM entities, migrations, the connection, database tests | `docs/conventions/database.md` |
| Escaping, CSRF, redirects, upload trust, development exposure | `docs/conventions/security.md` |
| Tailwind class composition, frontend `twMerge`, CSS engines | `docs/conventions/configuration-and-tooling.md` |
| `rahti.config.json`, CSS, static files, CLI, environment variables | `docs/conventions/configuration-and-tooling.md` |
| Workspace test placement and verification | `docs/conventions/workspace-testing.md` |
| Application test suites (the application guide) | `docs/conventions/testing.md` |
| Optional Windows/Android packaging, packaged paths, the loopback server | `docs/conventions/native-packaging.md` |
| Building a package's screens in a browser (`?rahti-native=android`), and what needs the emulator | `docs/conventions/native-packaging.md` ("Build in a browser, prove on a device") |
| A screen under `src/app/android/` or `src/app/desktop/`: native look, feel and behaviour, never a web page | `docs/conventions/native-packaging.md` ("Make it feel native") |

When documentation and code disagree, verify the behavior in source and tests,
fix the documentation in the same change, and call out the mismatch.

## Non-Negotiable Framework Conventions

These are the rules Rahti enforces on applications. Framework changes must
preserve them, and documentation or scaffold changes must teach them.

1. `rahti-build` owns the generated files in an application —
   `src/routes.rs`, `src/components/mod.rs` and the `mod.rs` of every
   directory under `src/components/`, `src/models/mod.rs` and
   `src/migrations/mod.rs` (when a database is configured), and
   `.rahti/manifest.json`. Applications never hand-edit them; the framework
   must keep regeneration deterministic and complete.
2. Application routes live under the configured `app.dir` (`src/app` by
   default). `_private` directories are ignored by the router.
3. A page is `page.rs`; a layout is `layout.rs`; an error boundary is
   `error.rs`; a navigation loading region is `loading.rs`; the root 404 is
   `not-found.rs`; an unwrapped API endpoint is `route.rs`. A route segment
   cannot contain both `page.rs` and `route.rs`.
4. A template is markup written as Rust tokens, `html! { … }`, and only a
   `<script>` or `<style>` body is a string, always written
   `<script>r##"…"##</script>` — JavaScript and CSS exactly as written,
   `"#fff"` included; `html!` refuses fewer `#`s. Text is
   a quoted string, `<p>"Hello"</p>`; a literal attribute is quoted,
   `class="card"`; a binding is braced, `hidden={!open}`; a handler is a
   binding, `onclick={save()}`; a server value is `href=@{url}`. A binding is
   JavaScript the Rust lexer must accept — double-quoted strings, no template
   literals — so longer logic is a named function in the script. Template
   literals belong in the script, where they are preferred to `+` chains; in
   markup write `"Hello "{name}` as text and `title={"Hello " + name}` in an
   attribute (a backtick there is rustc's `unknown start of token`). Rust tooling
   reads every token: errors land on the token that caused them, and
   a `macro_rules!` variable substitutes wherever markup is tokens, inside
   a `{…}` binding included, but never inside a string; a repetition
   `$(…)*` inside a binding is refused (`RAHTI_MACRO_VARIABLE`). `html!` has one authored
   root: a literal element, a single component tag, or a `<>…</>` fragment.
   The root layout is the exception: it writes a literal `<html>` root,
   optionally preceded by a doctype.
5. Server values use `@{rust_expression}`. PulsePoint/browser expressions use
   `{javascript_expression}`. Never interchange the two.
6. Runtime values are escaped, braces included (`&#123;`), so no value can
   open a PulsePoint expression; `Html::from_raw` is only for explicitly
   trusted markup, whose braces stay live. A component forwards its tag's
   `{…}` props through a `bindings: Bindings` parameter; spread below the
   root of a block that has a `<script>`, a caller's binding is a prop the
   root carries (`pp-prop-*`, written by `html!` only) and the element is
   given `pp.props.name`. A handler on a tag is a prop too: in a component
   with a `<script>`, `onclick={save()}` is the function `pp.props.onclick`
   wherever `bindings` is spread, the root included, and a root's own
   handler written beside the spread is last-wins with it.
   Client code is
   written in `html!`, where it is compiled into the client registry; the
   browser compiles nothing. `Attrs::set` writes data, never JavaScript, and
   `Attrs::merge` and `Attrs::only` compose attribute sets.
7. An `@{…}` attribute value decides whether its attribute is written at all.
   `Option::None` writes none, and a `bool` on one of the names HTML reads by
   presence writes `name=""` or nothing. That list lives in `rahti-js`'
   `template.rs` and is consulted by name at compile time: `aria-*`,
   `contenteditable`, `draggable`, `spellcheck`, `translate` and
   `autocomplete` are enumerated rather than boolean and stay off it, because
   `aria-hidden="false"` says what no absent attribute says. `@{..expr}`
   spreads an attribute set onto an element, last-wins — two dots, inside the
   server dialect. Three dots without the `@`, `{...object}`, are
   PulsePoint's spread of a JavaScript object, written where an attribute
   name goes, once per element and never on a component tag. A component
   takes typed props and declares `attrs: Attrs` to forward attributes; there
   are no implicit rest-props, because an unknown prop has to stay a compile
   error.
8. Components are PascalCase functions marked `#[component]`, return `Html`,
   and take props as normal Rust arguments. In markup they are called as
   tags — `<Card title="…">…</Card>` — where props are named attributes
   (literal or `@{expr}`); the function-call form remains for expression
   contexts such as loops and conditionals. A prop is written on the tag as
   HTML writes it, also when its name is a Rust keyword —
   `<Input type="number" />`, `<Label for="email" />`; the raw identifier
   (`r#type: &str`, `@{r#type}`) belongs only in the component's declaration
   and body; `html!` refuses it on the tag.
9. Children are an explicit `Html` argument placed with `@{children}`, the
   only form that places them (`html!` refuses `<slot />`, `RAHTI_SLOT`). An
   empty tag pair passes `Html::empty()`, a self-closing tag passes no
   `children` at all. `Html::concat(...)` joins a list built in Rust.
10. A reactive block and its `<script>` must be self-contained, and a block
    carries one `<script>`; `html!` refuses a second (`RAHTI_SECOND_SCRIPT`,
    `crates/rahti-js/src/template.rs`). Children
    written between component tags are the exception: a `{…}` binding there
    reads the writing block's state — `html!` ships such children as an
    owner-scoped `<template pp-owner="…">`, the React children semantics —
    and keeps that owner when a component hands them on by writing
    `@{children}` between another component's tags. Fragment-rooted
    (`<>…</>`) children and `Html` built in Rust read the scope of the
    component that finally places them, so a template with no `<script>`
    built on its own reads the block that renders it. It compiles; in
    development the block that renders it reports a name its script does
    not declare (`RAHTI_UNSCOPED_BINDING`, in `.rahti/dev.log`, `status`
    and `rahti::testing::render_errors()`); fragment-rooted children that
    read a name of their writer are reported the same way, and a template
    built in a `let` inside a `#[component]` belongs to that component. A
    runtime `[PP-ERROR]` means the page is not what was written and fails
    `status`; a `[PP-WARN]` fails nothing. An application's own client
    imports go in `public/js/app.js`, never `main.js`. A template written inside a
    server value of a block's own markup is part of that block and is
    name-checked against its script. Children that carry their own `<script>` are
    a block of their own: one parent element (or a `<>…</>` fragment) with
    the `<script>` inside it. `html!` refuses the `<script>` beside that
    element or as the only child (`RAHTI_LOOSE_CHILD_SCRIPT`): there it would
    land loose in the receiving component's boundary, and the runtime would
    take it for that component's script. `pp.props` works in a component's script,
    markup, and inline handlers alike. Read a component's props in the file
    that declares it: `html!` refuses a `{…}` prop that component never
    reads — in its own templates or a non-component helper of its file
    (`RAHTI_PROP_NOT_READ`), and a `pp.props.name` the component's root can
    never be given (`RAHTI_PROP_NEVER_GIVEN`), and a tag that leaves out a
    prop the component's `Props` type requires (`RAHTI_PROP_MISSING`). A
    client `{…}` a component writes on
    its own root is a compile error (root attributes are evaluated in the
    caller's scope; handlers and `pp-ref` excepted). A script-less component whose own
    markup binds a client value gets an empty `<script></script>` from
    `html!`, so that markup reads its own scope. A name client code reads
    comes from the block's own script, an enclosing `pp-for`, `pp`, a
    handler's event, or the window; `html!` refuses any other
    (`RAHTI_UNKNOWN_NAME`) in a script and in the bindings and handlers of
    every block whose scope the template writes: one with a script, scripted
    children between component tags, and a script-less component, which
    declares nothing. A window member named like state — `open`, `close`,
    `focus`, `scroll`, `top`, `parent`, `self` — is not read bare: write
    `window.open(…)`. Pass a value from the block around as a prop, and
    read a lower-case global another script published as `window.name`. See
    "Names a Block Can Read" in `docs/conventions/pulsepoint.md`.
11. A page-owned `#[rpc]` sits beside its caller in that `page.rs`; a
    component-owned `#[rpc]` sits in the component file. Component RPC names
    are application-wide; the same page RPC name may exist on different page
    URLs. `html!` checks each `pp.rpc("name", { … })` against the `#[rpc]` of
    that name in its own module, so the caller and the rpc share a file, and
    refuses a call to an rpc another file declares (`RAHTI_RPC_OTHER_FILE`).
12. RPC parameters are owned, deserializable types (`String`, not `&str`).
    RPC return values must serialize. Failures go through `rahti::Result<T>`.
13. PulsePoint's runtime-managed DOM attributes (`data-pp-*`, `pp-owner`,
    `pp-ref-owner`, `pp-event-owner`, `pp-props-owner`, the root-layout
    markers) are never written by hand —
    not in applications, not in scaffold templates, not in documentation
    examples.
14. PulsePoint is a shipped binary asset. Its canonical copy in this
    repository is `crates/cargo-rahti/assets/js/pp-reactive-v2.min.js`,
    which `cargo rahti new` installs into a project as
    `public/js/pp-reactive-v2.min.js`, mounted by `public/js/main.js`.
    Never hand-edit the bundle; replace it wholesale. Describe it by its
    *behaviour* — what a page renders, what a binding updates, what reaches
    `.rahti/dev.log`. Documentation, doc comments, and code comments name the
    bundle or name nothing: no JavaScript or TypeScript module filenames, no
    line numbers inside the bundle, and no filesystem paths outside the
    repository. Everything a reader is pointed at must exist in their own
    checkout.
15. A layout that owns a document below another layout declares
    `pub const ROOT_LAYOUT: bool = true;` on a line of its own and renders a
    complete document. `src/app/layout.rs` is a root without saying so, and
    so is the outermost layout of each route group when no
    `src/app/layout.rs` exists. Every root layout places the page with
    `@{children}`; the build refuses one that has none. Rahti derives that
    layout's identity from its path and puts it in three places: the
    `<template>` injected around its `@{children}`,
    the `X-PP-Root-Layout` header, and a `pp-root-layout` meta tag.
16. A `loading.rs` is not a layer and inherits nothing. It takes no
    arguments, is rendered once at startup, and ships in every document; the
    browser picks one by walking the path it is *leaving* (on Back and
    Forward, the path it returns to) up to the nearest region. That walk is
    over literal segments, so a `loading.rs` under a dynamic segment is a
    build error. It replaces the element a layout marks
    `pp-loading-content="true"`, and the whole `<body>` when nothing is
    marked.
17. Development browser warnings/errors and Rahti-handled backend failures
    are written as JSON Lines to `.rahti/dev.log` in an application. That
    file is generated, gitignored, and never shipped.
18. The database is SeaORM and belongs to the application, not the framework.
    `rahti` does not depend on it, and `rahti-build` generates the module
    wiring without reading a line of it. `src/models/` holds one flat file
    per table; `src/migrations/` one flat file per change, named
    `mYYYYMMDD_NNNNNN_<what>.rs` because filename order is application order.
    The migration is the schema. The connection is a process-wide static
    (`crate::db::db()`) installed by `db::connect_if_configured()` when
    `DATABASE_URL` exists; database-using code must check `db::is_connected()`
    when the application may start before its owner configures a connection.
    `db::migrate()` is never automatic.
19. A connection string is a credential. It lives in `DATABASE_URL` via an
    ignored `.env`, never in `rahti.config.json`, which records only which
    backend the project is on.
20. Authentication is a signed session cookie and a route policy.
    `rahti::auth` owns the cookie and the guard; the application owns
    `src/auth.rs` — which routes are private, how a password is checked, and
    which authorization abilities exist. `rahti::authorization` evaluates
    application-defined abilities and typed resource policies without
    inventing roles, permissions, users, or OAuth providers. A session is
    stateless unless `AuthSettings::sessions` holds a store, which makes
    sign-out and `rahti::auth::revoke_sessions(subject)` end a session; a
    store failure never admits one.
21. The auth policy is installed once from `initialize_application` with
    `rahti::auth::configure(...)`, before the router is built. Everywhere
    else reads `rahti::auth::settings()` — the installed policy.
22. `#[rpc(auth)]` is not a substitute for listing a route in
    `private_routes`, and listing the route is not a substitute for
    `#[rpc(auth)]`. The guard decides who may load a page; the attribute
    decides who may make the call.
23. Auth reads exactly three environment values: `AUTH_SECRET`,
    `AUTH_COOKIE_NAME`, and the optional `SESSION_LIFETIME_HOURS`. The first
    two are generated per project by `cargo rahti new` so no two applications
    share a signing key or a cookie name. `AUTH_SECRET` is a credential and
    lives in the ignored `.env`. The scaffold writes that one file and commits
    nothing in its place: what a clone supplies is documented, on the Rahti
    site and in `authentication.md`. A release build refuses to start on a
    placeholder secret such as `change-me`; in development a missing secret is
    invented and warned about. Do not add a fourth variable.
24. `rahti::load_env()` is the only `.env` reader in the process. Do not
    write a second copy.
25. The session payload is signed, not encrypted, and readable by whoever
    holds the cookie. Sign in an id and what the UI needs; never a hash, a
    token, or anything you would not show the user.
26. A scaffolded project's startup lives in its `src/lib.rs`, behind
    `initialize_application`, and returns a `StartupError` rather than
    exiting. `src/main.rs` binds the public listener. An optional native
    package binds a loopback one and calls the same function — Android has no
    `main` to put this in, and a packaged process that exits during startup is
    a program that did not open. `cargo-rahti` writes both files; do not
    collapse them back into one.
27. Native packaging is optional, additive, and **not in this workspace**. It
    is a separate package — `rahti-native` and `cargo-rahti-native` — that a
    project installs when it wants one. Nothing here may depend on Tauri, on
    an Android SDK, or on those crates. `cargo rahti native` reaches the tool
    by spawning it, which is why `cargo-rahti` gains no dependency from it.
28. `rahti` carries the pieces that package depends on: `begin_shutdown` (a
    packaged GUI never receives Ctrl+C), the default `dev-watch` feature (off,
    `notify` leaves a mobile build), and the scaffold's
    `initialize_application`. Removing or renaming one breaks a published
    package that is not in this repository to fail with it.
29. `rahti-build` runs generated Rust through rustfmt before writing it. The
    generated files are checked in and `cargo fmt --all -- --check` is a
    documented gate, so without it the formatter and the build undid each
    other on every run. If rustfmt is absent the text is written as codegen
    produced it, which still compiles.
30. MCP remains optional. A project with `"mcp": true` and the matching
    `rahti` cargo feature exposes discovery at `/.well-known/mcp.json`, public
    service context at `/llms.txt`, and bearer-protected Streamable HTTP at
    `/mcp/`; a project without the option has none of those generated MCP
    routes or application dependencies. Local stdio through `.mcp.json`
    remains available for opted-in development. Release HTTP access must fail
    closed when `RAHTI_MCP_TOKEN` is absent; allowed hosts come from
    `APP_URL`.
31. Route metadata is server-resolved request state. Static `metadata()`
    values merge root layout to nested layout to page, and `Page::new`
    provides the dynamic request-specific override. Managed SEO tags belong
    to Rahti rather than page markup.
32. `cargo rahti build --static` renders the real application router. Fixed
    pages are automatic; dynamic pages export concrete URLs through async
    `static_paths()`. A page that redirects to an exported page is written
    as a redirect document; every other redirect and every private route is
    skipped with its reason. Static output is generated and ownership-guarded.
33. `rahti::cache` stores derived data, never authority. Page caching is an
    explicit `cache() -> PageCache` export on a public deterministic page and
    is limited to anonymous complete-document responses. Revalidate only
    after the authoritative write succeeds.
34. Deserialize owned input first, then apply `rahti::Validator` before side
    effects. Validation failures are HTTP 422; malformed RPC payloads remain
    HTTP 400, and database constraints remain authoritative under races.
35. Authentication and authorization never substitute for one another.
    Sensitive authenticated handlers call `authorize` or
    `authorize_resource`; unknown abilities and policy type mismatches fail
    closed. Presentation checks never replace handler enforcement.
36. The generated router applies security headers once around every response,
    with rate limiting and the application pipeline in their documented
    order. Applications customize policies during startup rather than editing
    generated code or bypassing framework boundaries. `script-src` is
    `'self'`, with `require-trusted-types-for 'script'; trusted-types
    pulsepoint`: name a vendor SDK's exact host, and never add `https:`,
    `'unsafe-inline'` or `'unsafe-eval'`. The browser runs only code compiled
    by `html!` into the client registry at `/_rahti/client.js`.
37. Production observability owns request correlation, bounded events and
    metrics, plus liveness/readiness routes. Error handling preserves RPC
    shapes, uses Problem Details elsewhere, redacts private production
    diagnostics, and prevents failure responses from being cached.
38. Background jobs and schedules are bounded. Over the memory queue they are
    process-local and lose work on a crash; over an application-owned
    `JobStore` jobs survive a restart, and each schedule keeps a stored mark
    so a missed occurrence fires once on the next start and processes sharing
    the database submit each occurrence once. `rahti` itself never depends on
    an ORM. A queue with a store is installed with `install_checked().await`:
    a store that is not `ready()` runs the queue in memory with one warning and
    a failing `job-store` check on `/ready`, or, after `.require_store()`,
    refuses to start.
39. Application calendar interpretation is installed once from the validated
    IANA `APP_TIMEZONE`. Local schedules and calendar queries use it; session
    expiry, cache TTLs, retries, and stored instants remain absolute/UTC.
40. Localization is opt-in through `rahti.config.json`. Catalogs live under
    the configured `i18n.dir` as `<locale>/**/*.ftl`, are validated and
    embedded at build time, and are read through request-task-local
    `rahti::i18n` state. A root `[locale]` or `[lang]` segment is authoritative
    and rejects unsupported values. Translation results are escaped text, not
    trusted markup; keep explicit locale prefixes in localized links and never
    replace a URL locale from `Accept-Language`.
41. A component script is plain browser JavaScript, so every web API is
    available to it directly: WebGPU (`navigator.gpu`), Canvas/WebGL, Web
    Workers, WebAssembly, Web Audio, WebRTC, IndexedDB, and the device APIs.
    PulsePoint wraps none of them; do not invent `pp.gpu` or similar. Server
    data arrives through `#[rpc]`/`pp.rpc`, displayed values go in
    `pp.state`, the device or worker handle goes in `pp.ref`, and a
    `pp.effect` acquires it, feeds it, and releases it in its cleanup. See
    `docs/conventions/pulsepoint-web-apis.md`.
42. A `<script>` body is always `<script>r##"…"##</script>`: JavaScript
    exactly as written — comments, single quotes, template literals and
    `"#fff"` included — with `@{expr}` interpolated (`@@{` is a literal
    `@{`). A body written as tokens, or with fewer than two `#`s, is a compile
    error naming that form; only a body containing `"##` takes a third. A
    function handed to
    a library or a long-lived listener is wrapped in `pp.event(…)` so it
    reads current state. A library mounts into an empty element of its own,
    `<div pp-ref={host}></div>`; re-renders leave its children and the
    attributes it sets alone.
43. PulsePoint markup is HTML with `{…}` bindings, never JSX: a binding
    renders text, a condition is `hidden={…}` on the element, a list is
    `<template pp-for="item in items">` with a `key` on the row, and a form
    submit sends `Object.fromEntries(new FormData(event.currentTarget))`
    through `pp.rpc`. A dynamic style is `style={cssText}` and an object is
    spread as `{...object}`; `pp-style` does not exist. The seven rules of
    "The Model" in `docs/conventions/pulsepoint.md` are what every other
    PulsePoint rule applies, and "Reading a Runtime Message" there maps each
    `[PP-ERROR]` and `[PP-WARN]` to its cause. The directive, hook and
    utility lists in
    `docs/conventions/pulsepoint.md` are closed. `html!` refuses JSX markup
    in a binding, JSX attribute names, `pp-for` off a `<template>`,
    directives that do not exist, a quoted handler, a template written as a
    string, a script body written as tokens, and a server value inside
    client code (`onclick=@{…}`, `@{…}` within a `{…}` binding or a quoted
    value) (`crates/rahti-js/src/authoring.rs`,
    `crates/rahti-js/src/template.rs`); a refusal names the form to
    write, and a new one lands with tests for the refusal and for the
    ordinary code it must not catch. Every refusal is written
    `rahti[RAHTI_…]: …` and leaves with `run: cargo rahti explain <CODE>`;
    a new code lands with its entry in `crates/rahti-js/src/explain.rs` —
    the rule, a wrong form beside the right one, and a section heading that
    exists — which a test requires. The script check types a handler's
    `event` and the error a `try` around `pp.rpc` catches, so neither is
    cast or given a `@param`.

44. `html!` checks literal `pp.rpc` calls against the `#[rpc]` declaration
    in the same module. Inspect `rpcContracts` in `.rahti/manifest.json`
    after changing a declaration, and write payload keys and response-field
    accesses from its `typescript` shapes. A `schemaStatus` other than
    `resolved` requires checking the Rust/Serde types. `html!` refuses a
    field read directly off `const x = await pp.rpc("name", …)` that the
    response does not have; compilation does not check dynamic payloads,
    or a result read after it was stored in state or passed on. See
    `rpc-and-uploads.md`.

45. Tailwind class conflict resolution uses the scaffold's existing browser
    `twMerge`, not a Rust dependency or `pp.twMerge`. Check `css.engine`,
    the helper asset, and `public/js/main.js`: Tailwind scaffolds publish it
    before `pp.mount()`; plain CSS scaffolds do not. Rust class helpers join
    data, and `Attrs::merge` merges attributes, not Tailwind utilities. Static
    class attributes are not automatically merged. Call `twMerge` explicitly
    in compiled bindings or scripts when utilities conflict; pass server
    strings through script `@{...}`, never formatted JavaScript strings.
    Do not add `tw_merge`, npm tooling, or another merger for this behavior.
    `twMerge` does not generate CSS. Read "Tailwind class merging: agent
    contract" in `docs/conventions/configuration-and-tooling.md`.

46. Dead code is deleted, not silenced. Generated `src/routes.rs` and
    `src/components/mod.rs` carry no `allow`, so rustc's `dead_code` lint
    reports an unused component, helper, or type anywhere under `app/` and
    `src/components/`, and a build with no warnings is the finished state. An
    item kept ahead of its caller takes `#[expect(dead_code, reason = "…")]`
    on that item, which warns once it is used. Never write
    `#[allow(dead_code)]` by hand, on an item or a module, in the application
    or the framework crates; a component-kit file a tool installs carries its
    own file-level allow, which stays. See "Dead Code" in
    `docs/conventions/configuration-and-tooling.md`.

47. The generated router compresses every response once with
    `rahti::compression()` (Brotli or gzip, never an event stream, a tiny
    body, or already-compressed media). A public file is compressed once per
    process and then answered from memory. Do not add a second compression
    layer or commit `.br`/`.gz` copies. See "Response compression" in
    `docs/conventions/configuration-and-tooling.md`.

48. A template links a file that ships in `public/` through
    `rahti::asset("/css/styles.css")`, which versions it under `/_rahti/v/`
    in production; the root layout preloads `public/js/main.js`'s static
    imports. Never write a versioned URL or a preload link by hand. See
    "Versioned asset URLs" in `docs/conventions/configuration-and-tooling.md`.

49. A2A is optional end to end. `"a2a": true`, the `a2a` feature on `rahti`
    and the application-owned `src/a2a_agent.rs` travel together; the
    generated router declares and merges that module. `/a2a` and
    `/.well-known/agent-card.json` are reserved while enabled and mounted only
    when `APP_URL` (read with `rahti::app_url()`) and a credential
    (`RAHTI_A2A_TOKEN`, `RAHTI_A2A_CALLERS`, in `.env`) are valid.
    `message.caller` is the only verified field: authorize from it. Sessions,
    CSRF and the request pipeline do not apply to `/a2a`; tasks are
    process-local, so durable work is a `#[job]`. See `docs/conventions/a2a.md`.

50. `cargo rahti status` exits `0` exactly when its report is `ok`, which
    `rahti_build::dev_server::judge` decides and nothing else does: a failure
    is no server, source that does not compile, stale source, a script
    type error, an error a loaded page
    reported, a route that reported an error before the last restart and has
    not been loaded since (`unresolved`), or a failed job store. The verdict
    says how many page routes it covers, and `note[untested]` lists the
    rest. A note (`notes`, printed `note[code]`)
    never changes the code; a new condition is one or the other on purpose
    and lands with a test of the exit code. See "What `status` Exits With" in
    `docs/conventions/diagnostics.md`. `cargo rahti restart` applies edits
    that are all inside templates to the running server and compiles them,
    replaces the server for any other edit, waits for `cargo rahti dev` when
    that is running, and exits `0` only when the source compiled.

51. A page that is not shown gets no animation frames. The dev client
    records each load's `visibility` and a `frame` entry, `status`, `check`
    and MCP `browser_status` note a route whose last load had none (`no-frame`,
    with the cause `hidden`, `left` or `visible`), and `rahti::browser`'s `goto` fails on such a page with the
    reason. See "A Hidden Page Runs No Animation Frames" in
    `docs/conventions/diagnostics.md`.

52. Whether a native picker is open is read from the browser with
    `element.matches(":open")`, never kept in a flag; a block that changes
    when one opens reads `:open` on `pointermove` and refuses the `click`.
    `Browser::is_open` and `show_picker` test it, and `cargo rahti check`
    notes `picker-untested`. See "Native Pickers and Controls" in
    `docs/conventions/pulsepoint-web-apis.md`.

53. `cargo rahti restart` removes the build variants of dependency versions
    `Cargo.lock` no longer names, and `restart` and `status` add a
    `build-output` note past `buildOutput.warnAtGiB` (5 GiB by default),
    which never changes an exit code. See "Build output" in
    `docs/conventions/configuration-and-tooling.md`.

54. A change that makes code written from the documents behave differently,
    or be refused, is an entry in `BREAKING` in
    `crates/cargo-rahti/src/changes.rs` under the version it is released as,
    with the same title under `### Breaking` in
    `docs/conventions/changelog.md`; a test holds the two together and
    `cargo rahti upgrade` prints the entries a project crosses with each
    `file:line`. A change replaces the form it supersedes in the same
    change: no deprecation period, no old form accepted beside the new one.
    `docs/conventions/stability.md` lists the surface an application builds
    on and what is experimental.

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

Document what Rahti implements today: each feature as it works now and how to
use it. Rahti is in development and keeps no legacy, so never write about
older behavior, what "new" versus "existing" projects get, a migration path,
backward compatibility, or a planned feature. A coding agent reading such a
sentence goes looking for the legacy path it implies, or builds one; it
cannot tell a history note or an aspiration from a rule.

`changelog.md` is the one exception and the only place for that kind of
sentence: it records what each release changed, stays in this workspace,
and ships into no application. The same holds for code and its comments: a
comment says what the code does, never what it replaced, and nothing is
kept, accepted or read for the sake of an earlier version.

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
