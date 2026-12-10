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

## Round 7: 0.0.112 verified (2026-12-10)

All fifteen applications were upgraded from 0.0.111 to 0.0.112 with the CLI
built from `42ff54b`. Each agent then retested only its application's
failing sections: the reopened items, 6.1–6.12, and two generic checks (6.3
and 6.11). Each application's `UPGRADE-0.0.112.md` has the evidence.

**Result:**
- `upgrade` exited 0 everywhere.
- `RAHTI_BROWSER_REQUIRED=1 check` passes in all fifteen, with 0 warnings.
- The only source edits were ones a message named:
  - the `main.js` import moved to `app.js` (pulseboard, shopfront);
  - `Path` bindings renamed for the new extractor typing (campus,
    helpdesk, beacon; see 7.3).
- Every agent that had a round-6 runtime failure says it is gone.

**Held, confirmed in a real browser:**
- 5.1: arena, clinic, fieldkit and pulseboard, through parent re-renders,
  renames and reorders.
- 5.3: fieldkit (`SignaturePad` in `BottomSheet`) and atelier (Tooltip
  inside Menu and in loop rows).
- 5.8: reel. Rows with quote, `<` and brace keys keep their DOM nodes.
- 6.1: a broken binding is a `[PP-ERROR]` that fails `status`, with its
  line.
- 6.2: fragment children and a `let` template inside a component.
- 6.3: everywhere. A second `upgrade` writes nothing.
- 6.6, 6.7, 6.8 and 6.10.
- 6.4: live merging with ×N, including value-only differences.
- 6.9: `allows`, `let … else`, and `Path<i32>`.
- 6.11: pass and fail counts, and `fmt` rebuilds a stale route table.
- 6.12: the static export no longer prints JSON request lines, and the
  `testing.md` and dry-run wording is fixed.

**Still failing, or new.** Fixed in the working tree after this round, for
release as 0.0.113:

| Item | Status | Priority | Side | What | Where to reproduce (`rahti-field-tests\<app>`) |
| --- | --- | --- | --- | --- | --- |
| 7.1 (2.1) | **Fixed** | medium | rahti `dev.rs` `locate()`, `client.rs` `Origins::places` | A browser error's place is narrowed by FILE, not by block. When the same expression text appears in another block of the same file, the real line can be listed 4th of 5, or not first. `atAmbiguous` is set only when the places span several files, so nothing says the place is uncertain, and `check` prints the wrong line. Places are sorted as text, so `:43` comes after `:144`. `reportedBlock` is often null. Cross-file and cross-route cases now hold. **Where:** `rahti` `client.rs` `Place` and `Origins::places`: each place keeps the block that wrote it and places sort by file, then line number. `dev.rs` `locate`: places are narrowed by the block the runtime named, then its files, then the route's; `atAmbiguous` is set whenever more than one place is left. `reportedBlock` is absent by design when the page did not rename the boundary. The fields are now `component` and `block` (7.7). | **studio**: two `{x}` that throw, in two blocks of one page (`page.rs:8`, `:27`). **atelier**: ATELIER-09 repro at `src/app/lab/page.rs:77`, reported as `:143`. **courier**: `<i>{tick}</i>` at `src/app/lab/children/page.rs:115`, 8 `{tick}` in that file. **reel**: `<Chip><>{tick}</></Chip>` with another `{tick}` in `src/components/lab.rs:123`. |
| 7.2 (6.5) | **Fixed** | medium | rahti `observability.rs` `note_redirect` | Two bugs in recording redirects. (a) A redirect is recorded only in the `!policy.enabled` branch, so an app that turns production observability on in development records none, and its redirect-only route stays `untested` with no reason given. (b) `is_redirection()` matches `304 Not Modified`, so every revalidated asset is written as `{"kind":"redirect","to":""}`. In atlas, `coverage` then matched `/favicon.ico` against `/{locale}`, printed `note[redirected] /{locale} → ` and dropped a route that was never loaded from `untested`. **Where:** `observability.rs` `redirect_target`: only a 3xx with a `Location` is a redirect, so a 304 is not; `note_redirect` is called in the observability-on branch too. | (a) **clinic** `/signin` and **beacon** `/signin`: both enable observability. (b) **atlas** `/{locale}`, and `dev.log` in any app after a reload. |
| 7.3 (6.9) | **Fixed** | low | rahti-build `server_values.rs` | Since extractor parameters are typed, a `Path(id)` shadowed by `let id = parse(&id)?` is "bound 2 times … rename all but one". Ordinary Rust shadowing that 0.0.111 accepted now needs a rename; a type annotation does not clear it. Values from `as u64`, an `if` block, `.clone()` and `.unwrap_or_default()` still need a type. **Where:** `rahti-build` `server_values.rs` `Context::read`: a name is the last parameter or `let` of the function's own body above the template, so shadowing is read as Rust reads it and a type on the second `let` types it. A name also bound inside a block, closure or pattern stays open. `as`, an `if` block and a method call still state no type, by design. | **helpdesk** `src/app/tickets/[id]/page.rs` (now `Path(raw)`); **beacon** `src/app/console/incidents/[id]/page.rs:93`; **campus** lesson, exam and exercise pages. |
| 7.4 (6.9) | **Fixed** | low | rahti-build `server_values.rs` | Inside a `macro_rules!` page the 5 open values stay. The `next:` line, "give the value a type in Rust", cannot clear them: every `let` was typed and the notes stayed. It should say to move the script into a function's own `html!`. **Where:** `server_values.rs` `Open::unplaced`, `scriptUnplaced` in `--json`; `check.rs` `script_problems`: the reason and the `next:` line say to move the script into the `html!` of a function written outside the macro. `pulsepoint.md` "Typed server values". | **ledger** `/grid`. |
| 7.5 (6.4) | **Fixed** | low | rahti `dev.rs` `carry_over` | Over a restart, `unresolved` compares raw messages, which include the stack and instance ids. The counts come out wrong (×4 instead of ×17), and copies of one error fill the 5-per-route cap, so a distinct error is dropped. The live view and `unresolved` also quote different members of a merged group (last vs first). **Where:** `rahti` `dev.rs` `carry_over` / `failure_shape`: carried records are one error when level, place and the message ahead of its stack (digit runs normalised) agree; the latest record's words are kept, as the live view quotes. `rahti-build` `browser_report` adds a carried record's own count. | **clinic** `/lab/owned` (CLINIC-04 shape plus a value probe); **kanban** `/lab`. |
| 7.6 (6.11) | **Fixed** | low | cargo-rahti `check` | A render error that `check`'s own test run records (`RAHTI_UNSCOPED_BINDING`) is only a note, `tests ok (21 passed; 1 note)`. `check` fails only once a browser has loaded the route. With no page loaded, `status` says "no page is verified" while `check` still prints `OK: every check passed`. Ignored tests are not counted. **Where:** `check.rs` `test_notes`: a render error the test run recorded is an error. `counted` / `tests_detail`: ignored tests are counted. `server_detail` / `unverified`: the `server` line says how many page routes were loaded, and a pass with none says no page is verified (`caveat` in `--json`); the exit code of that pass stays 0, the owner's call. | **atelier** ATELIER-09 repro; **courier** fragment repro; **ledger** `check` right after restart. |
| 7.7 (2.1) | **Fixed** | low | dev client | A `[PP-WARN]` carries `file` but no `at` line, no `expression` and no block. `component` is still `""` beside a correct `reportedComponent` in every record. **Where:** `dev.js` / `dev.rs`: a record's `component` is the boundary the runtime named and `block` its server id; the focused boundary is `focused`, left out when there is none. `client.rs` `Origins::start_of_block`: a record with a block and no code carries `blockAt`, which `status` prints as `in the block at file.rs:line`. A duplicate-key warning has no expression to place more exactly. | **fieldkit** and **pulseboard**: a duplicate-key warning. |
| 7.8 (6.12) | **Fixed** | low | dev client / rahti-build | Leftovers: a hand-typed `console.warn` is still recorded as the page's warning (ledger `/lab`). `no-frame` gives the cause "visible" after a fast leave (ledger `/ledger`). The simulated-bridge line is printed once per route (fieldkit). The static export still lists every URL and every RPC page (about 3,100 lines for atlas). A failing binding is printed twice per state change (clinic). **Where:** `dev.js` `typedByHand`: a console call typed by hand is not recorded. `dev.js` `awaitingFrame`: a frame is recorded for every route loaded since the last one, so a client navigation away before the frame leaves no `no-frame`. `rahti-build` `browser_report`: one native call is listed once with its `routes`. `static_export.rs` `describe`: the first twenty pages of each list, every redirect and skip. A page left before its first frame writes a `left` record (`dev.js` `left`), and its `no-frame` note has the cause `left` (`rahti-build` `unpainted_notes`). A failing binding in children is reported once per state change: runtime `ClientCode.holdBindingReports`, used by `OwnedTemplateManager.rendersTheSame`, whose compare-only render reported beside the real one; `ts/__tests__/FieldTestRoundSeven.test.ts`, and both bundle copies carry it. | as named |
| 7.9 (1.7) | **Fixed** | low | cargo-rahti `upgrade` | `createdWith` overwritten by 0.0.110 is never repaired (kanban: git has 0.0.97). **Where:** no code: `upgrade` has not rewritten the key since 0.0.111, and a repair would read a project's git history for the sake of one release. `createdWith` was set back to `0.0.97`, the value each project's first commit has, by hand in the four applications. | kanban, fieldkit, atelier, campus |

## Round 6: 0.0.111 verified (2026-12-09)

All fifteen applications were upgraded from 0.0.110 to 0.0.111, built with
the CLI from `722689c`. Each agent checked every item below that its
application could exercise, with evidence. Each application's
`UPGRADE-0.0.111.md` has the detail.

**Result:**
- `upgrade` exited 0 in all fifteen applications.
- `check` passes in all fifteen, with 0 warnings. That includes arena,
  whose remaining browser error is item 5.1.
- No application needed a source edit beyond what a message named.
- All fifteen agents said this release is noticeably easier for an agent
  than 0.0.110.

**Held, confirmed across apps:**
- 1.1–1.4, 1.6, 1.7: `upgrade` wires the browser test, gives no false
  0.0.107 hits (122 → 0 or real ones), always replaces the bundle, and ends
  with checks. `createdWith` is no longer rewritten, but a value already
  overwritten in 0.0.110 is not repaired.
- 2.2, 2.3, 2.5, 2.6, 3.1–3.6, 4.1–4.4: all held.
- From 5.2, 5.4–5.7, and most of 5.8: BEACON-02/03, CAMPUS-04, ATLAS-06/08/14/17/19, REEL-04/05,
  LEDGER-12/13/14, CLINIC-04/07, COURIER-11, ATELIER-01/09, FIELDKIT-04,
  ARENA-11/12, and touch handlers.

**Reopened.** Each was fixed after this round; the to-do table below has
the "Where (round 6)" of each fix.

| Item | Apps | What still fails | Where to reproduce (`rahti-field-tests\<app>`) |
| --- | --- | --- | --- |
| 2.1 | atelier, courier, studio, reel, campus, fieldkit | A browser error's `at`/`file` is found by matching the expression's text against every binding, capped at 5. When the component id is empty or unknown, it names another route's file and hides the real line in `atOthers`. Cause: `locate()` in `crates/rahti/src/dev.rs` narrows only by a known component id. `reportedComponent` in `dev.log` is right, and `component` stays `""`. Render errors are exact. `[PP-WARN]` entries carry `at: null`. | **atelier**: `src/app/lab/page.rs:78`. Put `{tick}` back in the `let shaped` before `<Frame>`. The report names `lab/many/page.rs`. **courier**: `/lab/children`, `src/app/lab/children/page.rs:49`. It names `lab/boundaries/page.rs:18,26`. **reel**: an unscoped `{tick}` on a new route is blamed on `src/app/(app)/lab/page.rs:122`. **campus**: `/lab`, `src/app/[locale]/lab/page.rs`. The binding is at :157 and `at` gives :271, the `throw`. **fieldkit**: warnings with `at: null` on `/android/inspect/[id]`. |
| 5.1 | arena, fieldkit, clinic, pulseboard | A scripted child block in a `pp-for` row loses its row value after a **parent** re-render followed by the child's own update. First render and the child's own updates are fine. Likely cause: `Component.clearLoopValues()` drops captured row values, and a row the morph keeps never stores them again under the id its `pp-loop-scope` names, so `readRowScope()` returns null. Pulseboard's variant blanks the block's own `local` state too, and only `[PP-WARN] Invalid template child of type "object"` reports it. Kept repros: arena `/lab/children`, clinic `/lab/rowchild`, fieldkit `/android/lab`. | **arena**: `/lab/children`, `src/app/lab/children/page.rs` section 3. Click "Next round", then a row's `+`. **clinic**: `/lab/rowchild`, `src/app/lab/rowchild/page.rs` third list. Child update, then parent re-render, then child update. **fieldkit**: `/android/lab`, `src/app/android/lab/page.rs` section `#row-in-scripted-child`. **pulseboard**: the probe was removed; the recipe is in its `UPGRADE-0.0.111.md` P1. |
| 5.3 | atelier, fieldkit | A component's own root ref and a directly placed caller ref bind. A caller's `pp-ref` on a component tag **inside another component's children or a loop row** stays null: `<BottomSheet><SignaturePad pp-ref={signatureBox}/></BottomSheet>`, and Tooltip's `anchor` inside Menu children. A `[PP-WARN]` is logged, and `status` stays green. Studio and pulseboard could not reproduce it. | **fieldkit**: `/android/inspect/[id]`, `src/app/android/inspect/[id]/page.rs:97`, `<SignaturePad pp-ref={signatureBox}>` in `<BottomSheet>` children. Its `[PP-WARN]` fires on every load. **atelier**: `/lab`, `src/app/lab/page.rs:97` and `:210`, Tooltip inside Menu children and loop rows. The bubble sits at 0,0. |
| 5.8 | reel | The "abandoned loop row reuse" warning still fires for a keyed `pp-for` whose keys contain `"`, `<` or braces. Keys "a"/"b" are silent. Output is correct; only row reuse is lost. | **reel**: `/lab`, `src/app/(app)/lab/page.rs`, the keyed loop whose keys contain braces. Plain load. |

**Partly held, gap recorded as a new item below:** 1.5 (6.6), 2.2 (6.3)
and 2.4 (6.4).

## New items from round 6

Fixed in the working tree after this round, for release as 0.0.112. The
runtime fixes are in `pulsepoint-dev` with their tests
(`ts/__tests__/FieldTestRoundSix.test.ts`), and both bundle copies carry
them. The demonstration application proves them at `/contracts/nesting`.

| Item | Status | Priority | Side | What | Where to reproduce (`rahti-field-tests\<app>`) |
| --- | --- | --- | --- | --- | --- |
| 6.1 | **Fixed** | high | rahti-build `judge` / dev client | A `[PP-WARN]` that means the UI is broken does not fail `status` or `check`, and carries no location. Examples: 5.1's "Invalid template child", 5.3's unbound ref. The worst bugs this round sat under a green verdict. **Where:** runtime: sixteen reports that mean a broken page are `[PP-ERROR]` (`console.error`), so `judge` fails the route; each carries `{component, block, expression}`. `pulsepoint.md` "Reading a Runtime Message"; `changes.rs` 0.0.112. | fieldkit `/android/inspect/[id]` (5.3 warning); pulseboard P1 recipe (5.1 warning) |
| 6.2 | **Fixed** | medium | rahti-macros `names.rs` / render check | Some unscoped bindings pass compile, the render check and `check`, and only fail in the browser. Fragment-rooted children between component tags that read the writer's state, `<Frame><><i>{tick}</i></></Frame>` (courier, pulseboard). A template built in a `let` inside a `#[component]` and handed to a script-less component (reel). In pulseboard, a same-named element `id` resolves through `window` and only warns. **Where:** `rahti-js` `template.rs` `ChildBlock.reads` + `rahti-macros` `handed_bindings` → `rahti::unscoped::bind`: fragment children are reported at render. `#[component]` writes `@within` on every `html!` of its function, so a `let` template is the component's. `crates/rahti/tests/router.rs` `fragment_children_that_read_the_writer_are_reported`. The same-named element `id` that resolves through `window` is not handled. | courier `src/app/lab/children/page.rs`: put back `<Frame><><i>{tick}</i></></Frame>`. reel: `let nested = html!{<Nest><i>{tick}</i></Nest>}` inside a `#[component]`. |
| 6.3 | **Fixed** | medium | cargo-rahti `upgrade` | A no-op `upgrade` rewrites `rahti.config.json` with identical bytes. The server is then STALE and `status` exits 1, and the restart clears every route's coverage (6 apps). **Where:** `upgrade.rs` `write_changed`: a file whose bytes would not change is not written. | any app: run `cargo rahti upgrade` twice, then `cargo rahti status` |
| 6.4 | **Fixed** | low | rahti-build `browser_report` | The `unresolved` list is not deduplicated: the same error is printed 2–5 times with no ×N (9 apps). Errors that differ only by a value in the message (`probe 0/1/2`) are not merged. One handler failure counts as two errors (beacon, fieldkit). **Where:** `rahti-build` `dev_server.rs` `shape`: problems and `unresolved` are merged with digit runs normalised and carry a `count`; `dev.rs` `carry_over` carries an error once. The runtime reports a failed handler in one console call. | clinic `/lab/owned` (5 copies); campus `/lab` probe; kanban `/lab` value probe |
| 6.5 | **Fixed** | low | rahti-build `judge` | A route that only redirects can never be loaded, so `note[untested]` never clears and full coverage is unreachable (campus, atlas, atelier, courier, clinic). Separately, `status` passes with 0 of N routes loaded. **Where:** `observability.rs` `note_redirect` → `redirect` record; `coverage.redirected` and `note[redirected]`, not `untested`. With 0 pages loaded the verdict says `no page is verified`; the exit code stays 0 (a failure there is the owner's call). | campus `/`, courier `/signin`, clinic `/signin`, atlas `/` and `/signin` |
| 6.6 | **Fixed** | low | `changes.rs` | The 0.0.98 404-under-guard detector matches the text `NOT_FOUND`: 19 false hits in atelier's `tenancy.rs` beside 1 real one. `RAHTI_UNSCOPED_BINDING` changes the verdict for existing code but is listed under Added, with no upgrade entry. **Where:** `changes.rs` `expects_a_404_signed_out` (per function, skips ones that sign in); `RAHTI_UNSCOPED_BINDING` has a 0.0.111 Breaking entry. | atelier: a scratch copy with `upgradedWith: 0.0.97` and `src/tests/tenancy.rs` |
| 6.7 | **Fixed** | medium | docs `pulsepoint.md` / app scaffold | `public/js/main.js` is still the only documented place for application imports. Following "Write It Once" makes it "yours", and upgrades stop refreshing it without a word (shopfront). **Where:** the scaffold writes `public/js/app.js`, the application's; `main.js` imports it and stays the scaffold's; `preload.rs` follows its imports; `changes.rs` 0.0.112 lists imports added to `main.js`. | shopfront `public/js/main.js` (kept as yours) |
| 6.8 | **Fixed** | medium | rahti `browser` / docs `testing.md` | Nothing helps a test of an optimistic update. `wait_for` succeeds on the optimistic state (visible at 60 ms) that the server later rolls back. There is no settle helper and no guidance (kanban). **Where:** `rahti::browser` `settle` / `settle_within`; `testing.md` "Testing an Optimistic Update". | kanban `src/tests/browser.rs`, the refused-move test on a board page |
| 6.9 | **Fixed** | low | rahti-build `server_values.rs` | The open-value check cannot read the return type of a library function such as `rahti::authorization::allows` (beacon), treats `let Some(x) = x else` as two bindings (fieldkit), and asks for a type on `Path(id): Path<i32>` (reel). Values inside a `macro_rules!` page cannot be cleared without a rewrite (ledger). **Where:** `server_values.rs`: `extracted` (`Path(id): Path<i32>`), `held` (`let Some(x) = … else`), `RAHTI_FUNCTIONS` (`allows` and eight more, through `use`). A script in a `macro_rules!` page is still open. | beacon `src/app/console/incidents/page.rs:60` and `rules/page.rs`; fieldkit `src/components/checklist.rs` (`let Some`); reel edit and watch pages (`Path<i32>`); ledger `/grid` |
| 6.10 | **Fixed** | low | rahti `auth` conformance / docs `testing.md` | `rahti::auth::conformance` needs the database connected. Without `setup()` first it fails at a timing-dependent rule with "the database is not connected" (helpdesk). **Where:** `auth/store.rs` `conformance` asks the store once first and fails with `the store cannot be asked anything: …`; `authentication.md`. | helpdesk `src/tests/`: the conformance test without `setup().await` |
| 6.11 | **Fixed** | low | cargo-rahti `check` / `fmt` | When a test fails, `check` prints "tests 1 problem" with no pass count and no word on skipped browser tests (courier). After a route is deleted, `fmt` exits 1 on a missing file in the generated `routes.rs` until a build regenerates it (studio). `check` once said OK while its own test run had written a render error (atelier). **Where:** `check.rs` `tests_detail` / `test_notes` (pass count beside a failure, skipped browser tests, a note for a binding a test rendered); `fmt.rs` `missing_routes` rebuilds the route table. | courier: a failing test; studio: delete a route, then `fmt`; atelier: `check` after the ATELIER-09 repro |
| 6.12 | **Partly fixed** | low | docs and output | Small wording issues:<br>- `testing.md` step 2 still says a missing `mod browser;` gives no error.<br>- The dry run says "which this command has just written".<br>- "Next:" lines name JSON fields.<br>- `build --static` prints thousands of JSON request lines into its summary.<br>- `status` repeats the simulated-Android-bridge line per load.<br>- A page left within about a second stays untested.<br>- A `console.warn` typed by hand is recorded as the page's.<br>- A deleted route keeps `loads=1`. **Where:** `testing.md` step 2, the dry-run wording, the `next:` lines, one `×N` line for native calls, and no request records during `build --static` are done. Still open: a page left within a second stays untested, a hand-typed `console.warn` is recorded as the page's, a deleted route keeps `loads=1`. | `docs/conventions/testing.md` step 2 (studio); atlas and campus `build --static`; fieldkit `status` on `/desktop` |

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
| 2.1 | **Fixed** | high | PulsePoint + dev client | Runtime errors carry no `file.rs:line`: `component:""` and a minified stack. **Where:** Runtime `FailureDetail.ts` (`{component, expression}`); `rahti-macros` `origin()`, `rahti::client::ClientOrigin`, `dev.rs` `locate()`: a browser error carries `at: file.rs:line`. **Where (round 6):** `rahti` `dev.rs` `locate`: places are narrowed by the block the runtime named (`reportedBlock`, the served id), then by the route's own `page.rs` and layouts; places left in several files are `atAmbiguous` and name no file; `calledFrom` names the binding that called a script line. Runtime `FailureDetail` `{component, block, expression}` is on every report, warnings included, and names the writer of code in children. |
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
| 5.1 | **Fixed** | high | PulsePoint | ARENA-08: a `pp-for` row is not given to a scripted child block, although rule 10 says it is. **Where:** `TemplateCompiler.captureLoopVariablesInOwnBlocks`, `Component.readRowScope`. **Where (round 6):** `TemplateCompiler.captureLoopVariablesInOwnBlocks` vetoes the row plan for a row that holds an own block, so the row capture is stored on every parent render. Demo `/contracts/nesting`, browser test `a_block_inside_another_block_keeps_its_scope_its_row_and_its_refs`. |
| 5.2 | **Fixed** | high | PulsePoint | BEACON-03 = CAMPUS-04: brace text in owned children inside a loop row is evaluated as code. **Where:** `TemplateCompiler.encodeBracesOfOwnedChildren`. |
| 5.3 | **Fixed** | medium | PulsePoint | FIELDKIT-08 = REEL-05: a component root's own `pp-ref` stays null. **Where:** `rahti` `attrs.rs` `AttrList::put` and runtime `splitRefBindings`: a root binds its own ref and the caller's. **Where (round 6):** `OwnedTemplateManager.markOwnedBindings` stamps `pp-ref-owner` on a root carrying two refs; `Component.bindRefs` falls back to the component's own ref when the owner's value of that name is not a ref. Same demo and browser test. |
| 5.4 | **Fixed** | medium | PulsePoint | ATLAS-14 = REEL-04: a context provider written in children never provides. **Where:** `Component.readContextCapture`, `NestedBoundaryManager.resolveContextProviderBoundary`. |
| 5.5 | **Fixed** | medium | PulsePoint | BEACON-02: a component root's handlers and `pp-ref` run in the owner's scope. **Where:** `OwnedTemplateManager.markOwnedBindings`, `Component.bindRefs`. |
| 5.6 | **Fixed** | medium | PulsePoint | LEDGER-12: children of a fragment-rooted component inside a `pp-for` row lose the loop variable. **Where:** `OwnedTemplateManager.extractOwnedTemplates`. |
| 5.7 | **Fixed** | low | PulsePoint | `ontouchstart` is bound only when the element supports touch, with no warning (FIELDKIT). **Where:** `utils.isNativeEventAttributeName`: touch and focus handlers bind in every browser. |
| 5.8 | **Fixed** | low | PulsePoint | Still open from earlier rounds: ATELIER-01/09, CLINIC-04/07, COURIER-11, FIELDKIT-04, ARENA-11/12, ATLAS-06/17/19, LEDGER-13/14. **Where:** ATELIER-01 (with 5.2), CLINIC-04, CLINIC-07, FIELDKIT-04, ATLAS-06, LEDGER-13 (with 5.3) in the runtime. ARENA-11 = LEDGER-14 and ARENA-12: `DomMorpher.morphKeyedChildren`, `TemplateCompiler.loopSharesItsParent`, a row is matched by its loop and its key. ATELIER-09 = COURIER-11: `rahti-macros` `names.rs` `unscoped`, `RAHTI_UNSCOPED_BINDING`. ATLAS-17: `rahti` `static_export.rs` `redirect_document`, redirect documents and true skip reasons. ATLAS-19: `rahti-build` `server_values.rs` `Open`, each open value with its place and reason. **Where (round 6):** `LoopRowCache.escapeKeyForAttribute` no longer escapes an escaped key twice; `DomMorpher.getElementKey` does not evaluate a literal key that starts with `{`. Same demo and browser test (row identity asserted). |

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
