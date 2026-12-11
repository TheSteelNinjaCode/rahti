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

An agent cannot see a tab or a terminal, so a dev server describes itself:

```bash
cargo rahti status
```

It reports whether the server is running, whether source files changed since it
booted, which routes really loaded under this boot with their browser errors
and warnings, how background jobs are doing, and whether the scripts in
templates and in `public/js/` type-check. It then lists its notes, gives its
verdict as `Result: ok, for the 3 of 17 page route(s) loaded under this boot`
or `Result: FAILED: …`, and says what to do next.
`--json` prints the same report as JSON, and MCP `server_status` and
`browser_status` return it too. An `MCP:` line names each command `.mcp.json`
starts that is not on `PATH`, and a `Build output:` line gives the size of
cargo's build directories as the last restart or `cargo rahti clean` measured
them; see "Build output" in `configuration-and-tooling.md`.

A source file is one under `src/`, `Cargo.toml`, `rahti.config.json`, `.env`
or `build.rs`. The test suite, `src/tests/` and `src/tests.rs`, is compiled
into no server, so an edit there leaves the server current.

### What `status` Exits With

`cargo rahti status` exits `0` exactly when nothing failed, and `1`
otherwise. The report's `ok` is the same verdict, and `failures` lists why it
is false, each with a `code` and a `message`:

| `code` | What failed |
| --- | --- |
| `not-running` | No development server answers for this project. |
| `build` | The source does not compile. `build.output` is what the compiler said, as `cargo rahti restart` or `cargo rahti dev` last reported it to the running server. |
| `stale` | A source file changed after the server booted, and the server does not run it as it reads now. A template edit `cargo rahti dev` applied without a build is not stale once it has compiled; `patchedFiles` lists those files. |
| `scripts` | The script type-check found an error. |
| `browser` | A page loaded under this boot reported an error: a `console.error`, an uncaught exception, a rejected promise, or a resource that failed to load. Every `[PP-ERROR]` the runtime logs is such a `console.error`: it logs one when the page shows something other than what was written (a ref that stayed `null`, a value it could not render, a dropped render). A `console.warn`, a `[PP-WARN]` included, is counted and fails nothing. An error Rahti found while it rendered a page under this boot counts the same, whether or not a browser loaded the page; see "Render Record". |
| `unresolved` | A route reported an error before the last restart and has not been loaded under this boot. |
| `jobs` | The durable job store failed. |

A note never changes the code. `notes` lists each one with a `code`, a
`message` and a `next` step, and the text report prints it as
`note[code] message` with `next:` on the line below:

```text
note[untested] 14 of 17 page route(s) were not loaded under this boot, so nothing is known about them: /account, /billing, …
    next: run `cargo rahti status --visit` to load them in a headless browser (a route with a parameter needs a path: `--visit /teams/7`), or load each route your change can reach and run `cargo rahti status` again
note[redirected] 2 page route(s) answered with a redirect and were never loaded: / → /dashboard, /signin → /dashboard
    next: nothing to load for a route that always redirects; when one should have rendered (a private page asked for without a session), sign in and load it
note[no-frame] no animation frame has run since the last load of 1 route(s), …; each page said it was hidden: /dashboard/sales
    next: run `cargo rahti status --visit` to load them where they are painted, or show the page, reload it, and test again
note[build-output] target/ is 11.8 GiB; 7.2 GiB is from replaced versions
    next: cargo rahti clean
```

Branch a script on the exit code or on `ok`, never on the words.

While `cargo rahti dev` is compiling a template edit it has just applied,
`status` waits for that to end, up to thirty seconds, before it answers.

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
  names the destination: sign in and load it.

When no page was loaded at all the verdict says so in words,
`Result: ok for the server; none of the 17 page route(s) was loaded under
this boot, so no page is verified`. The exit code is still `0`: nothing
failed, and nothing about a page is known.

Load every route a change can reach before reading `ok` as "it works".

An error does not go away because the page was not opened again:

- under the boot that recorded it, a browser error, or one found while a
  page was rendered, stays counted until the server restarts. Fix the cause, run `cargo rahti restart`, and load the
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
- `components`: the boundaries that reported it. One failure in several
  instances of a block, which the runtime numbers (`page_1_1`,
  `page_1_2`), is one problem quoting the latest message; these name each
  instance, and `status` prints them as `reported by …` when there are
  more than one;
- `at`: the `file.rs:line` places the failing code was written (see "Where
  the Failing Code Was Written"), and `expression`, its source;
- `atAmbiguous`: `true` when there is more than one place and nothing says
  which ran; `atOthers`: how many more places there are;
- `blockAt`: for a problem with no `at`, the `file.rs:line` the block the
  runtime named starts writing client code on: its `<script>`, or without
  one its first binding. A report of duplicate keys has an `at` instead:
  the `key={…}` the block's rows are written with;
- `calledFrom`: the places of the binding or handler that called into the
  script line `at` names;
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
`status --json` and MCP `browser_status` give every loaded route its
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

### Visiting Pages

`cargo rahti status --visit` loads pages in a headless Chrome, Chromium or
Edge before it reports. That browser is already installed, and its page is
shown, so every load is painted. With no paths it opens every page route
under `note[untested]` and every route under `note[no-frame]`. An untested
route with a parameter, `/teams/{id}`, has no URL to open; the visit names
it, and you open it by naming a real path: `cargo rahti status --visit /teams/7`.
Given paths, it opens those and nothing else.

```text
Visit: opened 4 page(s) in a headless browser
  /: painted
  /reports: painted, and reported 1 error(s), listed below
  /admin: redirected to /signin?next=%2Fadmin, so this page was not loaded
  /editor: loaded, but no animation frame ran
  not opened, a URL is needed: /teams/{id}; name a real one, as `cargo rahti status --visit /teams/<id>`
Server: running at http://127.0.0.1:3000 …
```

Each page is loaded, given an animation frame, and left open for a moment so
that what it does at once runs: its effects and its first calls to the
server. The pages record their loads, frames and errors in `.rahti/dev.log`
as any browser's do, and the report printed after the visit is `status` read
again. The visit adds one failure of its own, `visit`, when it reached nothing
it was sent to: a path named on the command line that redirected or failed to
load, or, without paths, every page it opened. A page never loaded verifies
nothing, so such a visit ends `Result: FAILED` and exits `1`.
A page is `painted` whether or not it then reported an error; the line says
how many it reported, and the report below lists them. A page that sent the
browser elsewhere is `redirected`, with the path it landed on, and one that
answered with an error status, a 404 page or an error boundary, is
`status` with that `status`: either way the page asked for was not
rendered. `--json` carries the visit as `visit`: `pages`,
each with its `path`, an `outcome` of `painted`, `no-frame`, `redirected`
with `to`, `status` with `status`, or `failed` with a `reason`, and its route's `errors` and
`warnings`; `needsUrl`; and `signedIn`, each step's `path` and `rpc`.

The visit starts with no session, so a private page answers with a redirect
to the sign-in page. `--sign-in <path> <rpc> '<json>'` signs it in first: it
opens `<path>`, the page whose `#[rpc]` signs in, and calls that rpc with the
JSON object's values, through the application's own sign-in. Repeat it for a
sign-in of several steps; each runs in order before any page is opened.

```text
cargo rahti status --visit /admin /teams/7 --sign-in /signin sign_in '{"login":"ada"}'
```

The values are a seeded test account's, never a real person's password: a
command line is kept in shell history and in an agent's transcript. They are
sent only to a server on this machine, `127.0.0.1`, `localhost` or `[::1]`,
and `--sign-in` is refused for any other; they are never printed, logged or
written to the report, which records only the path and the rpc. The session
lives in the visit's own browser profile and is removed with it. A sign-in
that fails stops the visit before any page is opened, naming the rpc and the
status it answered. A sign-in the rpc cannot finish, a second factor with a
code sent elsewhere, is done in a browser of your own: sign in there and load
the pages. A visit proves that a page loads and paints with no
error; it clicks nothing, so behaviour behind an interaction is still a test
or a browser of your own. `RAHTI_BROWSER` names the browser executable when
none is found.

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
    src/app/news/page.rs:40:30 @{Json(&rows)} is open: `rows` is bound on line 12 from a method call, which states no type: write `let rows: Type = …;`
```

`cargo rahti check` reports each as `note[server-value-open]`; a note never
changes an exit code. `markupBindings` counts the bindings and handlers checked with
their scripts; an error in one names the Rust line and column of the
binding. `componentProps` counts the components that declare a `Props` type
and the props checked against one (see "Typed props" in `pulsepoint.md`). A `jsconfig.json`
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

And it records what it finds wrong with a page while it renders it: a
binding of a template built on its own, rendered in a block whose `<script>`
does not declare the name it reads (`RAHTI_UNSCOPED_BINDING`). See "Render
Record".

Arbitrary application `println!`, `eprintln!`, or third-party Rust logging is
not intercepted. Those remain terminal output. Production request records,
correlation ids, health probes, process metrics, and application events use the
separate contract in `production-observability.md`.

## Browser Record

Example:

```json
{"kind":"browser","receivedAtMs":1785300000000,"boot":"...","level":"error","message":"[PP-ERROR] Handler failed: save() ...","stack":"Error: console.error\n ...","url":"http://127.0.0.1:3000/dashboard","component":"page_7db1cef0 (section)","expression":"save()","at":["src/app/dashboard/page.rs:31"],"file":"src/app/dashboard/page.rs","timestamp":"2026-07-29T12:00:00.000Z"}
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
  `native` is a call a page made through the simulated native bridge
  (`?rahti-native=android`, see `native-packaging.md`): its message is the
  command and its payload. `cargo rahti status` and MCP `browser_status` list
  those calls under `native` and count none of them as a problem;
- `message`: safely serialized console arguments or error reason;
- `stack`: browser stack when available;
- `url`: document URL;
- `visibility`: on a `load` record, the document's `visibilityState` when it
  was written, `visible` or `hidden`;
- `source`, `line`, `column`: the browser-reported source location, present
  on an `uncaught` record; a `resource-error` carries `source` alone, and a
  console record (`warn`, `error`) carries none of them;
- `component`: the boundary the runtime named for the failure, when its
  report carries one, and `block`: that boundary's id as the server wrote
  it, when the page gave it another. Children with a `<script>` of their
  own between a component's tags are a block of their own, written as the
  block that wrote them followed by `_c` and the line of the component tag
  (`page_1a2b3c4d_c42`);
- `focused`: the `pp-component` boundary that held the focused element when
  the record was captured, absent when nothing inside a boundary had focus.
  It says where the user was, not where the failure is;
- `expression`: the source of the binding or handler that failed, as it is
  written in the template, when the record says which;
- `at`: the places that code was written, each `file.rs:line`, at most five,
  in file and line order, with `atOthers` counting the rest, and
  `atAmbiguous: true` when there is more than one;
- `blockAt`: on a record with a `component` and no `at`, the `file.rs:line`
  that block starts writing client code on: its `<script>`, or without one
  its first binding. Children between a component's tags that carry their
  own `<script>` are a block of their own, so a page's report starts at the
  page's script and theirs at theirs. `Duplicate key values detected` names
  no code, and its `at` is each `key={…}` that block writes, with
  `atAmbiguous` when it has more than one list;
- `calledFrom`: the places of the binding or handler that called into the
  script line `at` names;
- `file`: an application file (`src/app/page.rs`): the file of the `at`
  places when they share one, otherwise the file of `component`, otherwise
  the file of a `/_rahti/client.js` frame. A record whose places are in several files
  names no file;
- `timestamp`: browser capture time.

### Where the Failing Code Was Written

`html!` records the Rust file and line of every binding, handler and script
it compiles, in a development build only. A browser record that identifies
its code is given `at` from that record, by the first of these that it has:

1. a stack frame in the client registry, `…/_rahti/client.js:373:6`. Every
   binding and handler is a function there, so a failure inside one names
   it, and a frame inside a component's `<script>` names the line of the
   script it is on;
2. the `expression` the runtime reported;
3. the source the runtime quotes in its message, as in
   `[PP-ERROR] Template Expression Failed: "team.name" …`.

```json
{"kind":"browser","level":"error","message":"[PP-ERROR] Template Expression Failed: \"team.name\" TypeError: …","expression":"team.name","at":["src/app/teams/page.rs:42"],"file":"src/app/teams/page.rs","url":"http://127.0.0.1:3000/teams","component":"page_33bf1147"}
```

Open `at` first. The same source written in several templates
(`{open}`, `{item.name}`) has several places, and one of them ran. They are
narrowed by each of these that leaves any:

1. the block the runtime named for the failure, which `html!` recorded with
   each place, so two blocks of one file that wrote the same source are told
   apart. The runtime names the block that wrote the code: for a binding in
   children between a component's tags, the page that wrote them;
2. when no place is that block's, the code was handed to it: written in one
   block and run in another, as fragment-rooted (`<>…</>`) children and a
   template built in a `let` are. Then the place the page's render handed to
   that block answers, then the files of the route the page was on — its
   `page.rs` and the layouts around it — then the files the block is written
   in;
3. when places are that block's, the files it is written in, then the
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
`/_rahti/client.js` is named after the component boundary its script runs
in, `at page_33bf1147 (…/_rahti/client.js:12:5)`. The PulsePoint bundle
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

## Render Record

An error Rahti finds while it renders a page, in a build with debug
assertions, is written as the page is rendered. No browser has to load it:

```json
{"kind":"render","receivedAtMs":1785300000000,"boot":"...","level":"error","url":"/orders","at":["src/app/orders/page.rs:12"],"file":"src/app/orders/page.rs","expression":"tick","message":"rahti[RAHTI_UNSCOPED_BINDING]: `tick`, read at src/app/orders/page.rs:12, is not declared by the block that renders it: `frame_3b91f0ae`, written at src/components/frame.rs:9.
  …
  run: cargo rahti explain RAHTI_UNSCOPED_BINDING"}
```

`url` is the path of the request that rendered the page, `at` the
`file.rs:line` the binding is written at, and `expression` the name it
reads. The message names the block that rendered it and the forms to write.
Each place is written once per route for the life of the server. `status`,
`check` and MCP `browser_status` count it as an error of that route beside
what pages report, list it under `browser.problems` with its `at`, and a
restart carries it like a browser error. The one such error is
`RAHTI_UNSCOPED_BINDING`; "Names a Block Can Read" in `pulsepoint.md` says
what is and is not reported.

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
   `stack` first, where a `/_rahti/client.js` frame names the component
   boundary the code ran in, and `source`/line/column on an `uncaught`
   record. `blockAt` is where the block it names starts.
5. A message from the runtime itself names the condition it detected and the
   component it detected it in — read it against that block's markup and
   script.
6. Fix the smallest owning block, run `cargo rahti restart`, and load the
   route again in a page that is shown.
7. Run `cargo rahti status`: the route is listed as loaded under the new
   boot with no error, and it is no longer under `unresolved`.

A `carried` record says a route failed under an earlier server and has not
been loaded since. It does not say the current code still fails: load the
route to find out. The `boot` field identifies the server that wrote each
record.
