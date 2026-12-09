# Development Diagnostics

## Outcome

While development mode is active, Rahti makes frontend failures visible to
tools that can read the workspace but cannot see browser DevTools:

```text
.rahti/dev.log
```

The file is newline-delimited JSON (JSONL): one complete JSON object per line.
It is truncated when a new development server process initializes, so it
describes the current server session. The scaffold's `.gitignore` ignores
`/.rahti`.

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
verdict as `Result: ok` or `Result: FAILED: …`, and says what to do next.
`--json` prints the same report as JSON, and MCP `server_status` and
`browser_status` return it too. An `MCP:` line names each command `.mcp.json`
starts that is not on `PATH`, and a `Build output:` line gives the size of
cargo's build directories as the last restart or `cargo rahti clean` measured
them; see "Build output" in `configuration-and-tooling.md`.

### What `status` Exits With

`cargo rahti status` exits `0` exactly when nothing failed, and `1`
otherwise. The report's `ok` is the same verdict, and `failures` lists why it
is false, each with a `code` and a `message`:

| `code` | What failed |
| --- | --- |
| `not-running` | No development server answers for this project. |
| `stale` | A source file changed after the server booted. |
| `scripts` | The script type-check found an error. |
| `browser` | A page loaded under this boot reported an error: a `console.error`, an uncaught exception, a rejected promise, or a resource that failed to load. A `console.warn` is counted and fails nothing. |
| `jobs` | The durable job store failed. |

A note never changes the code. `notes` lists each one with a `code`, a
`message` and a `next` step, and the text report prints it as
`note[code] message` with `next:` on the line below:

```text
/dashboard/sales note[hidden] the page was hidden while loaded, and no animation frame has run since: …
    next: show the page, reload it, and test again
note[build-output] target/ is 11.8 GiB; 7.2 GiB is from replaced versions
    next: cargo rahti clean
```

Branch a script on the exit code or on `ok`, never on the words. A browser
error stays counted until the server restarts, because the record is of this
boot: fix the cause, run `cargo rahti restart`, and load the route again.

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
`visibility` and `animationFrame`, and add a note for a route whose last load
has had no frame:

- `note[hidden]`: the page was hidden while loaded;
- `note[no-frame]`: the page said it was visible and still got no frame, as a
  covered or throttled window does.

Either means the route's "0 errors" was earned on a page that was not being
painted. Show the page, reload it, and test again; the note goes once a
frame has run. `cargo rahti check` repeats it under its `server` step. A
browser test fails on the same condition with the reason: see "A Hidden Page
Runs No Animation Frames" in `testing.md`.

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
`pulsepoint.md`). A clean result with open values prints both counts under
`Scripts:`. `markupBindings` counts the bindings and handlers checked with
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

Only entries from the current boot count, so an old error cannot fail a new
server and an old page load cannot prove one. The injected client records each
page load and each client navigation to a new path for this reason: a route
the report does not list was never opened, and its lack of errors proves
nothing.

## What Is Captured

The injected development client starts before deferred module scripts,
including `public/js/main.js`, execute. It captures:

- `console.warn(...)`;
- `console.error(...)`;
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
{"kind":"browser","receivedAtMs":1785300000000,"boot":"...","level":"error","message":"[PP-ERROR] Handler failed: ...","stack":"Error: console.error\n ...","url":"http://127.0.0.1:3000/dashboard","component":"page_7db1cef0 (section)","timestamp":"2026-07-29T12:00:00.000Z"}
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
  and absent for a page that stayed hidden;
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
- `component`: the `pp-component` boundary that holds the focused element
  when the record was captured, `""` when nothing inside a boundary has
  focus. It says where the user was, not where the failure is;
- `file`: an application file (`src/app/page.rs`), when the build manifest
  knows it — resolved from `component` first, and from a
  `/_rahti/client.js` frame in the stack only when there is no component.
  Confirm it against `stack` before trusting it;
- `timestamp`: browser capture time.

Console APIs do not expose their call-site filename separately. Their captured
stack is therefore the source-location evidence. The PulsePoint bundle ships
minified and without a source map, so a stack that lands inside it gives a
bundle line/column and nothing more readable. Identify such a record by its
message text, which names the component the runtime detected the condition
in.

Code that runs in a component's own `<script>` is different: it runs as a
function in `/_rahti/client.js` named after its boundary, so its frames read
`at page_33bf1147 (…/_rahti/client.js:12:5)` — the component boundary and
the position inside the client registry.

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
   run `cargo rahti status`: a `note[hidden]` or `note[no-frame]` on the
   route means the reproduction ran on a page that was not being painted.
3. Read `.rahti/dev.log` from the beginning of the current session.
4. Group records by `boot`, URL, component, and message.
5. Read `stack` first: a `/_rahti/client.js` frame names the component
   boundary the code ran in. Use `source`/line/column on an `uncaught`
   record. The record's `file` and `component` follow the focused element,
   so treat them as a hint and confirm them against the stack.
6. A message from the runtime itself names the condition it detected and the
   component it detected it in — read it against that block's markup and
   script.
7. Fix the smallest owning block and rerun the reproduction.
8. Confirm no new matching record appears after the server restarts.

Do not treat an old record as proof that the current code still fails. The
session header and `boot` field identify the server instance that received it.
