# Stability and Upgrades

## Outcome

Which parts of Rahti an application builds on, and how an upgrade says what
to edit. Read it before depending on a
behaviour the other documents do not state, and before an upgrade.

## One Rahti

Rahti is in beta. There is one Rahti, the installed one, and these documents
describe it:

- write the form the documents teach. Code written another way is refused
  by the build with a `RAHTI_…` code;
- a release may replace a form. The form it replaces is removed in that
  release: nothing keeps a second spelling, an alias, or a reader of an
  earlier shape working beside the one the documents teach;
- such a release is a new minor version, the middle number of `0.y.z`.
  A patch release fixes or adds, so `cargo update` alone never brings a
  replaced form;
- a change to "The Surface" below is reported by `cargo rahti upgrade`,
  with each `file:line` of the project it finds the form at and the section
  that teaches what to write.

## The Surface

What an application is written against. A release that changes one of these
carries an entry `cargo rahti upgrade` reports:

| Area | What it covers | Document |
| --- | --- | --- |
| Templates | `html!` and its grammar: quoted text, quoted literal attributes, `{…}` client bindings and handlers, `@{…}` server values, the `@{..set}` spread, the `{...object}` client spread on an element or a client component's tag, `<script>r##"…"##</script>`, one authored root, `<>…</>` fragments, and which `@{…}` values write an attribute | `rendering-and-components.md` |
| Components | `#[component]` PascalCase functions returning `Html`, called as tags. A server component (no `<script>`, no `pp.props` read) renders into its writer's markup and takes `attrs: Attrs`. A client component (a `<script>` or a `pp.props` read) is one element-rooted definition rendered in the browser as `<x-…>`, the kebab of its function's name: its Rust parameters are its props, each a serializable type, a `rahti::client::Prop<T>` or a `rahti::client::Callback<T>`, read as `pp.props.name`; its tag takes `{…}` props of the writer's scope, `key` and `pp-ref`; its `<style>` is scoped to its tag. `children: Html` placed with `@{children}`, children reading their writer's scope, and the `file#Function` key a runtime message names a component by | `rendering-and-components.md` |
| Client code | The directive, hook and utility lists of PulsePoint, which are closed: the hooks `pp.state`, `pp.memo`, `pp.effect`, `pp.layoutEffect`, `pp.ref`, `pp.imperativeHandle`, `pp.context`, `pp.errorBoundary`, `pp.pathname`, `pp.searchParams`, `pp.params`, `pp.id` and `pp.props`; the utilities `pp.createContext`, `pp.redirect`, `pp.rpc` and `pp.socket`; `pp-for` on a `<template>` with a `key`, and `pp-ref`; and which scope evaluates an expression | `pulsepoint.md`, `pulsepoint-hooks.md` |
| RPC | `#[rpc]`, `#[rpc(auth)]`, owned parameters, `rahti::Result<T>`, the JSON wire `pp.rpc` speaks, streams and uploads | `rpc-and-uploads.md` |
| Routing | The file names `page.rs`, `layout.rs`, `error.rs`, `loading.rs`, `not-found.rs` and `route.rs`, `(group)` and `[name]` segments, `_private` directories, `ROOT_LAYOUT`, `metadata()` and `static_paths()` | `routing.md` |
| Refusals | The meaning of each `RAHTI_…` code | `cargo rahti explain` |
| Configuration | The keys of `rahti.config.json` under `"schema": 1`, and the environment variables the documents name | `configuration-and-tooling.md` |
| Sockets | `#[socket]`, the `ws` feature, `rahti::ws::Socket` and its typed `recv`, `send` and `typed_sender`, `Encoded<T>` for one frame to many browsers, and the wire `pp.socket` speaks | `websockets.md` |
| Jobs and schedules | `#[job]` in `src/jobs.rs` or `src/jobs/`, the `enqueue` functions it generates, `rahti::jobs::Jobs` and a durable `JobStore`, at-least-once delivery, and `rahti::schedule::Scheduler` submitting registered jobs | `background-jobs.md`, `task-scheduling.md` |
| Authentication and authorization | The signed session cookie, `rahti::auth::configure` and `AuthSettings`, `private_routes`, `#[rpc(auth)]`, a `SessionStore` for revocable sessions, the three environment variables, and `rahti::authorization`: the `Gate`, `authorize`, `authorize_resource` and `allows` | `authentication.md`, `authorization.md` |
| Request handling | The order of the framework's layers, `rahti::request_pipeline::configure`, the security headers and Content Security Policy, the rate limit and its budgets, and one compression of every response | `request-pipeline.md`, `security-middleware.md`, `rate-limiting.md`, `configuration-and-tooling.md` |
| Data helpers | `rahti::Validator` and the 422 it answers with, `rahti::cache` and `PageCache`, `rahti::i18n` and Fluent catalogs, `rahti::time` under `APP_TIMEZONE`, and the database layout: `crate::db::db()`, one file per table in `src/models/`, one per change in `src/migrations/` | `validation.md`, `caching.md`, `localization.md`, `application-timezone.md`, `database.md` |
| Errors and metadata | `rahti::Error` and which statuses carry a public message, `error.rs` boundaries, Problem Details, what an RPC failure is in the browser, and metadata merged from root layout, nested layout and page, with `Page::new` per request | `error-handling.md`, `metadata-and-seo.md` |
| Observability | Request ids, the JSONL request and event records and their keys, process metrics, `/health` and `/ready` | `production-observability.md` |
| Testing | `rahti::testing::Client` driving the router, the scaffolded `src/tests/` helpers, and the browser driver `rahti::browser` under the `browser-test` feature | `testing.md` |
| Native packaging | `cargo rahti native` and its commands, `rahti.native.json`, where a packaged application keeps things, and the `window.rahtiNative` bridge and its command list | `native-packaging.md` |
| Agent2Agent and MCP | The `a2a` and `a2a-client` features, `rahti::a2a` and `src/a2a_agent.rs`; `"mcp": true` with the `mcp` feature, the reserved `/mcp` and `/.well-known/mcp.json`, and the tool names of `rahti-mcp` | `a2a.md`, `configuration-and-tooling.md` |
| CLI | The commands `new`, `upgrade`, `build --static`, `fmt`, `dev`, `restart`, `stop`, `status`, `check`, `docs`, `explain`, `clean` and `generate`; the agent commands `context`, `inspect`, `diagnose`, `security`, `task`, `impact`, `verification`, `budget` and `capabilities`; the database checks `db`; the local browser exercises `stress`, `profile` and `test --journeys`; the flags the documents name, the exit codes of `status` and `check`, and the keys the documents name in a command's `--json` | `configuration-and-tooling.md`, `diagnostics.md`, `database.md`, `testing.md` |

## Never Part of the Surface

An application that reads or writes one of these is depending on something
no release promises:

- the content of generated files: `src/routes.rs`, the generated `mod.rs`
  files, `.rahti/manifest.json`, `.rahti/contracts.d.ts`;
- the format of the files under `.rahti/` that the tooling keeps for itself,
  such as `dev-server.json`, `script-check.json` and `build-output.json`.
  Read them through `cargo rahti status --json`;
- a key of a command's `--json` that no document names, and the shape of
  what an MCP tool returns beyond the keys the documents name;
- the description a page's body carries, `<script type="application/json"
  pp-app>`: its JSON and the templates in it are written for the runtime;
- the attributes the runtime writes (`pp-script`, `pp-data`, `pp-on…`), the
  state it keeps on an element, and the inside of the PulsePoint bundle;
- the wording of a command's text output and of a refusal's message. Branch
  on exit codes, JSON keys and `RAHTI_…` codes.

## Browser Support

A client component's `<style>` is adopted once and scoped to its tag with
CSS `@scope`, which Chrome 118, Safari 17.4 and Firefox 146 support. An older
browser applies the component's styles without scoping, to the whole page, and the
runtime logs a `[PP-WARN]` saying so. Where such browsers matter, prefix a
component's selectors with its tag (`x-card .title`), or style components
from the page's stylesheet.

## Upgrading

For an upgrade conflict, compare the dry run with your local changes.
Review any edited scaffold file the tool keeps and merge the needed
guidance or code deliberately. Check the working tree before using
`--force`, which can replace local work. For a breaking change, follow
the reported file and line and verify the affected behavior with a test.

```text
cargo rahti upgrade --dry-run
cargo rahti upgrade
cargo rahti check
```

1. The dry run lists the scaffold files that would change. When a release
   the project crosses replaced a form, it ends with "Changes to act on":
   each one, with every `file:line` that uses the construct.
2. Open each named place beside the section the entry names, and write the
   form that section teaches. A named line uses the construct; the section
   decides whether it needs an edit.
3. Upgrade, then run `cargo rahti check`. A form the installed version
   refuses is a build problem there, with its code and
   `cargo rahti explain <CODE>`.
4. Run `cargo rahti restart`, which also removes the build output of the
   dependency versions the upgrade replaced, and load the affected routes.
