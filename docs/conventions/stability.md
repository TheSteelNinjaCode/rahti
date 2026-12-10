# Stability and Upgrades

## Outcome

Which parts of Rahti an application builds on, which parts are experimental,
and how an upgrade says what to edit. Read it before depending on a
behaviour the other documents do not state, and before an upgrade.

## One Rahti

Rahti's releases are numbered `0.0.x` and it is in alpha. There is one
Rahti, the installed one, and these documents describe it:

- a release that changes a form replaces it. Nothing keeps the replaced
  form working, and no compatibility path exists to find or to build;
- write only the form the documents teach. Code written another way is
  refused by the build with a `RAHTI_…` code, or reported by
  `cargo rahti upgrade`;
- every change an application has to act on is reported by
  `cargo rahti upgrade`, with the files of the project that use the
  construct.

## The Surface

What an application is written against. A release changes one of these only
with an entry `cargo rahti upgrade` reports:

| Area | What it covers | Document |
| --- | --- | --- |
| Templates | `html!` and its grammar: quoted text, quoted literal attributes, `{…}` client bindings and handlers, `@{…}` server values, the `@{..set}` spread, the `{...object}` client spread, `<script>r##"…"##</script>`, one authored root, `<>…</>` fragments, and which `@{…}` values write an attribute | `rendering-and-components.md` |
| Components | `#[component]`, typed props written as attributes on the tag, `children: Html` placed with `@{children}`, `attrs: Attrs`, `bindings: Bindings`, and the spread semantics: last-wins, and a caller's binding below a scripted root as a prop | `rendering-and-components.md` |
| Client code | The directive, hook and utility lists of PulsePoint, which are closed: `pp.state`, `pp.effect`, `pp.ref`, `pp.props`, `pp.rpc` and the rest of that list, `pp-for` with a `key`, and which scope evaluates an expression | `pulsepoint.md`, `pulsepoint-hooks.md` |
| RPC | `#[rpc]`, `#[rpc(auth)]`, owned parameters, `rahti::Result<T>`, the JSON wire `pp.rpc` speaks, streams and uploads | `rpc-and-uploads.md` |
| Routing | The file names `page.rs`, `layout.rs`, `error.rs`, `loading.rs`, `not-found.rs` and `route.rs`, `(group)` and `[name]` segments, `_private` directories, `ROOT_LAYOUT`, `metadata()` and `static_paths()` | `routing.md` |
| Refusals | The meaning of each `RAHTI_…` code | `cargo rahti explain` |
| Configuration | The keys of `rahti.config.json` under `"schema": 1`, and the environment variables the documents name | `configuration-and-tooling.md` |
| CLI | The commands `new`, `upgrade`, `build --static`, `fmt`, `dev`, `restart`, `stop`, `status`, `check`, `docs`, `explain`, `clean` and `generate`, the flags the documents name, the exit codes of `status` and `check`, and the keys the documents name in `status --json` and `check --json` | `configuration-and-tooling.md`, `diagnostics.md` |

## Experimental

These work and are documented, and their shape is not settled. Depend on
them knowing that a release may change them:

- native packaging: `cargo rahti native`, `rahti.native.json`, and the
  `window.rahtiNative` bridge and its command list;
- Agent2Agent: the `a2a` and `a2a-client` features and `rahti::a2a`;
- MCP: the tool names of `rahti-mcp` and the shape of what each returns;
- the browser-test driver, `rahti::browser`.

## Never Part of the Surface

An application that reads or writes one of these is depending on something
no release promises:

- the content of generated files: `src/routes.rs`, the generated `mod.rs`
  files, `.rahti/manifest.json`, `.rahti/contracts.d.ts`;
- the format of the files under `.rahti/` that the tooling keeps for itself,
  such as `dev-server.json`, `script-check.json` and `build-output.json`.
  Read them through `cargo rahti status --json`;
- the DOM attributes PulsePoint manages (`pp-component`, `pp-prop-*`,
  `pp-owner` and the like) and the inside of the PulsePoint bundle;
- the wording of a command's text output and of a refusal's message. Branch
  on exit codes, JSON keys and `RAHTI_…` codes.

## Upgrading

```text
cargo rahti upgrade --dry-run
cargo rahti upgrade
cargo rahti check
```

1. The dry run lists the scaffold files that would change and ends with
   "Changes to act on": each change the project crosses, with every
   `file:line` that uses the construct.
2. Open each named place beside the section the entry names, and write the
   form that section teaches. A named line uses the construct; the section
   decides whether it needs an edit.
3. Upgrade, then run `cargo rahti check`. A form the installed version
   refuses is a build problem there, with its code and
   `cargo rahti explain <CODE>`.
4. Run `cargo rahti restart`, which also removes the build output of the
   dependency versions the upgrade replaced, and load the affected routes.
