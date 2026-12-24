# Development Diagnostics

## Outcome

While development mode is active, Rahti makes frontend failures visible to
tools that can read the workspace but cannot see browser DevTools:

```text
.rahti/dev.log
```

The file is newline-delimited JSON (JSONL): one complete JSON object per line.
It is truncated when a new development server process initializes, so it
describes the current server session; the one thing kept from the session
before is the errors of routes nothing has loaded since (see "Carried
Record"). The scaffold's `.gitignore` ignores `/.rahti`.

While a development server is running, the file is that server's alone. A
`cargo test` run builds the same router in its own process, and that process
neither truncates the file nor appends to it; its failures go to the test's
own output. With no server running, a test process that builds the router
starts the file itself.

Browser diagnostics are also mirrored in concise form to the server terminal.

## For Coding Agents

To check a development server without access to its terminal or a browser tab, run

```bash
cargo rahti status
```

It reports whether the server is running, whether source files changed since it
booted, which routes really loaded under this boot with their browser errors
and warnings, how background jobs are doing, and whether the scripts in
templates and in `public/js/` type-check. It then lists its notes, gives its
verdict as `Result: ok, for the 3 of 17 page route(s) loaded under this boot`
or `Result: FAILED: …`, and says what to do next.
`--json` prints the same report as JSON, and MCP returns a filtered summary
(see configuration-and-tooling.md, "Model Context Protocol"). An `MCP:` line names each command `.mcp.json`
starts that is not on `PATH`, and a `Build output:` line gives the size of
cargo's build directories as the last restart or `cargo rahti clean` measured
them; see "Build output" in `configuration-and-tooling.md`.

A source file is one under `src/` or the translation catalogs' directory,
`Cargo.toml`, `rahti.config.json`, `.env` or `build.rs`. The test suite, `src/tests/` and `src/tests.rs`, is compiled
into no server, so an edit there leaves the server current.

### Database performance

Read the `database` section of route context for candidate source locations
and observed samples (database.md "Database query evidence"). The latest
sample can add advisory notes to status, check and
`performanceFindings` in `cargo rahti diagnose --full`. None changes the exit code.

| Note | Evidence and next check |
| --- | --- |
| `db-pool-wait` | Explicit acquisition failed or reached 100 ms. Compare pool availability and connection setup. |
| `db-long-transaction` | Explicit transaction failed or reached 500 ms. Review its scope, dependencies and overlapping work. |
| `db-failure` | At least one failed callback. Check for errors converted to empty results. |
| `db-slow-query` | One callback took at least 100 ms. Repeat with comparable data and inspect the plan. |
| `db-duplicate` | A SELECT and its binds appear to repeat. Check freshness, authorization and transactions. |
| `db-n-plus-one` | One SELECT has at least five distinct bind sets. Increase the parent count to check for linear growth, then compare a batch or join. |

Compare one operation at a time. An explicit refresh and the page load
have separate samples. There is no cross-request duplicate inference.

### Performance budgets

Use a budget when a measurement must pass a limit. For example,
`cargo rahti budget /orders document queries=3 lastMs=200 --json`
accepts three queries and 200 ms exactly. Four queries fail even if
the page is fast. A missing metric also fails. In that case check the mode,
instrumentation and sample freshness, exercise the operation again and
rerun the budget. Choose limits for the application and fixture.

After exercising an operation on the current development server, use
`cargo rahti budget /orders rpc:list queries=2 duplicateReads=0 failures=0 --json`.
MCP context accepts `{"kind":"budget","target":"/orders rpc:list queries=2"}`.
The CLI exits nonzero for an exceeded or unavailable metric. MCP returns
`ok` and individual checks for a valid request. Stale builds require a refresh.

Use the manifest pattern, including placeholders, and the exact mode.
Document and navigation performance expose `lastMs`, `medianMs` and
`lastBytes`. Successful untruncated database samples expose `queries`,
`duplicateReads`, `maxDistinctReads`, `failures`, `returnedRows` when
reported, `sumMs`, `slowestMs` and `elapsedMs` (whole measured scope).
Limits are inclusive, finite and nonnegative. This checks existing evidence
and sends no requests. Each metric uses its own latest matching sample.
Control traffic and keep inputs, fixture sizes and cache state comparable.

### Route performance

For a slow page, first separate server response time from transfer and
rendering. Use the same synthetic account, filters and cache state for
both runs. Record the timings before restarting.

| Observation | Next check |
| --- | --- |
| No samples or only one mode | Check server freshness. Full-load the shown page, then navigate to it from another page. Check for redirects. |
| High `lastMs` with low `lastAssemblyMs` | Open `cargo rahti context /orders/7 --full`. Follow `serverCalls` to the awaited helpers. Compare measured `database.samples` for that mode with source candidates. |
| Large `lastBytes` or costly assembly | Check the initial list size, serialized fields and repeated markup. Check `lastPageCache` before comparing requests. |
| Fast server but slow typing or painting | Use `cargo rahti docs slow input` and "Profile a cycle" in `testing.md`. Reproduce the interaction in a shown page. |

For an instrumented database, save `cargo rahti db snapshot --json` before
editing. Repeat the same operation after restarting and check
`cargo rahti db compare --json` for a fresh matching sample. For suspected
sequential waits run a separate `cargo rahti profile /orders/7 --db-delay 50`
on safe test data. Compare `trips` and `inARow` ("A database that is further
away" in `database.md`). Keep simulated runs separate from normal timings.
Use "Performance budgets" to check the normal run against agreed limits.

Run `cargo rahti context /orders/7` after a full load and after following a
link in the application. Compare the two rows in `performance`. A `document`
request normally includes SSR HTML and the route description. A PulsePoint
`navigation` request normally sends the description without that HTML.
A successful GET can be measured even when no browser painted it.

The development server groups requests by manifest page pattern and mode.
It retains up to 256 groups in memory, each with its first five and latest
five samples. A restart or accepted template patch clears the history.
Patterns longer than 512 bytes are skipped. No concrete parameter, query,
account identifier or response content is saved in these samples.
Different users, filters and cache states can contribute to the same median.

- `requests` counts successful page responses (HTTP 200).
  `lastMs` measures server work up to the response, including waits.
  `medianMs` covers the latest five requests or as many as have completed.
  These times exclude body transfer, browser work and painting.
- `lastAssemblyMs` measures final document assembly, including the route
  description and any SSR copy. `lastBytes` counts that document before
  compression. Both are null when a page cache hit skipped assembly.
  `lastPageCache` is `HIT`, `MISS`, `BYPASS` or null when unmarked.
  Application data caches do not set this field.
- After ten requests, `baselineMs` is the first five requests' median.
  `note[route-regression]` compares it to the recent median when the latter
  is at least twice as high and at least 100 ms higher. Otherwise a median
  of at least 300 ms gives `note[slow-route]`. `note[large-page]` starts
  at 512 KiB for the last document. These are prompts to investigate.
  They appear in `status`, `check` and the full `diagnose` report's
  `performanceFindings`.
  They never fail the check. An empty sample list means no evidence.

Repeat comparable requests with the same test account and inputs. If
`lastMs` is high and assembly is cheap, read the findings of route
context and time those helpers. The difference includes middleware, page
code, layouts and other work. It cannot establish database time or query
count. Check for repeated reads and independent sequential waits. For a
large response, inspect serialized fields and initial list sizes. Compare
again after the edit, recording the old measurements before restarting.
Keep authorization checks live. A private page must not use shared page
caching. If caching derived data, scope it by all relevant inputs, bound
its lifetime and invalidate it after committed changes. See `caching.md`.

### What `status` Exits With

`cargo rahti status` exits `0` exactly when nothing failed, and `1`
otherwise. The report's `ok` is the same verdict, and `failures` lists why it
is false, each with a `code` and a `message`:

| `code` | What failed |
| --- | --- |
| `not-running` | No development server answers for this project. |
| `crashed` | The server's process aborted. See "A Server That Crashed". |
| `build` | The source does not compile. `build.output` is what the compiler said, as `cargo rahti restart` or `cargo rahti dev` last reported it to the running server. |
| `stale` | A source file changed after the server booted, and the server does not run it as it reads now. A template edit `cargo rahti dev` applied without a build is not stale once it has compiled; `patchedFiles` lists those files. |
| `scripts` | The script type-check found an error. |
| `browser` | A page loaded under this boot reported an error: a `console.error`, an uncaught exception, a rejected promise, or a resource that failed to load. Every `[PP-ERROR]` the runtime logs is such a `console.error`: it logs one when the page shows something other than what was written (a ref that stayed `null`, a value it could not render, a dropped render). A `console.warn`, a `[PP-WARN]` included, is counted and fails nothing. |
| `unresolved` | A route reported an error before the last restart and has not been loaded under this boot. |
| `server` | The server recorded a backend error under this boot: a 5xx a page or an rpc answered, or a panic. The report lists each distinct one under `Backend:`, with what recorded it (`rpc`, `page`, `auth`) and how often, and `serverErrors` in `--json` holds the latest 20. An answer given with `Error::public` is not one: it is `note[public-error]`. |
| `jobs` | The durable job store failed. |
| `visit` | `status --visit` reached nothing it was sent to, a path named to it answered with a 4xx, or any page it visited answered with a 5xx. See "Visiting Pages". |

A note never changes the code. `notes` lists each one with a `code`, a
`message` and a `next` step, and the text report prints it as
`note[code] message` with `next:` on the line below:

```text
note[untested] 14 of 17 page route(s) were not loaded under this boot, so nothing is known about them: /account, /billing, …
    next: run `cargo rahti status --visit` to load them in a headless browser (a route with a parameter needs a path: `--visit /teams/7`), or load each route your change can reach and run `cargo rahti status` again
note[redirected] 2 page route(s) answered with a redirect and were never loaded: / → /dashboard, /signin → /dashboard
    next: nothing to load for a route that always redirects; when one should have rendered (a private page asked for without a session), sign in and load it
note[answered-early] 1 page route(s) were answered by application middleware and never loaded: /maintenance (HTTP 200)
    next: nothing to load for a URL the middleware always answers; to see the page itself, make a request the middleware passes on to `next.run`
note[no-frame] no animation frame has run since the last load of 1 route(s), …; each page said it was hidden: /dashboard/sales
    next: run `cargo rahti status --visit` to load them where they are painted, or show the page, reload it, and test again
note[collapsed] content is on the page and cannot be seen, because the element around it has almost no height: /help at 1280x800: `section.border.overflow-hidden` ×5 is 0px tall over 212px of content, shrunk by its flex column
    next: keep a child of a flex column at its own height with `shrink-0`, …
note[component-box] a component's tag is an element with its own box, and it is the flex or grid item instead of the component's root: /chat at 1280x800: `<x-side-bar>` in `div.grid`: `div.overflow-y-auto` inside it grew to 7437px in a 300px container and never scrolls
    next: write `x-side-bar { display: contents; }` in the application's stylesheet, so the component's root is the item. …
note[unreadable] text is almost the colour of what is behind it, so nobody can read it: /products in the dark scheme: `h3.font-semibold` ×24 is #ededed on the #ffffff of `article.bg-white`
    next: give an element that sets its own background its own text colour too (`bg-white text-gray-900`), …
note[public-error] the application answered with `Error::public` on purpose, which fails nothing: 503 Service Unavailable — the board is busy ×2
    next: nothing to fix when the answer was meant; report a failure nobody planned with `Error::internal`, and `status` fails on it
note[rounded-integer] the browser changes the last digits of an integer past 9007199254740991: an rpc answers `[].id` of `Vec<OrderRow>`, 9007199254740993
    next: send it as text: make the field a `String` and fill it with `.to_string()`, and take a `String` where it comes back. …
note[build-output] target/ is 11.8 GiB; 7.2 GiB is from replaced versions
    next: cargo rahti clean
```

Branch a script on the exit code or on `ok`, never on the words.

While `cargo rahti dev` is compiling a template edit it has just applied,
`status` waits for that to end, up to thirty seconds, before it answers.

### The Report's Keys

`cargo rahti status --json` prints one object. With no server it holds
`running`, `crash`, `stale`, `changedFiles`, `scripts`, `buildOutput`,
`notes`, the verdict and `next`; with one it holds every key below.

| Key | Holds |
| --- | --- |
| `ok`, `failures`, `next` | the verdict, each reason it is false, and the step to take |
| `running`, `url`, `pid`, `boot`, `startedAtMs` | the server that answered |
| `stale`, `changedFiles`, `patchedFiles` | whether source is newer than the server, the latest 20 such files, and the template edits applied without a build |
| `build` | the compiler's output while the source does not compile |
| `browser` | what pages reported under this boot: `problems`, `unresolved`, `coverage`, and its `notes` |
| `api` | `route.rs` endpoints: `endpoints`, `called`, `uncalled` |
| `performance`, `performanceNotes` | each route's measurements by mode, and the notes read from them and from `database` |
| `database` | the database trips the server sampled |
| `pagePolicies` | each route pattern with `public` or `private`, where one policy covers the whole pattern |
| `serverErrors`, `serverNotes` | backend errors recorded under this boot, and each `Error::public` message a 5xx sent with its count |
| `jobs` | the queue's counters and its `storeError` |
| `devSession` | the browser-session grant: `active`, and while it is, `expiresAtMs` and `paths` |
| `scripts` | the script type errors |
| `buildOutput` | the size of the build output |
| `notes` | every `note[…]` of the report |
| `mcpMissing` | the commands `.mcp.json` starts that are not installed on this machine |
| `visit` | after `--visit` only: what the visit loaded; see "Visiting Pages" |

### A Server That Crashed

A panic in a page, an rpc, a socket or a job is caught, and the server
answers the next request. Two failures are not panics, and end the process:

```text
Server: CRASHED: thread 'tokio-rt-worker' (73184) has overflowed its stack
```

- **`has overflowed its stack`**: a function called itself too many times. In
  a request that is nearly always a recursive function that follows what the
  browser sent: a parser of nested brackets, a tree or a graph walk, a chain
  of `parent_id` rows that comes back to itself. Refuse the input by length or
  depth before the function runs (validation.md "Input a Function Recurses
  On"). A larger stack only moves the length that crashes it.
- **`memory allocation of … bytes failed`**: a size the browser chose reached
  `Vec::with_capacity`, `repeat` or a loop that collects. Check it first.

Nothing is logged about the request itself. The last lines of
`.rahti/dev.log` say what was being used, and the request that crashed the
server crashes it again, so repeat it in a test. `cargo rahti restart` prints
the crash once more before it starts the next server, whose log replaces the
last one's.

### What the Verdict Covers

A page that nobody opened reports nothing, so `ok` is a statement about the
pages that loaded and about no other. The report says which those are:

- `browser.routes` lists each route that loaded under this boot. The
  injected client records every full page load and every client navigation
  to a new path;
- `browser.coverage` counts the application's pages (`pages`), those a load
  reached (`loaded`), and lists the rest as `untested`, each by its route
  pattern (`/customers/{id}` is loaded once any customer page is). A load
  counts for the page the router serves its path with, the most specific
  pattern it fits: `/editor` loaded is the page `/editor`, not `/{locale}`.
  A path that is no page now and reported nothing, such as a route since
  deleted, is not listed in `browser.routes`. The same
  list is `note[untested]`, and the `Result: ok, for the …` line carries the
  two counts;
- `browser.coverage.redirected` lists each page route that was asked for
  under this boot and answered every time with a redirect, as
  `{route, to}`. Such a route is not `untested`: no load of it can ever be
  recorded, so `note[redirected]` says where it went instead. A private page
  asked for without a session is listed the same way, which is why the note
  names the destination: sign in and load it;
- `browser.coverage.answeredEarly` lists each page route whose URL application
  middleware answered without running the page, as `{route, path, status}`.
  What a browser shows there is the middleware's answer, so it is neither
  loaded nor `untested`, and `note[answered-early]` names it. A load that
  reaches the page takes it off the list.

When no page was loaded at all the verdict says so in words,
`Result: ok for the server; none of the 17 page route(s) was loaded under
this boot, so no page is verified`. The exit code is still `0`: nothing
failed, and nothing about a page is known.

Load every route a change can reach before reading `ok` as "it works".

No browser loads an API route, so the page counts never include one. The
`API:` lines say which endpoints, each a method of a `route.rs`, answered a
request under this boot, from any client:

```text
API: 1 of 3 endpoint(s) called under this boot
  GET /items requests=4 last=200 5xx=0
  not called: POST /items, DELETE /items/{id}
```

In `--json` they are `api`: `endpoints` and `called` count them, `uncalled`
lists the rest as `METHOD /pattern`, and each entry of `calls` has `route`,
`method`, `requests`, `serverErrors`, `lastStatus` and `lastMs`. The counts
are evidence and change no verdict: a call that answered `404` was a call, so
read `lastStatus`, and check the body with a request of your own or a test.
`--visit` calls none of them, because a request can change data.

An error does not go away because the page was not opened again:

- under the boot that recorded it, a browser error stays counted until the
  server restarts. Fix the cause, run `cargo rahti restart`, and load the
  route again;
- across a restart, the new server carries each route's errors forward. The
  route is listed under `browser.unresolved` and fails `status` as
  `unresolved` until it loads under the new boot; from then on only what
  that load reports counts. An open tab reloads by itself when the server
  restarts, which is such a load;
- a template edit applied to the running server without replacing it counts
  as a restart does for the routes it reaches: the pages a template of the
  edited file has rendered for under this boot. Their loads made before the
  edit are not listed, and one that had reported an error is `unresolved`
  until it loads again; every other route keeps what it proved. An edit to a
  component reaches each route that rendered it, an edit to a layout each
  route under it, and an edit to a file no request has rendered, such as a
  `loading.rs`, reaches every route. A page that is open reloads by itself
  when the edit is applied, which is such a load;
- a route whose page file was deleted is dropped, because nothing can load
  it again. Delete a reproduction page, or fix it and load it; leaving it
  unopened does not pass.

### How Problems Are Listed

`status` lists one entry per distinct problem, errors before warnings:

```text
Browser: 2 route(s) loaded, 10 error(s), 1 warning(s)
  /teams loads=3 errors=9 warnings=1
  /teams/7 loads=1 errors=1 warnings=0
  error ×10 on /teams, /teams/7: [PP-ERROR] Template Expression Failed: "team.name" TypeError: Cannot read properties of undefined (reading 'name')
      at src/app/teams/page.rs:42
      at team.name (/_rahti/client.js:373:6)
  warn on /teams: slow render
```

Records that differ only in a number are one problem: `probe 0 failed`,
`probe 1 failed` and `probe 2 failed` are listed once, `×3`, with the last
message. `browser.unresolved` is listed the same way, each entry of a
route's `problems` with its `count`.

A place the report is not sure of is said as one. When the failing source is
written in several places and nothing says which ran, the line reads
`at one of: a.rs:12, b.rs:40`, in file and line order; places left out of
the list are counted, `and 3 more`. A report that names a block and no code,
as one about a list's keys does, reads `in the block at a.rs:9`: the line
that block's script starts on. A failure inside a script function names the
line that threw, and `called from` names the binding or handler that called
it:

```text
  error on /lab: [PP-ERROR] Handler failed: save() TypeError: …
      at src/app/lab/page.rs:271
     called from src/app/lab/page.rs:157
```

In `--json` each entry of `browser.problems` has:

- `level`, and `message`: what the record said ahead of its stack;
- `count`: how many records said it, and `routes`: where;
- `components`: the components that reported it, each by its key: a
  route file's path (`src/app/teams/page.rs`) or a client component's
  `file#Function` (`src/components/card.rs#Card`). One failure reported by
  several components is one problem quoting the latest message; these name
  each, and `status` prints them as `reported by …` when there are more
  than one;
- `at`: the `file.rs:line` places the failing code was written (see "Where
  the Failing Code Was Written"), and `expression`, its source;
- `atAmbiguous`: `true` when there is more than one place and nothing says
  which ran; `atOthers`: how many more places there are;
- `blockAt`: for a problem with no `at`, the `file.rs:line` the component
  the runtime named starts writing client code on: its `<script>`, or
  without one its first binding. A report of duplicate keys has an `at` instead:
  the `key={…}` the block's rows are written with;
- `calledFrom` lists where a binding or handler called the script line
  named by `at`. For a component that was not rendered, compiled templates
  can supply `file.rs:line:column` locations. In that case `at` names the
  reported binding or, when no expression is reported, the nested tag.
  `calledFrom` lists matching component calls from the inner tag out to
  its parent's caller. Repeated calls can give several candidates. Rebuild
  after a template patch to refresh the columns.
- `frames`: the first stack frames that are the application's, without the
  minified runtime's;
- `lastAtMs`: when it was last recorded.

`browser.errors` and `browser.warnings` count records, and the `count`s of
the listed entries add up to them. The list holds the twenty most recent
distinct errors and the twenty most recent distinct warnings;
`browser.omitted` counts the records of any older ones. The whole record of
each, stack included, is in `.rahti/dev.log`.

### A Hidden Page Runs No Animation Frames

A browser paints only a page that is shown. A background tab, a minimised
window, and a browser pane that is not on screen get no animation frames, so
nothing scheduled on one runs: a CSS or scripted animation, a library's draw
loop, layout a script measures on the next frame. PulsePoint still renders a
state change on such a page, on a timer in place of the frame, so its
bindings update; what the page looks like and what a frame-driven widget does
are not what a visitor sees. The console stays empty and `.rahti/dev.log`
records no error, because nothing threw.

Each page therefore says whether it was shown. A `load` record carries
`visibility`, the document's `visibilityState` at that moment, and a `frame`
record follows once an animation frame has run. `cargo rahti status`,
`status --json` give every loaded route its
`visibility` and `animationFrame`, and add `note[no-frame]` for the routes
whose last load has had no frame. `animationFrame: false` is the fact: the
page was not painted. `visibility` is only what the page said about itself,
and the note's `cause` repeats it:

- `cause: "hidden"`: the page said it was hidden. Show it, reload it, and
  test again;
- `cause: "left"`: the page said it was visible and was left within half a
  second of its load, before its first frame, which a `left` record says.
  Load it again and stay on it until it has rendered. A page left later
  than that with no frame was not being painted, and its cause is
  `visible`;
- `cause: "visible"`: the page said it was visible and still got no frame. A
  tab behind another tab says `visible` whenever its window or pane is on
  screen, and so does a covered or throttled window. Bring the page's own
  tab to the front of a window that is on screen, reload it, and test again.

Every cause has the same first remedy, `cargo rahti status --visit`, which
loads the routes again where they are painted; see "Visiting Pages".

Never read `visibility: visible` as "this page was tested": read
`animationFrame`. A route under the note earned its "0 errors" on a page
that was not being painted. The note names its `routes` and goes once a
frame has run. `cargo rahti check` repeats it under its `server` step. A
browser test fails on the same condition with the reason: see "A Hidden Page
Runs No Animation Frames" in `testing.md`.

### Content That Collapsed

A page can paint, throw nothing, and still hide a screenful: a section one
pixel tall keeps its text in the document, where a test or a page's text
finds it, and shows a person nothing. A moment after the first frame of each
load, the page's development client measures its elements and reports one that
cuts its overflow, is at most four pixels tall, and holds at least forty
pixels of content. `note[collapsed]` lists them, and `elements` in `--json`
gives each its `route`, `element` (the tag, id and classes, to search the
source for), `height`, `contentHeight`, `count`, `cause` and the `viewport`
it was measured at.

`cause: "flex-shrink"` is the common one. A child of a flex column that hides
its overflow has no minimum height there, so a column with less room than its
children need shrinks it to nothing:

```html
<div class="flex h-screen flex-col overflow-y-auto">
    <section class="shrink-0 overflow-hidden rounded border">"…"</section>
</div>
```

`shrink-0` keeps the child at its own height and the column scrolls. A pane
that scrolls and needs no flex layout of its own can be a plain block instead.

An element the page closes on purpose is not listed when it says so: with
`hidden`, `inert`, `aria-hidden="true"` or `data-state="closed"`, or with a
`height`, `max-height` or `0fr` grid row of zero, on itself or around it. Nor
is one that is out of the flow, as text for a screen reader is. The note
fails nothing, and goes when the route loads without the element. It covers
the state a page loads in, at the size it was loaded: load it with
`--viewport 390x844` for a phone. Only a Chromium browser measures.

### Component Tags in a Layout

A client component's tag is an element with a box, so in a flex or grid
container the tag is the item and the component's root is not. Nothing throws
and the page paints; a pane does not scroll, or a card does not span.
`note[component-box]` lists each tag where that shows on a painted page, and
`elements` in `--json` gives each its `route`, `tag`, `container`, `element`,
`cause`, `count` and `viewport`:

- `cause: "grew"`: `element` is a scroller inside the tag that is taller than
  the container (`height`, `containerHeight`), so it never scrolls. A list
  that draws only the rows in view draws every row.
- `cause: "property"`: `element` is the root, and its `property`
  (`flex-grow`, `grid-column` or `grid-row`) does nothing. `flex-grow` is
  listed only when the container has room left over.

`next` is the rule to write. For a component it is
`x-side-bar { display: contents; }` in the application's stylesheet. For a
`pulse-route-…` tag, which holds a layout or a page, it is a change to the
element around it. Both are explained in "A Component's Tag Has a Box" in
`rendering-and-components.md`. The note fails nothing, and goes when the
route loads without it.

### Text That Cannot Be Read

The scaffold's `globals.css` follows the reader's system: `--background` and
`--foreground` change under `prefers-color-scheme: dark`, and `body` uses
both. An element that sets a background of its own and no text colour keeps
the inherited one, so `bg-white` holds near-white text for every reader whose
system is dark. Nothing throws, and the page looks right in the other scheme.
Write both colours together:

```html
<article class="bg-white text-gray-900">"…"</article>
<article class="border bg-background text-foreground">"…"</article>
<article class="bg-white text-gray-900 dark:bg-gray-900 dark:text-gray-50">"…"</article>
```

The first is the same in both schemes and the others follow the reader. An
application with one look for everyone removes the
`@media (prefers-color-scheme: dark)` block, and then writes no `dark:` class.
When that look is dark, `:root` says `color-scheme: dark` outside any block.

**`color-scheme: dark` in that block is for what the stylesheet does not
colour.** The browser draws checkboxes, scrollbars, and in plain CSS links and
form fields, for a light page until the line is there: a plain link is then dark
blue on near-black, 2.1 to 1. Keep it beside the dark `--background`. A part of
the page that stays light, such as the first `<article>` above, takes
Tailwind's `scheme-light`, or `color-scheme: light` in plain CSS.

**A colour class that changes nothing is beaten by a rule outside every
layer.** Tailwind's classes are in one, and CSS gives any rule outside a layer
the last word, however plain its selector. `body { background: … }` written
bare in `globals.css` makes `<body class="bg-slate-950 text-slate-100">` a
white page for a reader whose system is light, and every `text-white` on it
disappears. The scaffold's `body` rule is in a layer, and a rule you add for an element goes there too:

```css
@layer base {
  body { background: var(--background); color: var(--foreground); }
  a { color: var(--accent); }
}
```

A moment after the first frame of each load, the development client compares
each text's colour with the one behind it. `note[unreadable]` lists text whose
contrast is under 1.3 to 1, and `elements` in `--json` gives each its `route`,
`element`, `surface` (the element that paints the colour behind it), `color`,
`background`, `ratio`, `scheme`, `count` and `viewport`.
`cargo rahti status --visit` shows each page in both schemes, and a page you
open yourself is measured in the scheme your browser uses.

It is not a contrast audit: accessible text needs 4.5 to 1. Text over an image,
a gradient or another element is not measured, and neither is a disabled
control or a state the page does not load in. The note fails nothing, and goes
when the route loads without it. Only a page that was painted is measured.

### Visiting Pages

`cargo rahti status --visit` loads pages in a headless Chrome, Chromium or
Edge before it reports. That browser is already installed, and its page is
shown, so every load is painted. With no paths it opens every page route
under `note[untested]` and every route under `note[no-frame]`. An untested
route with a parameter, `/teams/{id}`, has no URL to open; the visit names
it, and you open it by naming a real path: `cargo rahti status --visit /teams/7`.
A root `{locale}` or `{lang}` segment needs none: such a page is opened in
the configured default locale, `/{locale}/about` as `/en/about`.
Given paths, it opens those and nothing else.

```text
Visit: opened 5 page(s) in a headless browser
  /: painted
  /reports: painted, and reported 1 error(s), listed below
  /admin: redirected to /signin?next=%2Fadmin, so this page was not loaded
  /editor: loaded, but no animation frame ran
  /replay: answered HTTP 200 by application middleware, so this page was not loaded
  not opened, a URL is needed: /teams/{id}; name a real one, as `cargo rahti status --visit /teams/<id>`
Server: running at http://127.0.0.1:3000 …
```

Each page is loaded, given an animation frame, and left open for a moment so
that what it does at once runs: its effects and its first calls to the
server. The pages record their loads, frames and errors in `.rahti/dev.log`
as any browser's do, and the report printed after the visit is `status` read
again. The visit adds one failure of its own, `visit`, when it reached nothing
it was sent to: a path named on the command line that redirected or failed to
load, or, without paths, every page it opened. It adds the same failure when
a path named on the command line answered with a 4xx, and when any page it
visited answered with a 5xx. A page never loaded, or an error page in its
place, verifies nothing, so such a visit ends `Result: FAILED` and exits `1`.
For a 401 or a 403, sign in with a seeded test account that may open the
page. To test that a page refuses somebody, write a router test. Without paths, an
entry page that redirects to a page that painted, as `/` does to `/en`, counts
as reached; one that redirects to the sign-in page does not.
A page is `painted` whether or not it then reported an error; the line says
how many it reported, and the report below lists them. A page that sent the
browser elsewhere is `redirected`, with the path it landed on, and one that
answered with an error status, a 404 page or an error boundary, is
`status` with that `status`: either way the page asked for was not
rendered. One that application middleware answered itself is
`answered-early`, with the `status` it gave. `--json` carries the visit as `visit`: `pages`,
each with its `path`, an `outcome` of `painted`, `no-frame`, `redirected`
with `to` and, when the page it landed on painted, `landed`, `status` or
`answered-early` with `status`, or `failed` with a `reason`, and its route's `errors` and `warnings`; `needsUrl`; and `signedIn`, each step's `path` and `rpc`.

For a private page without a current frame, read `note[private-visit]`.
Its `routes` are patterns. Choose a safe concrete URL. The note offers
both local session methods and `signInCandidates` with source locations
and payload types. Check the contract against the test fixture. A name
match cannot establish that an RPC starts a session. The tool never chooses
a registration call, supplies values or runs the suggested command itself.

A successful sign-in step alone cannot establish private page coverage.
Check `visit.pages[].authenticatedPaint` in the same `status --visit --json`
result. It is true only for a painted private page after explicit sign-in
or session handoff, with a direct 2xx navigation to the requested location
and a current policy on the same server boot. A redirect, a public page or
missing navigation evidence leaves it absent. Review any browser errors
separately. A later status report tracks frame coverage without retaining
the authentication method or a session.

The visit starts with no session, so a private page answers with a redirect
to the sign-in page. There are two ways to reach private pages on a local
development server:

1. **Test account (`--sign-in`)**: `--sign-in <path> <rpc> '<json>'` opens
   `<path>`, the page whose `#[rpc]` signs in, and calls that rpc with the
   JSON object's values, through the application's own sign-in. Repeat it for
   a sign-in of several steps; each runs in order before any page is opened.

   ```text
   cargo rahti status --visit /admin /teams/7 --sign-in /signin sign_in '{"login":"ada"}'
   ```

   The values are a seeded test account's, never a real person's password: a
   command line is kept in shell history and in an agent's transcript. They are
   sent only to a server on this machine, `127.0.0.1`, `[::1]`, `localhost` or a
   name under `.localhost`,
   and `--sign-in` is refused for any other; they are never printed, logged or
   written to the report, which records only the path and the rpc. The session
   lives in the visit's own browser profile and is removed with it. A sign-in
   that fails stops the visit before any page is opened, naming the rpc and the
   status it answered. For 401 check that this server has the intended
   seeded fixture. For 400 or 422 check the required RPC parameters.
   Use the approval flow below when test credentials are unavailable.

2. **Browser session handoff (`--browser-session`)**: when no seeded test
   account fits — OAuth, passkeys, 2FA, or a developer already signed in in
   their own browser — pass `--browser-session` (local servers only, mutually
   exclusive with `--sign-in`).

   ```text
   cargo rahti status --visit /chat --browser-session --screenshot
   ```

   If no browser session grant is active yet, the development server broadcasts
   an approval prompt with a verification code to every open dev tab and prints
   a fallback approval URL (`/__rahti/dev/session/approve/<id>`). When the
   developer clicks **Share session**, the server verifies the browser's
   `HttpOnly` session cookie directly and holds it in server memory only for up
   to 15 minutes (or until revoked or the server restarts). The cookie value is
   never returned to the CLI, printed, or written to `.rahti/dev.log`. Each
   visit mints a single-use, 30-second localhost redeem token that the headless
   browser exchanges for the `HttpOnly` cookie before opening the requested
   paths.

   Use `--wait <seconds>` (0..=300, default 60) to control how long the command
   waits for approval; `--wait 0` triggers the browser prompt and returns the
   code and approval URL immediately so an agent can ask the user to approve
   and re-run. Subsequent visits reuse the active grant across template
   hot-patches without re-prompting. Revoke access at any time from the browser
   badge or with `cargo rahti status --revoke-session`.

### Visual Verification (`--screenshot`)

Pass `--screenshot` with `--visit` to capture a PNG of each painted page under
`.rahti/screenshots/` (gitignored with `/.rahti`), and optionally `--full-page`
for the full scrollable height or `--viewport <WxH>` (default `1280x800`, e.g.
`--viewport 390x844` for mobile):

```text
cargo rahti status --visit /chat --browser-session --screenshot --viewport 1280x800
```

To refuse CLI capture, put `data-rahti-no-screenshot="true"` on a stable
element of a sensitive page. The attribute's presence blocks the entire PNG,
including full-page capture, and returns an error. A normal visit still
checks paint. The CLI checks the top document and open shadow roots just
before capture. Mark the outer host of an iframe or closed shadow root.
This check cannot protect against content changing during capture, other
capture tools or previously saved images. Use test data and keep PNGs local.

Screenshots are captured **only** when the requested path paints without
redirecting or returning an error status. A redirected private page records no
screenshot and exits `1`, so an agent cannot mistake a sign-in page for the
protected route it edited. In `--json`, each painted page carries its path in
`visit.pages[].screenshot`.

A typical loop for visually iterating on a protected layout:

1. Edit the layout and run `cargo rahti restart` (template edits hot-patch the
   running server and preserve an active browser session grant).
2. Run `cargo rahti status --visit /chat --screenshot`. If `/chat` redirects to
   sign-in, `status` exits `1`, captures no screenshot, and reports that access
   is needed.
3. Run `cargo rahti status --visit /chat --browser-session --screenshot` (or
   `--wait 0` to prompt asynchronously). The user clicks **Share session** in
   their browser — no credentials are pasted into chat.
4. Inspect `.rahti/screenshots/chat.png` to confirm the rendered layout, iterate
   with subsequent `--browser-session --screenshot` runs while the grant is
   active, and run `cargo rahti status --revoke-session` when finished.

A visit proves that a page loads and paints with no error; it clicks nothing,
so behaviour behind an interaction is still a test or a browser of your own.
`RAHTI_BROWSER` names the browser executable when none is found.

### Script Type Errors

A type error in a script never reaches the browser as one, so it never
reaches `.rahti/dev.log`. `cargo rahti restart` therefore runs the TypeScript
compiler (`tsc -p jsconfig.json`) once the server is up and exits non-zero
when it reports an error; the server still runs the new Rust code. Two kinds
of script are checked:

- every `<script>` of a template, written to `.rahti/check/` as the function
  the runtime runs it as, and reported on the **Rust file, line and column**
  it was written at (see "Typed Scripts" in `pulsepoint.md`).
  `.rahti/check/_globals.js` beside them declares the names the project's
  scripts publish on the window;
- a module under `public/js/` that starts with `// @ts-check`.

`cargo rahti status` and `cargo rahti check` check the scripts every time
they run, and run the compiler only when what it would read differs from the
last pass. A recorded result is `stale` when a Rust file, a script,
`jsconfig.json` or `.rahti/contracts.d.ts` changed after it, or when another
version of the tool recorded it. A fixed module needs no restart; a fixed
template does, like any Rust edit.
Each error is listed as `file:line:column TScode message` under `Scripts:`:

```text
Scripts: 1 type error(s)
  src/app/domains/page.rs:212:34 TS2339 Property 'nmae' does not exist on type 'Domain'.
```

The result is kept in `.rahti/script-check.json`, which MCP `server_status`
and `validate_manifest` read without running anything. In
`cargo rahti status --json` it is the `scripts` object, so the fields below
are `scripts.status`, `scripts.serverValues.open` and so on; none of them is
at the top level of the report. An error found in a
template carries `checked`, the file under `.rahti/check/` the compiler read;
`templateScripts` counts the scripts that were written, and `serverValues`
counts their `@{…}` values as `typed` or `open`: an open one is `any` to the
check, so nothing made from it was checked (see "Typed server values" in
`pulsepoint.md`). `serverValues.openValues` lists each open value: `file`,
`line` and `column` of its `@{…}`, the `expression`, the `name` it reads and
the `boundLine` that name is bound on (each `null` when there is none), and
the `reason` it is open, which says what to write. A result with open values
prints both counts under `Scripts:` and one line per open value:

```text
Scripts: type-check clean
  31 template script(s); server values: 7 typed, 1 open (unchecked):
    src/app/news/page.rs:40:30 @{rows} is open: `rows` is bound on line 12 from a method call, which states no type: write `let rows: Type = …;`
```

`cargo rahti check` reports each as `note[server-value-open]`; a note never
changes an exit code. `markupBindings` counts the bindings and handlers checked with
their scripts; an error in one names the Rust line and column of the
binding. `componentProps` counts the client components whose props are typed
from their Rust parameters and the tag props checked against them (see "Typed
props" in `pulsepoint.md`). A `jsconfig.json`
whose `include` lacks `.rahti/check/*.js` leaves every template unchecked,
and the check fails saying so rather than passing.
The check's `status` is `passed`, `failed`, `skipped` (no `jsconfig.json`, so
the project asked for no check), or `unchecked` (no check has been recorded
yet, so nothing is known); only `failed` fails a command, and only `passed`
says the scripts are clean. Every error is listed, so one run shows all there is to fix.

The compiler is the project's `node_modules/.bin/tsc`, otherwise a `tsc` on
`PATH`; Rahti never downloads it. Without one the check **fails**, with one
error on `jsconfig.json` saying how to install it
(`npm install --global typescript`): scripts nothing looked at are not
scripts that passed. It is tried again on the next `cargo rahti status`.

## What Is Captured

The injected development client starts before deferred module scripts,
including `public/js/main.js`, execute. It captures:

- `console.warn(...)` and `console.error(...)` a page's code calls; a call
  typed into the browser's own console is the developer's and is not
  recorded;
- uncaught JavaScript exceptions;
- unhandled Promise rejections;
- script, stylesheet, image, and other resource load failures.

Rahti also records framework-handled backend failures:

- fallible page responses and handler panics;
- failed and panicking RPCs;
- JSON RPC argument contract failures, with stable diagnostic codes and no input values;
- upload spooling failures and invalid upload-limit configuration;
- RPC stream serialization failures;
- CSRF random-source failures;
- socket refusals and failures, session and session-store failures,
  authorization policies that failed closed, page-cache failures, and
  background job and schedule failures.

Arbitrary application `println!`, `eprintln!`, or third-party Rust logging is
not intercepted. Those remain terminal output. Production request records,
correlation ids, health probes, process metrics, and application events use the
separate contract in `production-observability.md`.

## Browser Record

Example:

```json
{"kind":"browser","receivedAtMs":1785300000000,"boot":"...","level":"error","message":"[PP-ERROR] Handler failed: save() ...","stack":"Error: console.error\n ...","url":"http://127.0.0.1:3000/dashboard","component":"src/app/dashboard/page.rs","expression":"save()","at":["src/app/dashboard/page.rs:31"],"file":"src/app/dashboard/page.rs","timestamp":"2026-07-29T12:00:00.000Z"}
```

Fields:

- `kind`: `browser`;
- `receivedAtMs`: server receipt time;
- `boot`: development server process identifier;
- `level`: `warn`, `error`, `uncaught`, `unhandledrejection`,
  `resource-error`, or `load` — one `load` record per full page load, message
  `page loaded`, and one per client navigation to a new path, message
  `page navigated`, each evidence for `cargo rahti status` and not a
  problem. A navigation proves the route rendered through the client
  runtime; a full page load is still what proves its server render and
  mount from nothing.
  `frame` follows a `load` once an animation frame has run on that page,
  message `animation frame ran`: evidence that the page was being painted,
  and absent for a page that stayed hidden; `left` is written instead when
  the page is left before that frame, with `afterMs`, how long after its
  load;
  `collapsed` names an element closed over its own content, with `element`,
  `height`, `contentHeight`, `count`, `cause` and `viewport` (see "Content
  That Collapsed");
  `component-box` names a component's or a route's tag laid out in place of
  its root, with `tag`, `container`, `element`, `cause`, `property`,
  `height`, `containerHeight`, `count` and `viewport` (see "Component Tags in
  a Layout");
  `unreadable` names text in almost the colour behind it, with `element`,
  `surface`, `color`, `background`, `ratio`, `scheme`, `count` and `viewport`
  (see "Text That Cannot Be Read");
  `native` is a call a page made through the simulated native bridge
  (`?rahti-native=android`, see `native-packaging.md`): its message is the
  command and its payload. `cargo rahti status` lists
  those calls under `native` and count none of them as a problem;
- `message`: safely serialized console arguments or error reason;
- `stack`: browser stack when available;
- `url`: document URL;
- `visibility`: on a `load` record, the document's `visibilityState` when it
  was written, `visible` or `hidden`;
- `source`, `line`, `column`: the browser-reported source location, present
  on an `uncaught` record; a `resource-error` carries `source` alone, and a
  console record (`warn`, `error`) carries none of them;
- `component`: the component the runtime named for the failure, when its
  report carries one, by its key: a route file's path
  (`src/app/dashboard/page.rs`) or a client component's `file#Function`
  (`src/components/card.rs#Card`). A runtime message names a client
  component by its tag followed by that key, `<x-card>
  (src/components/card.rs#Card)`, and the record's `component` is read from
  the message when the report carries no field of its own. `block` is the
  same key when the runtime reported it apart;
- `focused`: the tag of the client component that held the focused element
  when the record was captured, `<x-card>`, absent when nothing inside one
  had focus. It says where the user was, not where the failure is;
- `expression`: the source of the binding or handler that failed, as it is
  written in the template, when the record says which;
- `at`: the places that code was written, each `file.rs:line`, at most five,
  in file and line order, with `atOthers` counting the rest, and
  `atAmbiguous: true` when there is more than one;
- `blockAt`: on a record with a `component` and no `at`, the `file.rs:line`
  that component starts writing client code on: its `<script>`, or without
  one its first binding. `Duplicate key values detected` names no code, and
  its `at` is each `key={…}` that component writes, with `atAmbiguous` when
  it has more than one list;
- `calledFrom`: the places of the binding or handler that called into the
  script line `at` names;
- `file`: an application file (`src/app/page.rs`): the file of the `at`
  places when they share one, otherwise the file of `component`'s key (the
  part before `#`), otherwise the file of a `/_rahti/client.js` frame. A record whose places are in several files
  names no file;
- `timestamp`: browser capture time.

### Where the Failing Code Was Written

`html!` records the Rust file and line of every binding, handler and script
it compiles, in a development build only. A browser record that identifies
its code is given `at` from that record, by the first of these that it has:

1. a stack frame in the client registry, `…/_rahti/client.js:373:6`. Every
   binding and handler is a function there, so a failure inside one names
   it, and a frame inside a `<script>` names the line of the script it is
   on: a runtime error thrown in a client component's script is reported at
   that component's `file.rs:line`;
2. the `expression` the runtime reported;
3. the source the runtime quotes in its message, as in
   `[PP-ERROR] Template Expression Failed: "team.name" …`.

```json
{"kind":"browser","level":"error","message":"[PP-ERROR] Template Expression Failed: \"team.name\" TypeError: …","expression":"team.name","at":["src/app/teams/page.rs:42"],"file":"src/app/teams/page.rs","url":"http://127.0.0.1:3000/teams","component":"src/app/teams/page.rs"}
```

Open `at` first. The same source written in several templates
(`{open}`, `{item.name}`) has several places, and one of them ran. They are
narrowed by each of these that leaves any:

1. the component the runtime named for the failure, which `html!` recorded
   with each place, so two components of one file that wrote the same
   source are told apart. Code runs in the scope of the file that wrote it:
   a binding in children between a component's tags is its writer's;
2. when no place is that component's, the code was written in one file and
   placed by another, as the markup of a server component and a template
   built in a `let` are: both land in their writer's template. Then the
   files of the route the page was on — its `page.rs` and the layouts around
   it — answer, then the file of the component's key;
3. when places are that component's, the files it is written in, then the
   route's.

A template edit `cargo rahti restart` or `cargo rahti dev` applied without a
build places code on the edited file's lines, as it reads now.

Places that are still more than one are all listed with `atAmbiguous`,
whether they are in one file or several; never read the first as the
answer. A frame inside a script
gives the line that threw as `at`, and the binding or handler that called
the script as `calledFrom`. A script's place is its
`<script>` line plus the frame's line inside the script, which is exact for
a script whose `@{…}` values each sit on one line.

A record has no `at` when nothing identifies its code: a `console.error` the
application wrote itself, a failure inside a library, or a runtime message
about something other than one binding. Read its `stack`: a frame in
`/_rahti/client.js` gives the registry line, which the server maps to the
Rust line. The PulsePoint bundle
ships minified and without a source map, so a frame inside it gives a
bundle line and column and nothing more readable.

## Carried Record

When a server starts it truncates the log, and first reads what the last
session left: each route that reported an error keeps up to five of those
records, rewritten as `carried`, at the top of the new log.

```json
{"kind":"carried","boot":"...","fromBoot":"...","route":"/teams","level":"error","message":"[PP-ERROR] Template Expression Failed: …","at":["src/app/teams/page.rs:42"],"url":"http://127.0.0.1:3000/teams"}
```

`boot` is the server that carried it, `fromBoot` the one that recorded it,
and `route` the path it happened on; the console's own `stack` is left out.
The same error recorded several times is carried once, with `count` and the
words of its latest record: records are one error when they share a level, a
place, and a message that differs only in its stack or in a number it
quotes.
A route that loaded under the earlier boot and reported nothing is not
carried, a route that is carried and still not loaded is carried again, and
a route that is no longer a page is dropped. `status` reports carried routes
as `browser.unresolved`; see "What the Verdict Covers".

## Redirect Record

A `GET` the server answers with a redirect, a 3xx that names a `Location`,
is written once per pair of path and destination, whether or not production
observability is on, so that `status` can tell a route that only redirects from
one nobody opened:

```json
{"kind":"redirect","boot":"...","url":"/signin","to":"/dashboard"}
```

See `browser.coverage.redirected` under "What the Verdict Covers".

## Server Record

Example:

```json
{"kind":"server","receivedAtMs":1785300000000,"boot":"...","level":"warn","target":"rpc","message":"rahti: 422 Unprocessable Entity — Text is required."}
```

`target` identifies the framework subsystem, such as `page`, `page-panic`,
`rpc`, `rpc-contract`, `rpc-panic`, `rpc-upload`, `rpc-stream`, `socket`, `upload-config`,
`csrf`, `auth`, `authorization`, `page-cache`, `jobs`, or `schedule`. An expected refusal — any 4xx an rpc or socket
returns on purpose — is `warn`; `error` is reserved for failures.

## Session Record

The first line of the file is the session header the server writes when it
truncates the log:

```json
{"kind":"session","receivedAtMs":1785300000000,"boot":"...","message":"Rahti development diagnostics started"}
```

A server that is listening adds one record under it:

```json
{"kind":"listening","receivedAtMs":1785300000100,"boot":"..."}
```

A test suite that drives the router while no development server is running
writes this file too, and never listens as the project's server. The next
server carries errors only out of a session that has a `listening` record,
so an error a test caused on purpose does not become an `unresolved` route,
and a page a test loaded does not answer for one. What such a session had
inherited as `carried` is carried on.

## Limits and Failure Behavior

- one browser request is limited to 128 KiB;
- a batch is limited to 50 entries, and entries past the fiftieth are
  dropped without a record; a request over the size limit is refused whole;
- individual accepted string fields are limited to 16 KiB;
- the client serializes circular values and truncates large console arguments;
- diagnostic delivery failures are silent to prevent recursive
  “logging failed” warnings;
- the endpoint and injected client exist only when Rahti development mode is
  enabled.

The bridge is diagnostic, not durable telemetry. A browser closing during a
network failure can lose its final batch.

## AI Debugging Workflow

| Start with | Open first | Verify |
| --- | --- | --- |
| A compiler refusal | `cargo rahti explain RAHTI_FOR_OFF_TEMPLATE` with the reported code | Compare the wrong and right forms, then run `cargo rahti check`. |
| A browser error or warning | `cargo rahti docs PP-ERROR` or `cargo rahti docs PP-WARN` | Open the reported owner and line. Repeat the interaction under this boot. |
| A status note | `cargo rahti docs no-frame` or the reported code | Check the affected route again. A clean exit alone does not prove it painted. |
| Slow requests or repeated reads | `cargo rahti docs route-regression` or `cargo rahti docs db-n-plus-one` | Repeat comparable requests and check the measured samples. |
| HTTP failure | `cargo rahti docs 403`, `cargo rahti docs 429` or the relevant status | Check the actual handler and response. Confirm the cause before changing policy. |

For a browser failure, keep its source location before restarting.

1. Apply the edit with `cargo rahti restart`.
2. Reproduce the frontend behavior in a browser whose page is shown, then
   run `cargo rahti status`: a `note[no-frame]` naming the route means the
   reproduction ran on a page that was not being painted. To load the
   affected pages without a browser of your own, run
   `cargo rahti status --visit` (see "Visiting Pages").
3. Read the problems `status` lists: each distinct error once, with its
   count, its routes and the `file.rs:line` it was written at. Open that
   line.
4. For a problem with no `at`, read its whole record in `.rahti/dev.log`:
   `stack` first, then `component`, the key of the component the code ran
   in, and `source`/line/column on an `uncaught` record. `blockAt` is where
   the component it names starts.
5. A message from the runtime itself names the condition it detected and the
   component it detected it in, as `<x-card>
   (src/components/card.rs#Card)`: open the file before the `#` and read
   the message against that component's markup and script.
6. Fix the smallest owning component, run `cargo rahti restart`, and load the
   route again in a page that is shown.
7. Run `cargo rahti status`: the route is listed as loaded under the new
   boot with no error, and it is no longer under `unresolved`.

A `carried` record says a route failed under an earlier server and has not
been loaded since. It does not say the current code still fails: load the
route to find out. The `boot` field identifies the server that wrote each
record.
