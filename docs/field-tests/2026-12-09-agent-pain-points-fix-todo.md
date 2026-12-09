# Agent pain points: the fix todo list (field test round 5, 0.0.110 upgrade, 2026-12-09)

This file is the to-do list of what was **hard or uncomfortable for a coding
agent** working with Rahti, and the place to track fixing it. The goal of
every item is to make the framework easier for an agent to get right.

Every application in `rahti-field-tests\<app>` was taken from its 0.0.97
scaffold to cargo-rahti 0.0.110 with `cargo rahti upgrade`. Then its
breakage was fixed, `cargo rahti check` was run, and every route was
loaded and exercised in a real browser. One agent worked on each
application, acting as a user of the framework: no edits to `rahti-dev`
or `pulsepoint-dev`, and no commits.

Each application's `UPGRADE-0.0.110.md` has the full detail: the upgrade
output, every error text, the causes found, and the routes tested.

The question this round answers: **what is it like for a coding agent to
upgrade a Rahti application?** That is why the findings below are mostly
about `upgrade`, `check`, `status` and the documents, not the runtime.

## Fix to-do list: what was hard for the agent

Each row is something that was hard or uncomfortable for an agent. Work
down this list. Change `open` to **Fixed** with a one-line "where",
as in round 4. A fix to `upgrade` or `changes.rs` ships through the release
loop. A runtime fix goes through `pulsepoint-dev` and both bundle copies.

| Item | Status | Priority | Side | What |
| --- | --- | --- | --- | --- |
| 1.1 | **Fixed** | high | cargo-rahti `upgrade.rs` | `upgrade` adds `src/tests/browser.rs` but not the `browser-test` dev-dependency, and sometimes not `mod browser;` or `open()`. **Where:** `upgrade.rs` `wire` / `wire_tests`, `wiring.rs` `with_browser_test`: the `browser-test` dev-dependency, `mod browser;` and `open()` are added, or printed with the lines. `check.rs` `orphan_tests` fails on an undeclared test file. |
| 1.2 | **Fixed** | high | cargo-rahti `templates.rs` | The added `browser.rs` tests the starter page's `#greeting`, which no real application has. **Where:** `templates.rs` `browser_tests_rs`: loads `/` and expects no browser error; reads nothing of the starter page. |
| 1.3 | **Fixed** | high | cargo-rahti `changes.rs` + changelog | The 0.0.107 bindings-spread entry is out of date after 0.0.110, and its detector matches on text. **Where:** `changes.rs` `spreads_bindings_beside_its_own_handler`: read per component, lists only spreads that need an edit; entry and changelog rewritten for 0.0.110. |
| 1.4 | **Fixed** | high | cargo-rahti `upgrade.rs` | The PulsePoint bundle is kept as "yours" when its hash matches nothing, so an old runtime keeps running. **Where:** `upgrade.rs` `framework_owned`: the bundle and `pp.d.ts` are always replaced. |
| 1.5 | **Fixed** | high | changelog + `changes.rs` | Breaking changes with no entry: 404 under the auth guard (0.0.98), and the scope that fragment children read. **Where:** `changes.rs` + changelog 0.0.98: the 404 under the guard, fragment children scope, 405 to 404, each with a detector. |
| 1.6 | **Fixed** | medium | `changes.rs` | Changes with no detector: typed rpc errors, failing image placeholders, the duplicate-code check, and formatter drift. **Where:** `changes.rs`: typed rpc errors, image placeholders (detector), duplicates, fmt; `upgrade.rs` `verify` ends with the build, fmt, script and reuse checks and exits 1; every entry prints `Used in:` or `Not in source:`. |
| 1.7 | **Fixed** | low | cargo-rahti `upgrade.rs` | `createdWith` in `rahti.config.json` is rewritten to 0.0.110. **Where:** `upgrade.rs` `record_upgrade`: `createdWith` is never rewritten; `upgradedWith` records the upgrade. |
| 2.1 | **Fixed** | high | PulsePoint + dev client | Runtime errors carry no `file.rs:line`: `component:""` and a minified stack. **Where:** Runtime `FailureDetail.ts` (`{component, expression}`); `rahti-macros` `origin()`, `rahti::client::ClientOrigin`, `dev.rs` `locate()`: a browser error carries `at: file.rs:line`. |
| 2.2 | **Fixed** | high | rahti-build `dev_server` | The `check` and `status` verdicts depend on which pages were browsed under the current boot. **Where:** `rahti-build` `browser_report` / `judge`, `rahti` `dev.rs` `carry_over`: errors are carried across a restart (`unresolved`, exit 1) and the verdict says how many pages it covers (`note[untested]`). |
| 2.3 | **Fixed** | medium | rahti-build `dev_server` | `status` shows an error count but lists only warnings. **Where:** `browser_report`: errors listed first, and the count matches the list. |
| 2.4 | **Fixed** | medium | rahti-build `dev_server` | `status` prints every full stack (146 in campus), which buries the summary. **Where:** `browser_report` / `describe_problem`: one entry per distinct error with a count, routes and at most three frames. |
| 2.5 | **Fixed** | low | rahti-build `dev_server` | `note[stale]` fires on an edit to a test-only file. **Where:** `dev_server.rs` `is_test_suite`: `src/tests/` is not source of the running server. |
| 2.6 | **Fixed** | low | dev client | `no-frame` is set while the log records `visibility: visible`, and `hidden` misses that case. **Where:** `unpainted_notes`: one `note[no-frame]` with `cause` `hidden` or `visible`; `note[hidden]` is gone. |
| 3.1 | **Fixed** | medium | docs `testing.md` | Test `setup()` must replay every process-wide policy, not only auth (`security::configure`). **Where:** `testing.md` "Installing What Startup Installs"; the scaffold's `setup()` installs the application calendar. |
| 3.2 | **Fixed** | medium | docs `testing.md` | There is no checklist for adding browser tests to an existing project, and no path-dependency form. **Where:** `testing.md` "Adding Browser Tests to a Project That Has None", both dependency forms. |
| 3.3 | **Fixed** | medium | docs `AGENTS.md` rule 4 / `html!` | `macro_rules!` variables do not substitute inside a `{…}` binding (ATLAS-08). **Where:** `rahti-js` `template.rs` `binding_source`: a macro variable inside a binding is substituted; a repetition is refused, `RAHTI_MACRO_VARIABLE`; AGENTS.md rule 4 says where substitution stops. |
| 3.4 | **Fixed** | low | docs `native-packaging.md` | `?rahti-native=android` does not emulate touch, so touch handlers are never bound. **Where:** `native-packaging.md` "Touch is not simulated". |
| 3.5 | **Fixed** | low | docs `pulsepoint.md` | A URL placeholder must be an image that loads (`data:,` and `x \|\| null` fail). **Where:** `pulsepoint.md` "Value Rendering": what an image placeholder is. |
| 3.6 | **Fixed** | low | docs `explain` for `RAHTI_DUPLICATE_CLIENT_CODE` | The relay rule (no dotted callee, no nested call) is visible only in `duplicates.rs`. **Where:** `explain.rs` and "Write It Once": the relay rule; "Typed props": an inline arrow prop is not typed by `Props`. |
| 4.1 | **Fixed** | medium | rahti `a2a/client.rs` | A rustls deprecation warning fails an application's `check`, and the application cannot fix it. **Where:** `a2a/client.rs` `ring_provider`: the client's TLS is rustls with `aws-lc-rs`, the provider rustls supports; `check.rs` ignores warnings outside the project. |
| 4.2 | **Fixed** | medium | rahti `auth` conformance | The session-store conformance test is flaky: rows dated 1970 race `purge_expired`. **Where:** `auth/store.rs` `conformance`: rows expire in 2100, a concurrent purge is legal, every failure names its rule. |
| 4.3 | **Fixed** | low | cargo-rahti `fmt.rs` | `fmt` is not idempotent: rustfmt runs, then markup, with no final rustfmt pass. **Where:** `fmt.rs` `settle`: rustfmt and markup repeat until neither writes. |
| 4.4 | **Fixed** | low | rahti `browser.rs` | The `click` error does not say that the first match was hidden, or how many matched. **Where:** `browser.rs` `center_within` / `refusal`: the match count and why each of the first three was refused. |
| 5.1 | **Fixed** | high | PulsePoint | ARENA-08: a `pp-for` row is not given to a scripted child block, although rule 10 says it is. **Where:** `TemplateCompiler.captureLoopVariablesInOwnBlocks`, `Component.readRowScope`. |
| 5.2 | **Fixed** | high | PulsePoint | BEACON-03 = CAMPUS-04: brace text in owned children inside a loop row is evaluated as code. **Where:** `TemplateCompiler.encodeBracesOfOwnedChildren`. |
| 5.3 | **Fixed** | medium | PulsePoint | FIELDKIT-08 = REEL-05: a component root's own `pp-ref` stays null. **Where:** `rahti` `attrs.rs` `AttrList::put` and runtime `splitRefBindings`: a root binds its own ref and the caller's. |
| 5.4 | **Fixed** | medium | PulsePoint | ATLAS-14 = REEL-04: a context provider written in children never provides. **Where:** `Component.readContextCapture`, `NestedBoundaryManager.resolveContextProviderBoundary`. |
| 5.5 | **Fixed** | medium | PulsePoint | BEACON-02: a component root's handlers and `pp-ref` run in the owner's scope. **Where:** `OwnedTemplateManager.markOwnedBindings`, `Component.bindRefs`. |
| 5.6 | **Fixed** | medium | PulsePoint | LEDGER-12: children of a fragment-rooted component inside a `pp-for` row lose the loop variable. **Where:** `OwnedTemplateManager.extractOwnedTemplates`. |
| 5.7 | **Fixed** | low | PulsePoint | `ontouchstart` is bound only when the element supports touch, with no warning (FIELDKIT). **Where:** `utils.isNativeEventAttributeName`: touch and focus handlers bind in every browser. |
| 5.8 | **Fixed** | low | PulsePoint | Still open from earlier rounds: ATELIER-01/09, CLINIC-04/07, COURIER-11, FIELDKIT-04, ARENA-11/12, ATLAS-06/17/19, LEDGER-13/14. **Where:** ATELIER-01 (with 5.2), CLINIC-04, CLINIC-07, FIELDKIT-04, ATLAS-06, LEDGER-13 (with 5.3) in the runtime. ARENA-11 = LEDGER-14 and ARENA-12: `DomMorpher.morphKeyedChildren`, `TemplateCompiler.loopSharesItsParent`, a row is matched by its loop and its key. ATELIER-09 = COURIER-11: `rahti-macros` `names.rs` `unscoped`, `RAHTI_UNSCOPED_BINDING`. ATLAS-17: `rahti` `static_export.rs` `redirect_document`, redirect documents and true skip reasons. ATLAS-19: `rahti-build` `server_values.rs` `Open`, each open value with its place and reason. |

## Results

| App | `check` | Tests | Left open |
| --- | --- | --- | --- |
| helpdesk | pass | 15 | — |
| kanban | pass | 8 + 3 browser | — |
| shopfront | pass | 12 | — |
| fieldkit | pass | 6 | FIELDKIT-04, -08 |
| atlas | pass; static export 1,601 pages | 7 | ATLAS-06/08/14/17/19 |
| studio | pass | 5 | — |
| reel | pass | 29 | REEL-04, -05 (lab) |
| pulseboard | pass | 7 | — |
| ledger | pass | 8 | LEDGER-12; **the repro on `/lab` was worked around** |
| clinic | pass; `status` exits 1 | 16 | CLINIC-04, -07 (repro page) |
| atelier | pass; `status` exits 1 | 21 | ATELIER-01, -09 (repro page) |
| courier | pass until the repro page loads | 23 | COURIER-11 |
| campus | pass on a fresh boot | 19 | CAMPUS-04 (`/lab`) |
| arena | **fail** | 6 | ARENA-08 (repro page) |
| beacon | **fail** | 36 | BEACON-03; **rustls pinned to 0.23.46 in `Cargo.lock`** |

All fifteen applications have 0 rustc warnings and 0 script type errors.

These bugs from earlier rounds are fixed by the 0.0.110 runtime:
KANBAN-01/02, BEACON-01, BEACON-R4-02, ATELIER-R4-01/02, ATELIER-03,
CLINIC-R4-01, CAMPUS-R4-01, PULSEBOARD-02/12, and shopfront's fragment
children.

Side effects of testing:
- The `app.db` files in campus and ledger were changed.
- reel published clip30.
- Every application has 41–58 uncommitted changed files.

## Pros: what worked for an agent

| Area | Why it worked |
| --- | --- |
| `upgrade` "Changes to act on" | Each entry gives `file:line`, a `Now:` form to write and a doc section. Fixing `pp-style` (11 apps) was mechanical every time. |
| `upgrade --dry-run` | It matched the real run exactly. Keeping edited files as "yours" felt safe. |
| `cargo rahti check` | One verdict, with a `file:line` and a `next:` for every problem. All fifteen agents named it the best tool. |
| Script type check | It points at `file.rs:line:col`, with suggestions ("Did you mean 'message'?"). The typed catch found a real latent bug in courier. |
| AGENTS.md | About 152 lines instead of about 490. The look-up → check → explain → restart/status loop is easy to hold in context. |
| `explain` / `docs <words>` | Answers that could be pasted straight in, for example the "Shared Client Helpers" fix. |
| `restart` | It keeps the old server up across a build and prints compile, link and boot timings. |
| `status` | Per-route load counts, and honest `no-frame`/`hidden` notes about what was not really tested. |
| Browser tests | A failure prints the page's console errors inline. `wait_for_text` says what it saw. A 422 is not counted as an error. |

## Cons: what made an agent uncomfortable

### 1. `upgrade`

**1.1 The added test is not wired in (15/15).**
- `upgrade.rs` adds only `t::DEV_DEPENDENCIES`, which are `http-body-util` and `tower`. The `browser-test` feature is written only by `new`, at `templates.rs:385`. Yet the comment at `upgrade.rs:451` says the suite "compiles rather than arriving with instructions".
- `mod browser;` and `open()` were also missing in some apps.
- Without the `mod` line, the file compiles to nothing, the test count does not change, and `check` stays green. With it, the result is `E0425 open` or `E0433 browser`.
- Fix: add the feature, the `mod` line and `open()`. When a target is "yours", print the exact lines as a change to act on. Have `check` warn about a `.rs` file under `src/tests/` that no module includes.

**1.2 The added test checks the starter page.** It tests `#greeting`, which no upgraded application has.
- Fix: generate a test of something every application has, such as the root layout and the 404 page, or print it as a template to adapt.

**1.3 The 0.0.107 entry flags 122 places across 15 apps, and none needed an edit.**
- The entry still says "below the root", but 0.0.110 made a root spread in a scripted component a prop as well ("A click runs what the caller wrote either way"). Rule 62 asks for the entry to be rewritten.
- `spreads_bindings_beside_a_script` checks whether the *file* contains `<script>`, not the component. Atlas's `Wrap` has no script and was flagged.
- Every agent learned to distrust the list, which is the list's whole value lost.
- Fix: rewrite the entry for 0.0.110, scope the detector to the component's own block, and mark it informational when no edit is required.

**1.4 The old bundle is kept as "yours" (kanban, shopfront).**
- `plan()` treats any hash mismatch as user-owned, even for a framework asset that AGENTS.md says is never edited. The application silently ran an old runtime under the 0.0.110 compiler.
- Fix: always replace the bundle and `pp.d.ts`, or report them as a stale framework asset.

**1.5 Breaking changes with no entry.**
- 0.0.98: the 404 page runs under the auth guard, so an unknown URL in a private application is a 303 (atelier's test failed). The changelog has no 0.0.98 entry.
- Fragment-rooted children now read the scope of the component that finally places them (pulseboard: `heading is not defined`).
- A POST to a page without rpcs went from 405 to 404 (pulseboard).

**1.6 Changes with no detector.**
- Caught rpc errors are typed `string[]` (TS2345 in kanban and courier).
- The 0.0.108 exit-code change makes `data:,` or `null` image placeholders fail `status` (reel, courier).
- `RAHTI_DUPLICATE_CLIENT_CODE` is new (shopfront, pulseboard).
- Formatter rules changed, and up to 13 untouched files failed `fmt`.
- The two 0.0.108 entries print no "Used in" line, so nothing shows whether the project was searched.

**1.7 `createdWith` is rewritten to 0.0.110**, while the same run says "since 0.0.97".

### 2. `check` / `status`

**2.1 Runtime errors have no source location (arena, beacon).** The `[PP-ERROR]` has `component:""`, no file, and about 10 lines of minified stack. Agents searched the code for the expression to find it.

**2.2 The verdict depends on what was browsed.**
- `check` turned red with no source change after a repro page loaded (beacon, arena, campus, courier, atelier, clinic).
- An agent can pass simply by not opening a broken page. One agent (ledger) worked around a repro page to get green.

**2.3 The error count does not match the list (courier).** `status` said "5 errors" and listed 20 warnings and no errors, in `--json` too. Errors should be listed first.

**2.4 Full stacks bury the summary.** campus printed 146 stacks, and clinic printed 9 identical ones. Print one stack per distinct error with a count.

**2.5 `note[stale]` fires after an edit to a test-only file** (clinic, campus, courier).

**2.6 `no-frame` versus `visibility: visible`.** Background tabs in a pane that is shown report `visible` but get no frames. `no-frame` catches this, but `hidden` does not.

### 3. Documents

**3.1 Test `setup()` must replay every policy, not only auth (ledger, reel, pulseboard).** The CSP refused the application's Trusted Types policy because `security::configure` never ran in tests.

**3.2 No upgrade checklist in `testing.md`.**
- It has no checklist for adding browser tests to an existing project.
- Its `version = "…"` example does not show the path-dependency form.

**3.3 `macro_rules!` substitution (ATLAS-08).**
- AGENTS.md rule 4 says `macro_rules!` variables substitute into markup. Inside a `{…}` binding they ship as literal text, and nothing reports it.
- Fix: either `html!` handles them or the rule says where they stop.

**3.4 The Android preview has no touch.** `native-packaging.md` "Build in a browser" does not say that `?rahti-native=android` leaves out touch, so swipe and drag handlers never bind.

**3.5 Placeholders.** `pulsepoint.md` does not say that a URL placeholder must be an image that loads.

**3.6 The duplicate-code relay rule.** The `explain` entry does not state the relay rule. Pulseboard restructured its components to satisfy the checker rather than to improve the design. The agent also had to infer from `TS7006` that a `Props` typedef does not type an arrow function passed as a prop.

### 4. Framework and tooling

**4.1 rustls deprecation (beacon).** A deprecation warning inside `rahti`'s `a2a/client.rs` fails the application's `check`. The workaround was pinning rustls to 0.23.46 in the lockfile, a TLS patch downgrade that the owner should judge.

**4.2 Flaky conformance test (helpdesk).**
- `rahti::auth::conformance` writes rows that expire in 1970. On a process's first sign-in, `purge_expired` deletes them, so a parallel test can race the contract test.
- The failing assertion has no message.

**4.3 `fmt` needs two runs (ledger).**

**4.4 The `Browser::click` error** ("no stable, unobstructed visible element matches") does not say that a hidden element matched first (clinic, campus).

### 5. Runtime (PulsePoint)

**5.1 ARENA-08** compiles and type-checks, then fails in the browser. This is the worst kind for an agent: a green build that is wrong.

**5.2 Repeats.** Several open bugs were found in more than one application: BEACON-03 = CAMPUS-04, FIELDKIT-08 = REEL-05, and ATLAS-14 = REEL-04.

**5.3 Touch handlers.** `isNativeEventAttributeName` requires `"ontouchstart" in element`, so touch handlers never bind in a browser without touch, and nothing warns.

## The change most agents asked for

`upgrade` should hold itself to `check`'s standard. Concretely:
- wire what it adds, or print the exact edits;
- always refresh framework-owned assets;
- match the construct a change affects, not the text of the file;
- finish by running `cargo check --tests`, so that it never reports success on a project that `check` then fails.

## Running fifteen agents at once

- The shared browser pane does not suit parallel agents. Background tabs get no animation frames, so almost every application got `no-frame` notes, and one agent was handed another agent's tab.
- Each agent started knowing nothing of the others, so the coordinator had to pass every pitfall forward by hand in the briefs. A complete, precise "Changes to act on" list would make that unnecessary.
