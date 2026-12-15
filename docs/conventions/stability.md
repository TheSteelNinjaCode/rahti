# Stability and Upgrades

## Outcome

Which parts of Rahti an application builds on, which parts are experimental,
and how an upgrade says what to edit. Read it before depending on a
behaviour the other documents do not state, and before an upgrade.

## One Rahti

Rahti is at `0.1.0` and in beta, and "The Surface" below is what the beta
holds. There is one Rahti, the installed one, and these documents describe
it:

- what the documents teach at `0.1.0` keeps working through every beta and
  release candidate to `1.0`. A release fixes bugs, fixes security problems
  and adds features;
- a change that breaks a form on the Surface is an exception the maintainer
  decides. It is recorded in the changelog, reported by `cargo rahti upgrade`
  with every file of the project that uses the form, and released as a new
  minor version (`0.2.0`), never a `0.1.y`;
- write the form the documents teach. Code written another way is refused
  by the build with a `RAHTI_…` code;
- the areas under "Experimental" may still change.

## The Surface

What an application is written against, held from `0.1.0` to `1.0`. A
release changes one of these only as such an exception, with an entry
`cargo rahti upgrade` reports:

| Area | What it covers | Document |
| --- | --- | --- |
| Templates | `html!` and its grammar: quoted text, quoted literal attributes, `{…}` client bindings and handlers, `{pp.props.name}` Rust values and `pp.props.name` reads in a route file's JavaScript, the `{...pp.props.set}` server spread, the `{...object}` client spread on an element or a client component's tag, `<script>r##"…"##</script>`, one authored root, `<>…</>` fragments, and which Rust values write an attribute | `rendering-and-components.md` |
| Components | `#[component]` PascalCase functions returning `Html`, called as tags. A server component (no `<script>`, no JavaScript reading `pp.props`) renders into its writer's markup and takes `attrs: Attrs`. A client component (a `<script>`, or JavaScript reading `pp.props`) is one element-rooted definition rendered in the browser as `<x-…>`, the kebab of its function's name: its Rust parameters are its props, each a serializable type, a `rahti::client::Prop<T>` or a `rahti::client::Callback<T>`, read as `pp.props.name`; its tag takes `{…}` props of the writer's scope, `key` and `pp-ref`; its `<style>` is scoped to its tag. `children: Html` placed with `{pp.props.children}`, children reading their writer's scope, and the `file#Function` key a runtime message names a component by | `rendering-and-components.md` |
| Client code | The directive, hook and utility lists of PulsePoint, which are closed: the hooks `pp.state`, `pp.memo`, `pp.effect`, `pp.layoutEffect`, `pp.ref`, `pp.imperativeHandle`, `pp.context`, `pp.errorBoundary`, `pp.id` and `pp.props`; the utilities `pp.createContext`, `pp.redirect`, `pp.rpc` and `pp.socket`; `pp-for` on a `<template>` with a `key`, and `pp-ref`; and which scope evaluates an expression | `pulsepoint.md`, `pulsepoint-hooks.md` |
| RPC | `#[rpc]`, `#[rpc(auth)]`, owned parameters, `rahti::Result<T>`, the JSON wire `pp.rpc` speaks, streams and uploads | `rpc-and-uploads.md` |
| Routing | The file names `page.rs`, `layout.rs`, `error.rs`, `loading.rs`, `not-found.rs` and `route.rs`, `(group)` and `[name]` segments, `_private` directories, `ROOT_LAYOUT`, `metadata()` and `static_paths()` | `routing.md` |
| Refusals | The meaning of each `RAHTI_…` code | `cargo rahti explain` |
| Configuration | The keys of `rahti.config.json` under `"schema": 1`, and the environment variables the documents name | `configuration-and-tooling.md` |
| CLI | The commands `new`, `upgrade`, `build --static`, `fmt`, `dev`, `restart`, `stop`, `status`, `check`, `docs`, `explain`, `clean` and `generate`, the flags the documents name, the exit codes of `status` and `check`, and the keys the documents name in `status --json` and `check --json` | `configuration-and-tooling.md`, `diagnostics.md` |

## Experimental

These work and are documented, and their shape is not settled. The beta
rule in "One Rahti" does not cover them: a release may change them, and the
changelog records it. Depend on them knowing that:

- native packaging: `cargo rahti native`, `rahti.native.json`, and the
  `window.rahtiNative` bridge and its command list;
- Agent2Agent: the `a2a` and `a2a-client` features and `rahti::a2a`;
- MCP: the tool names of `rahti-mcp` and the shape of what each returns;
- the browser-test driver, `rahti::browser`;
- the agent tooling `cargo rahti context`, `inspect` and `diagnose`, and the
  local browser exercises `stress`, `profile` and `test --journeys`, with
  the JSON each returns.

## Never Part of the Surface

An application that reads or writes one of these is depending on something
no release promises:

- the content of generated files: `src/routes.rs`, the generated `mod.rs`
  files, `.rahti/manifest.json`, `.rahti/contracts.d.ts`;
- the format of the files under `.rahti/` that the tooling keeps for itself,
  such as `dev-server.json`, `script-check.json` and `build-output.json`.
  Read them through `cargo rahti status --json`;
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

```text
cargo rahti upgrade --dry-run
cargo rahti upgrade
cargo rahti check
```

1. The dry run lists the scaffold files that would change. When the
   project crosses an approved break, it ends with "Changes to act on":
   each one, with every `file:line` that uses the construct. Most upgrades
   cross none.
2. Open each named place beside the section the entry names, and write the
   form that section teaches. A named line uses the construct; the section
   decides whether it needs an edit.
3. Upgrade, then run `cargo rahti check`. A form the installed version
   refuses is a build problem there, with its code and
   `cargo rahti explain <CODE>`.
4. Run `cargo rahti restart`, which also removes the build output of the
   dependency versions the upgrade replaced, and load the affected routes.
