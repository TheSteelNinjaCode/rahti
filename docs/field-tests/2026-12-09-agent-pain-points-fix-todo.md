# Agent pain points: the fix to-do list

This file lists what is still **hard or uncomfortable for a coding agent**
working with Rahti, and tracks the fixing of it. Every item has one goal:
an agent gets it right the first time, without having to understand the
machinery behind it.

## Where things stand (2026-12-10)

Rounds 5 to 9 had a coding agent upgrade and exercise each of the fifteen
applications in `rahti-field-tests\<app>`, acting as a user of the
framework. Every item those rounds found is fixed and retested in the
applications that reported it. The fixes are unreleased, on top of 0.0.114,
and recorded under `## 0.0.115` in `docs/conventions/changelog.md` (commits
`6c33ea7`, `3cffee6`; PulsePoint `fb93bb6`). All fifteen applications are at
`upgradedWith` 0.0.114, `createdWith` 0.0.97, and the current runtime
bundle, and each passes `RAHTI_BROWSER_REQUIRED=1 cargo rahti check`.

The round-by-round history (rounds 5 to 9: findings, causes, fixes,
retests) is in this file's git history, and each application's evidence is
in its `UPGRADE-0.0.110.md`, `UPGRADE-0.0.112.md` and `UPGRADE-0.0.114.md`.

What remains are three things that bother an agent. No single bug causes
them; they come from how the pieces fit together. They are the focus now.

| # | Pain point | Priority | Side |
| --- | --- | --- | --- |
| P1 | Block identity is reconstructed after the fact | high | `html!`, runtime, `dev.rs` |
| P2 | The workspace `AGENTS.md` is too long to hold | medium | documents |
| P3 | A page in a hidden browser pane proves nothing, and the agent cannot fix that | high | CLI, `rahti::browser` |

## What bothers me, in my own words

- **When a diagnostic is wrong, it is worse than no diagnostic.** Most of
  rounds 8 and 9 were bugs in the layer that says where a failure is. I
  trust `at` and `blockAt`, so a wrong line sends me to fix the wrong file
  with full confidence. Every remaining source of guessing in that layer
  costs more than it looks. P1 is the largest one left.
- **I needed three attempts at 8.2, inside the framework, with the source
  open.** If block identity was that hard for me to get right, the code
  that decides it is too clever. It should be a fact written down at
  compile time, not something the server works out from naming patterns.
- **I cannot hold 62 rules at once.** I read `AGENTS.md` first, as I am
  told to, and a rule of 575 words reads like a document, not a rule. What
  actually keeps me right is the compiler refusing and the status verdict,
  not my memory of rule 10.
- **In 14 of 15 applications, every page I loaded was "not painted".** The
  notes are correct and do not change the exit code. But I could not show
  the pane, so I could not finish the job the notes ask for, and I ended
  each report with "environment, not framework". That is a verdict I
  cannot act on.

## P1: block identity is reconstructed after the fact

**What the agent sees.** A warning raised in a page and one raised in
children with their own `<script>` written inside it need different
`blockAt` lines. Getting that right took three fixes in round 9
(pulseboard, fieldkit).

**Why (facts, as of `3cffee6`).**

- `html!` stamps children between component tags that carry a `<script>`
  with the *same* `pp-component` id as the block that wrote them
  (`stamp_component_children` in `crates/rahti-macros/src/lib.rs`: a
  convention file "names every child block after itself").
- The runtime then numbers repeated ids by occurrence (`page_x_1`,
  `page_x_2`, `ensureBoundaryIdentity` in PulsePoint's
  `NestedBoundaryManager.ts`). A second instance of a component gets the
  same kind of number, so the two cases cannot be told apart from the id.
- Round 9 papered over this with three layers:
  - `html!` records the children's origins as `<writer>_` (`origin()`);
  - the runtime reports `nested: true` for a boundary inside another of
    the same id (`FailureDetail.ts`);
  - `dev.rs` `locate` and `client.rs` `of_block` try exact, then nested,
    then any numbered instance. That is 14 id-matching sites in
    `client.rs` and `dev.rs`.

**Fix.**

1. `html!` gives children with their own `<script>` an id of their own at
   compile time, distinct from every numbered instance: for example
   `<writer>_c<N>`, where `N` is the block's index in its template
   (`ClientSource::block` already numbers it). The origin records that
   exact id.
2. Remove the patches: the `<writer>_` marker in `origin()`, the `nested`
   field in `FailureDetail.ts` and `dev.js`, the nested tier in
   `of_block` and `locate`, and `Origins::has_block`. `is_instance_of`
   remains only for real repeated instances, the numbers the runtime adds.
3. Before changing the id, check everything that reads it:
   - `pp-owner` and `pp-event-owner` written for those children;
   - `Written::file_of` (the manifest's `components`), which matches by
     instance;
   - `hot.rs` `block_at` and the template patch's `was` lines;
   - every test, snapshot and browser test that asserts an id.

   Rule 62 applies if any authored form changes; none is expected, because
   the id is written by `html!`.

**Done when.**

- A browser test renders a page with two scripted child blocks and a
  repeated component, raises a warning in each, and gets four distinct
  `blockAt` lines with no `nested` field anywhere.
- The id-matching code in `client.rs` and `dev.rs` is smaller than it is
  now.
- pulseboard and fieldkit re-run the 8.2 probes and hold.

**Done (2026-12-10, uncommitted at the time of writing).**

- `html!` names children with a `<script>` of their own
  `<writer>_c<tag line>` (`rahti_js::template::child_block_id`) and records
  their code under that id.
- The round-9 patches are gone: the `<writer>_` marker, the runtime's
  `nested` field, the nested tier in `of_block` and `locate`, and
  `Origins::has_block`. The id-matching sites in `client.rs` and `dev.rs`
  went from 14 to 5, plus one
  `writer_of` for the manifest lookup.
- The shared id had carried one meaning in the runtime: a loop row hands
  its variables to a nested block written inline by the row's block.
  PulsePoint's `writtenInlineBy` (`TemplateCompiler.ts`) now says so for
  `<writer>_c<n>` too. Two browser tests caught this before the change
  shipped.
- A template edit applied without a build names a child block by the line
  its tag was compiled at (`hot.rs` `block_of`), so the recorded block
  matches the id on the page. Template-own code no longer lands in a child
  block.
- Retested: pulseboard (page `:81`, children `:47` as `page_bb338286_c37`)
  and fieldkit (page `:198`, children `:61` as `_c58` and `_c58_1`), after
  a full build, after a template-only apply, and after an edit that moved
  the lines.
- Not done as written: there is no single browser test with four blocks.
  The chain is tested link by link: the macro stamps the id it records, the
  runtime reports it and gives it the row, and `locate` resolves page,
  page instance, child, and child instance. The field retest covers the
  whole chain in a browser.

## P2: the workspace `AGENTS.md` is too long to hold

**What the agent sees.** This workspace's `AGENTS.md` is 1,077 lines and
about 10,000 words, with 62 numbered rules. The longest are:

| Rule | Words |
| --- | --- |
| 10 | 575 |
| 5 | 822, with the sections that follow it |
| 11 | 392 |
| 55 | 339 |
| 50 | 312 |

The 35 convention documents add about 124,000 words. An agent reads
`AGENTS.md` whole, then forgets most of it while working.

**What is already right.** The `AGENTS.md` a scaffolded application gets is
152 lines and about 1,050 words. It leads with the loop:

1. `cargo rahti docs <words>` to look something up;
2. `cargo rahti check` after an edit;
3. `cargo rahti explain <CODE>` for a refusal;
4. `cargo rahti status`.

Every refusal names the form to write. The pain is in this workspace's
copy, the one used to change the framework.

**Fix.**

1. Rewrite each numbered rule as the rule itself: one to four lines,
   followed by the document and section that hold the detail. Rules 10 and
   11 move their worked detail into `pulsepoint.md` and `rpc-and-uploads.md`
   (much of it is already there; keep one copy).
2. Open the file with the same short loop as the scaffold's: look it up,
   edit, `check`, `status`. The rule list comes after.
3. Keep this workspace's development-only sections ("PulsePoint Source",
   "Performance Baseline", "Release Loop"). They are short and specific to
   this repository.
4. Add a test that fails when a numbered rule grows past a word budget
   (for example 120 words), so the file does not grow back.

**Done when.**

- The file is under about 4,000 words.
- No rule is over budget.
- Every rule's detail is reachable through `cargo rahti docs` from its
  pointer.
- An agent given only the new file and the tooling makes the round-9
  fixes without missing a rule. This can be checked by repeating one
  round-9 item with a fresh agent.

**Done (2026-12-10, uncommitted at the time of writing).**

- `AGENTS.md` went from 10,017 words to 4,392, and the 62 rules from 6,779
  to about 1,750. The largest rule is 63 words. Rule numbers are
  unchanged.
- The file opens with "The Loop" (look up, edit, `check`, `restart` plus
  `status`), then a one-line-per-document reading index, then the rules.
  Each rule is the rule itself and a `→ doc.md "Section"` pointer.
- Before cutting, two read-only audits checked every claim in the rules
  against the documents. 15 claims had no other home, and all were moved:
  - the loop-row comments, the static-export marker, `.rahti/check/`, and
    the `@ts-nocheck` ban and "no other annotation", into shipped
    documents;
  - the refusal, `judge`, dead-code, demo database and `BREAKING` facts,
    into `workspace-testing.md` and `changelog.md`.
  The development-only sections (PulsePoint Source, Performance, Release
  Loop) are kept. Repository Map, Commands and Documentation Maintenance
  are tightened, with their facts kept.
- `rahti-build`'s `every_workspace_rule_is_short_and_points_at_a_section_that_exists`
  holds:
  - the rules numbered from 1 with no gap;
  - every rule under 80 words;
  - every pointer resolving to a heading that exists;
  - the file under 4,500 words.
- Fresh-agent check: an agent that knew only the new file answered eight
  round-9-style tasks. Seven reached the answer through the pointers. Its
  gaps are fixed:
  - rule 50 now points at the refusal-landing checklist;
  - rule 55 names the `@ts-nocheck` ban and its section;
  - rule 49 lost a dead pointer;
  - rules 7, 60 and 62 gained the boolean-list location, multi-path
    `--visit`, and the release version.
- Not done as written:
  - The file is about 4,400 words, not under 4,000. The kept
    development-only sections are about 1,150 of them.
  - The fresh agent asked whether a server-value struct's fields must be
    `pub`. "Server Value Reads" doesn't say, and I have not checked it
    against the source.

## P3: a hidden page proves nothing, and the agent cannot fix that

**What the agent sees.** In rounds 8 and 9, 14 of the 15 applications'
reports carry `note[no-frame]` on every route. The agent's browser pane was
hidden, so no page ran an animation frame. Rahti reports this correctly
(rule 60, `cause` `hidden` / `left` / `visible`), but its only advice is
"show the page and reload". An agent driving the app's built-in browser
cannot do that. Its route coverage then rests on pages nobody saw painted.

**Facts.**

- Rahti already ships a browser that always paints: `rahti::browser`
  drives a headless Chrome or Edge through the DevTools protocol
  (`crates/rahti/src/browser.rs`, behind the `browser-test` feature). A
  headless page is never hidden, and `Browser::goto` already checks
  `expect_animation_frame` after every load.
- The injected development client records `load`, `frame` and errors from
  whatever browser loads the page, including a headless one.

**Fix.**

1. Add `cargo rahti status --visit` (name to be decided). Against the
   running development server, it launches the headless browser and gives
   each page route that `note[untested]` or `note[no-frame]` names one full
   load. It waits for the first frame, then writes the usual verdict.
   - **Dynamic routes:** use the concrete paths from
     `pub async fn static_paths()` where the page has one; otherwise leave
     the route in `untested` and say why.
   - **Private routes:** skip them with a note naming the route, unless
     the application supplies a test session. Never sign in with real
     credentials.
2. The `no-frame` advice and the scaffold `AGENTS.md` point at it: "the
   page you loaded was not painted; run `cargo rahti status --visit` to
   load it in a browser that is."
3. Be explicit about what it proves: that the page rendered on the server,
   mounted and painted, and that it reported no error on load. It does not
   prove interactions. Those stay with the agent's browser or a
   `rahti::browser` test, and the report says which routes were only
   visited.
4. Keep rule 30's spirit: the CLI gains no Node and no browser download.
   It uses the installed Chrome or Edge, and says so when there is none.

**Done when.**

- In an application whose agent pane is hidden, `status --visit` turns
  every `no-frame` and every static `untested` route into a painted load.
- A test covers a hidden visit, a dynamic route with and without
  `static_paths`, and a private route.
- In round 10, no report ends with "environment, not framework".

**Done (2026-12-10, uncommitted at the time of writing).**

- `cargo rahti status --visit [path...]` (`crates/cargo-rahti/src/visit.rs`)
  drives an installed Chrome, Chromium or Edge over the DevTools protocol
  with `tungstenite`, which was already in the lockfile, so the CLI does
  not take on the `rahti` runtime.
  - It opens each untested route that has no parameter, and each
    `no-frame` route.
  - Each page gets an animation frame and 750 ms to settle, then `status`
    is read again. The visit judges nothing; the verdict and exit code are
    `status`'s own.
- The visit says, per page, `painted`, `no-frame`, `redirected` with the
  path it landed on, `status` with an HTTP status of 400 or above, or
  `failed` with Chrome's reason. It also gives the route's error and
  warning counts.
- A route with a parameter is listed with a `<param>` placeholder, never an
  invented value. The `untested` and `no-frame` notes, and the final
  `Next:` line when routes are untested, name `--visit` first.
- Tests:
  - unit tests for targets, options and wording;
  - a real-browser test: painted, query string, redirect, 404, and a
    refused connection;
  - the profile is removed and no browser is left running.
- Field: fieldkit and shopfront held every step.
  - fieldkit opened 6 routes in 9.4s; shopfront opened 4 in 7.2s.
  - A runtime `throw` gave exit 1 at its `file.rs:line`, then green after
    removal.
  - The private `/admin/products` went to `note[redirected]`.
  - Five wording problems from that round are fixed: redirect read as
    painted, an error beside "painted", the invented `/products/1`, the
    parameter hint missing from the untested `next:`, and a 404 page read
    as painted.
- Not done as written:
  - `static_paths` is not used to fill a parameter: the CLI cannot call it
    without the application, so the agent names a path.
  - "No report ends with environment, not framework" waits for round 10.
- Cause found: the extra `no-frame` routes in the field rounds came from
  background tabs that earlier checks left open in the hidden pane. They
  reloaded on every restart. They were closed.

## Order of work

1. **P1.** It is a correctness problem in the layer agents trust most, and
   it removes code.
2. **P3.** Every future field round depends on it to give a real verdict.
3. **P2.** It is easiest to do once P1 and P3 have settled the rules they
   change (rules 50, 53 and 60).

Each item lands with its tests, its documents and their `assets/docs/`
copies, and a `## 0.0.115` changelog line (or the next version's, if
0.0.115 is released first). Then round 10 retests it: one agent per
affected application, acting as a user, with the probes from this file.

## Rules for this file

- An item is open until an application that reported it retests it and it
  holds. A passing unit test is not enough.
- Record a cause as a fact with its file and function, as checked in the
  source, not as a guess.
- When an item is fixed, add a line under its "Done when" with the commit
  and the application that retested it. When all three are done, replace
  this file with the next round's findings; git keeps the history.
