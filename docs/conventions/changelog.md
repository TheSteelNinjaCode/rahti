# Changelog

## Outcome

One entry per release, newest first, of what changed for an application.
This is the workspace's release record: it is the one document that tells
history, it ships into no application, and nothing in it is a form to write.

- **Breaking** lists every change that makes code written from the
  documents of the release before behave differently, or be refused. Each
  one says what the release does and names the section that teaches the form
  to write.
- **Added** and **Changed** list what a release brought that needs no edit.

The `BREAKING` table in `cargo-rahti` carries each Breaking entry in the same
words, and describes Rahti as it is: when a later change replaces an entry
there, the entry is rewritten, and the history is kept here.

`cargo rahti upgrade` prints the Breaking entries between the version a
project was last upgraded with and the tool's own, with the `file:line` of
every place the project uses the construct; see "Scaffold CLI" in
`configuration-and-tooling.md`.

## 0.5.1

### Fixed

- A project with native routes checks with no warnings. The generated router
  gives every page and layout a snake case module name, also under `_native`
  and for a folder with a capital such as `[userId]`, and it names
  `ROOT_LAYOUT` for a native tree's own layout. `cargo rahti check` failed on
  both. A line an application wrote to name such a module itself, such as
  `const _: bool = super::l__native_android::ROOT_LAYOUT;`, is deleted.

## 0.5.0

### Breaking

- A wrapper that delays its client components is `data-pp-hydrate="visible"`,
  and `data-rahti-hydrate` does nothing. The components under the old name
  mount at once, with nothing to say so. See "Visibility-based hydration" in
  `pulsepoint.md`.

## 0.4.2

### Changed

- The guides ask for a page to be planned as sections: each one with its own
  purpose is a component from the start, private in its `page.rs` until a
  second page needs it. A large page that already exists is split one section
  at a time, as the work reaches each. The `AGENTS.md` and rules file of a new
  application say the same. See "Split a Growing Page" in
  `rendering-and-components.md`.

## 0.4.1

### Fixed

- `pp.rpc` reads its `csrfUrl` option. The bundle did not, so a page that held
  no CSRF cookie always asked the call's own URL for one. See "Client
  Options" in `rpc-and-uploads.md`.
- `cargo rahti upgrade` reports the removed `Jobs::handler` and `Jobs::start`
  only on the chain a `Jobs::new` begins. It reported a scheduler started
  beside the workers as one.

### Changed

- `rpc-and-uploads.md` says what the `url`, `credentials` and `csrfUrl`
  options of `pp.rpc` do and what each defaults to, and `pp.d.ts` describes
  them. See "Client Options".
- `security.md` points at the native bridge's allowlist in
  `native-packaging.md` and names the three places a new command touches.

## 0.4.0

### Breaking

- `cargo rahti native` refuses a `cargo-rahti-native` of another release line, and runs nothing.
  It ran whichever one it found: `native init` with 0.3.12 installed put that
  release's shell over a current one, exited `0`, and left a shell that did not
  compile. A patch release of either is accepted. See "Prerequisites" in
  `native-packaging.md`.
- `status --visit <path>` fails when a named path answered with a 4xx.
  The page's line said it was not rendered, and the verdict was `ok` with exit
  `0`. Without paths, a 4xx is still only reported. See "Visiting Pages" in
  `diagnostics.md`.
- A browser test's `errors()` and `expect_no_errors()` hold each request the
  server answered with 500 or more, with its method, address and rpc. A page
  that caught the failure passed the test, and a test that failed for it said
  only what the page did not show. A 4xx is still no error. See "Browser Tests"
  in `testing.md`.
- Text in `html!` markup is one quoted string, and words written without
  quotes are refused (`RAHTI_UNQUOTED_TEXT`). `<p>Hello <b>world</b></p>` and
  strings side by side, `"Hello" "world"`, compiled beside the quoted form
  the documents teach. The refusal gives the string to write, with a space
  beside a tag inside it. See "Templates" in `rendering-and-components.md`.
- A message a browser sends over a `#[socket]` may be 1 MiB, and a larger one
  is refused with close code 1009. It could be 64 MiB, which let one browser
  fill the server's memory. Set `RAHTI_MAX_SOCKET` to raise the limit, or send
  large data as an `RpcFile`. See "The Message Limit" in `websockets.md`.
- `JobQueue::submit` answers `EnqueueError::Duplicate` for a job whose unique
  key another job holds. It answered `Closed`, the answer of a queue that is
  shutting down, so a caller could not tell the two apart. A `match` on
  `EnqueueError` with no wildcard arm names the new variant. See "Run a Job
  Later" in `background-jobs.md`.
- A form's file input nobody chose a file in is no file. `new FormData(form)`
  sends it as a nameless, empty part, which arrived as a file of 0 bytes: an
  `Option<RpcFile>` was never `None`, and an import of nothing replaced what
  was there. An `RpcFile` or `RpcUpload` answers 400 for it, so a handler that
  tested `is_empty()` takes an `Option<RpcFile>`. See "Buffered/Spilled Files:
  `RpcFile`" in `rpc-and-uploads.md`.
- The arguments sent beside a file may be 1 MiB together, and more is refused
  with 413. Each could be 1 MiB, so one request could hold 128 MiB of them in
  memory. Send data that large as a `File` or `Blob`, or raise
  `RAHTI_MAX_JSON`. See "Limits and Environment" in `rpc-and-uploads.md`.
- One upload may carry 1,000 files, and more is refused with 413. Their names
  stay in memory, and a million of them held 155 MB. Send a folder in groups,
  or raise `RAHTI_MAX_FILE_COUNT`. A name longer than 16 KiB is refused too. See
  "Limits and Environment" in `rpc-and-uploads.md`.
- A package keeps its port from launch to launch, and `EmbeddedServer::bind`
  takes the installation's paths. The port, and so the origin, was new at
  every launch: what a page stored in `localStorage` or IndexedDB was out of
  reach after it, and stayed on the device's disk. A file served with no
  `Cache-Control` is sent with `no-cache` in a package, since the WebView's
  cache now outlives an update. See "The embedded server is a boundary" in
  `native-packaging.md`.
- A job whose unique key is held leaves its transaction usable, which a job
  store written before does not do on PostgreSQL. The store found a held key
  by an insert that fails. PostgreSQL ends a transaction there, and its
  `commit()` rolled back and returned `Ok`: the write the job followed was
  lost with no error. `src/job_store.rs` is the application's, so an upgrade
  leaves it. See "In the Same Transaction" in `background-jobs.md`.
- A handler reads its event as `event`, and `e`, `$event`, `target`,
  `currentTarget` and `el` are names nothing gives it (`RAHTI_UNKNOWN_NAME`).
  The five were second names for the event and its element, each unless the
  script declared the name, so `target.value` read a field in one file and a
  state in another. The refusal gives `event`, `event.target` or
  `event.currentTarget` to write, in a
  template that holds its `<script>`. A handler in a helper's template or in a
  macro compiles, and fails when its event fires: search `src/` for `target.`
  and `currentTarget`. See "Events" in `pulsepoint.md`.
- `pp.rpc` takes its options as an object, and `true` in their place is
  refused (`RAHTI_RPC_OPTIONS`). `true` was a second spelling of
  `{ abortPrevious: true }`, in the runtime and in the build. See "Client
  Options" in `rpc-and-uploads.md`.
- A job is a `#[job]` function enqueued through the functions it generates,
  and `Jobs::handler`, `Jobs::start`, `JobQueue::enqueue`, `try_enqueue` and
  `try_enqueue_unique` are removed. They named a job by a string no compiler
  checked, beside the form the documents teach. Start the workers with
  `Jobs::new().install()`, and enqueue without waiting with
  `queue()?.submit_now(job)`. See "Write a Job" in `background-jobs.md`.
- A socket's detached writer is `socket.typed_sender::<T>()`, and
  `Socket::sender` and `SocketSender` are removed. The untyped writer sent
  frames no type declared, so the page's `receive` type was `any`. See "The
  Socket" in `websockets.md`.
- A stream is a `TypedRpcStream<T>` whose sender takes `&value`, and
  `RpcStream` and `RpcSender` are removed. The untyped stream carried events
  the contract could not describe. `TypedRpcStream` has `channel`, `new` and
  `from_iter`. See "Server Streaming" in `rpc-and-uploads.md`.
- `upgrade` and `clean` take `--dry-run`, and `upgrade` takes `--force`,
  written in full: `-n`, `-f` and `generate help` are refused. Each was a
  second spelling of a documented flag. See "Every command" in
  `configuration-and-tooling.md`.

### Added

- `cargo rahti status` names pages whose streamed rpcs, five or more open at
  once in one browser, leave it no connection for another call, as
  `note[open-streams]`. The page waited with no error anywhere. See "How Many
  Streams at Once" in `rpc-and-uploads.md`.
- `cargo rahti status` names a page whose scripts call the server more than 200
  times in a minute as `note[over-budget]`. Development admits 2,000 and
  production 200, so such a page worked until it was deployed. See "Choosing
  the budget" in `rate-limiting.md`.
- `cargo rahti status` names an integer the browser rounds, one past
  9,007,199,254,740,991, as `note[rounded-integer]` with the Rust type and the
  field it was sent in: from an rpc, a stream, a socket, a script value or a
  prop. See "Integers a Browser Rounds" in `pulsepoint.md`.
- `cargo rahti status` names text nobody can read, such as near-white text a
  dark system gives a card that stays white, as `note[unreadable]` with its
  element, both colours and the scheme. `--visit` shows each page in the light
  and the dark scheme. See "Text That Cannot Be Read" in `diagnostics.md`.
- A socket that fails with no `onError` logs `[PP-ERROR] Socket "…" failed and
  has no onError`, and `cargo rahti status` fails. The page stopped receiving
  and sending with nothing said anywhere in the browser. See "The Client" in
  `websockets.md`.
- "Every command" in `configuration-and-tooling.md` gives each command its
  job, `status` its options and `security` a line, and a scaffold's
  `rules.md` lists the commands that read a project. "The Report's Keys" in
  `diagnostics.md` lists what `cargo rahti status --json` holds. Every
  `RAHTI_…` code is named in the document its entry points at, and
  `cargo rahti explain RAHTI_UNSHAPED` has an entry.

- CLI and MCP documentation searches recognize symptoms, status codes and
  API names such as `page response time`, `429` and `pp-for`. The diagnostics
  guide connects performance notes to measurements, comparisons and budgets.
  The database guide distinguishes short table names from full site counts.

- The tests `cargo rahti generate table` and `generate data` write run on a
  PostgreSQL or MySQL server when `RAHTI_TEST_DATABASE_URL` names one. Each
  creates a database there and drops it. See "Generated tests on PostgreSQL or
  MySQL" in `database.md`. A project whose `src/tests/db_probe.rs` is unedited
  gets this by upgrading.
- `context`, `task`, `impact`, `verification`, `security` and `diagnose` start
  with the three places most worth reading, each with a file, a line and a
  next step. New findings name whole-table reads, queries and writes in a
  loop, reads that wait for each other and could go together, and writes that
  commit one by one. See "Findings" in `configuration-and-tooling.md`.
- `rahti::serve(listener, router)` answers requests until the process is told
  to stop, and disconnects a client that takes nothing of its response or
  leaves its request half sent. One paused download kept `cargo rahti stop`
  and Ctrl+C from ever finishing. A project whose `src/main.rs` is unedited
  gets this by upgrading, and an edited one replaces its `axum::serve` call.
  See "Serving and stopping" in `configuration-and-tooling.md`.
- `cargo rahti profile --db-delay <ms>` measures a page as if its database
  were that far away and counts the trips that wait for each other. `profile`
  also takes `--sign-in` and `--browser-session`. A project whose `src/db.rs`
  was edited adds one call; see "A database that is further away" in
  `database.md`.

- `pp.props` read in a page, a layout or another route file is refused at
  compile time (`RAHTI_PROPS_IN_ROUTE_FILE`). No tag gives a route file props,
  so the read was always `undefined` and the page showed nothing there. See
  "Server Values and Client Code" in `pulsepoint.md`.
- `cargo rahti check` names each field that shows a bound value with no handler
  to take what the user types, as a note (`RAHTI_UNHANDLED_FIELD`). Such a
  field loses the text on the next render. See "Form Controls" in
  `pulsepoint.md`.
- `cargo rahti status` measures each painted page for a component's tag that
  is the flex or grid item in place of the component's root, where a pane
  inside it cannot scroll or its `flex-1` or `col-span-2` does nothing. It
  names the tag and the CSS rule to write, as `note[component-box]`. See "A
  Component's Tag Has a Box" in `rendering-and-components.md`.
- `NUMBER($count)` in a Fluent catalog writes a number as the message's locale
  does, with options for its digits and grouping. `cargo rahti check` fails on
  a function or an option a catalog cannot use, with its `file:line`. A number
  written without `NUMBER` reads as it did. See "Numbers" in
  `localization.md`.
- `rahti::Error` implements `Display`, so `error.to_string()` gives its
  diagnostic, and `rahti::time` exports `Span` and `ToSpan`, so adding days to
  a date needs no dependency on jiff.
- `cargo rahti generate job` reads `--params a:i64 b:String`, a list separated
  by spaces, as well as one separated by commas.
- `Metadata::alternate` and `alternates` write a page's
  `<link rel="alternate" hreflang>` tags, and `rahti::i18n::alternates(path)`
  lists them for the configured locales. See "Language Alternates" in
  `metadata-and-seo.md`.
- `Budget::spend_within(key, requests)` spends at a rate of the key's own, an
  API key's or a plan's, read from its row. See "Per-key budgets" in
  `rate-limiting.md`.
- A request that may change something is finished when its client leaves, by
  `rahti::serve` and in a package alike. The handler was dropped where it
  stood: a page left within milliseconds of a click kept half of what an RPC
  writes, and a job enqueued after the commit was lost. See "Serving and
  stopping" in `configuration-and-tooling.md`.
- "Transactions" in `database.md` says what a transaction needs on a pool of
  one connection and of several, and how two requests are kept from taking the
  same number or changing the same state twice.
- "Shutdown" in `background-jobs.md` says how long a grace a stored job needs,
  and "Paginated queries" in `database.md` how to search for text that holds a
  `%` or `_`.
- `rahti::ws::Encoded<T>` is one socket frame for many browsers: written as JSON
  once, sent like a `T`, and received by the script as a `T`. A frame shared as
  text left the script unchecked. A script names a socket's frame
  `Rahti.Frame<"name">`. See "Broadcast: One Message, Every Browser"
  in `websockets.md`.
- `rahti::attachment(name)` is the header that makes a response a download
  named in any script, and `safe_name()` keeps to 120 characters and off the
  names Windows opens a device for. See "Buffered/Spilled Files: `RpcFile`" in
  `rpc-and-uploads.md`.
- Scripts are checked against ES2024, which every browser a Rahti application
  runs in has: `findLast`, `toSorted` and `Object.groupBy` were refused as
  names that do not exist (`TS2550`). It needs TypeScript 5.7 or later.
- `Validator::min_value` and `max_value` refuse a `NaN`, which passed both: a
  number read from text can be one.
- `rahti::jobs::context()` has `last_attempt`: whether an error now fails the
  job, which is when a page has to be told. See "Say It Failed" in
  `background-jobs.md`.
- `Browser::goto` takes a path of the server whose page is shown.
- `cargo rahti status` says a server that ended by itself `CRASHED`, with the
  last lines it wrote, and `restart` repeats them before it starts the next
  one. A stack overflow left "not running" and nothing else. See "A Server
  That Crashed" in `diagnostics.md`.
- `sender.closed().await` ends when a stream's reader has left, for a producer
  with nothing to send. It learned of it by sending. See
  "Server Streaming" in `rpc-and-uploads.md`.
- The documents teach a limit on input a function recurses on
  (`validation.md`), frames of which only the newest matters and a room that
  is removed when it is empty (`websockets.md`), a service worker (`pulsepoint-web-apis.md`), a row made
  on first use and what a failed statement does to a PostgreSQL transaction
  (`database.md`), and hashing a password off the request's thread
  (`authentication.md`).

### Changed

- In development, a file Git ignores under `public/` reloads no page. One the
  application stored reloaded every open page, which lost its state and the
  answer to the call that stored it. New applications have `public/uploads/`
  for such files, and `cargo rahti upgrade` adds it to one that has no such
  folder. See "Files the Application Stores" in `configuration-and-tooling.md`.
- `cargo rahti upgrade` starts from the release `createdWith` or
  `upgradedWith` names, and stops with what to write when neither names one.
  It no longer adds a development profile or browser-test wiring to a
  `Cargo.toml` that has none: a project gets both from `cargo rahti new`.
- A `--full` given to a command whose report has no short form, and a
  `--json` given to `stress` or `profile`, is refused. Each was accepted and
  did nothing.
- An attribute's literal value written without quotes, `width=100`, is
  refused with the quoted value (`RAHTI_MARKUP`). A quoted `pp-for` that is
  not `row in rows` or `(row, index) in rows` is refused at build
  (`RAHTI_FOR_FORM`); the runtime skipped it with a console error. See "Lists"
  in `pulsepoint.md`.
- The documents, the demonstration application and every generated file
  import the framework through the application's re-export,
  `use crate::rahti::…`, and a server value from a function imported that way
  is typed. See "Importing Rahti" in `configuration-and-tooling.md`.
- `stability.md` has no "Experimental" section. Sockets, jobs and schedules,
  authentication and authorization, request handling, the data helpers,
  errors and metadata, observability, testing, native packaging, Agent2Agent
  and MCP, and the agent commands are rows of "The Surface", which
  `cargo rahti upgrade` reports changes to.
- Live reload uses one connection for all the tabs of a browser. Each tab used
  to hold its own, so with six tabs of a development application open the
  seventh never loaded.
- A browser test's `eval::<()>` runs statements whatever their last value is. It
  failed on one that came to a number or an object.
- A browser test's `wait_for_text` that gives up on an element whose text
  holds the one it waited for says that it compares the whole text, with the
  `wait_for` to write for a part.
- An open WebSocket costs the server about 25 KiB. It cost 143 KiB, most of it
  a buffer reserved for reading. See "The Message Limit" in `websockets.md`.
- `#[rahti::rpc]`, `#[rahti::socket]` and `#[rahti::job]`, also through
  `crate::rahti`, are what the short forms are. An `auth` written that way was
  missing from the manifest, a script's types did not know the function, a job
  lost its options, and `#[crate::rahti::rpc]` compiled and answered 404.
- The Tailwind `globals.css` of a new project has its `body` rule in
  `@layer base`, so a class on `<body>` applies. Outside a layer the rule beat
  every class: `bg-slate-950` was a white page for a reader whose system is
  light, and `text-white` on it disappeared. A project has its own copy: wrap its rule the
  same way. See "Text That Cannot Be Read" in `diagnostics.md`.
- The `globals.css` of a new project says `color-scheme: dark` where it turns
  the page dark. The browser went on drawing for a light page: with plain CSS a
  link was dark blue on near-black, 2.1 to 1, and a form field was white, and
  with Tailwind a checkbox was. A project has
  its own copy: add the line to `:root` in its
  `@media (prefers-color-scheme: dark)` block. See "Text That Cannot Be Read" in
  `diagnostics.md`.
- `cargo rahti profile --db-delay` counts `inARow` from the order of the trips.
  It divided the time they took, so a busy machine reported a trip too many.
- An rpc payload that cannot be read as JSON is refused with the reason, such
  as `recursion limit exceeded` for a value nested past 128 levels. It read
  "is not a JSON object".
- `cargo rahti` reads a one-letter route such as `/t/acme` as written in Git
  Bash, which hands it over as `T:/acme`. See "Scaffold CLI" in
  `configuration-and-tooling.md`.
- `cargo rahti check` answers an internal error of the compiler with the way on:
  run the same command again.
- A browser test's `wait_for` that fails names the page the browser is on.
- A field with `skip_serializing_if = "Option::is_none"` is typed for a script
  as `note?: string`. It was `note?: string | null`, a value it never has.
- `cargo rahti check` names every text of a template that needs quotes in one
  run. It named the first of each template, so a page took one compile per
  text.
- The release build answers `pp.rpc` in a browser that opened the development
  server on the same port. The browser kept the development CSRF cookie and
  sent that one, so every call was refused with 403. See "CSRF and RPC" in
  `security.md`.
- `cargo rahti upgrade` updates a file it wrote itself whichever line endings
  it has. It took such a document for one the project had edited, and left it
  at the old release from then on.
- A new project has no `http-body-util` or `tower` in its dev-dependencies:
  nothing in it used them.
- `cargo rahti status --visit --sign-in` waits for the sign-in page to paint.
  It left the page first and then reported it as `note[no-frame]`.
- Beta keeps one form. A release that replaces a form removes the one it
  replaces, and this changelog and `cargo rahti upgrade` are where a project
  hears of it. `stability.md` said a form kept working until `1.0`. See "One
  Rahti" in `stability.md`.
- `cargo rahti context brief <path>` and the MCP `context` kind `brief` are
  removed. `cargo rahti context <path>` and the kind `route` give that
  answer.
- `cargo rahti inspect <path>` is removed. It gave the answer of
  `cargo rahti context <path>`, and `inspect` takes a kind and a name.
- The script check types `pp.params` against the `pp.d.ts` the tool ships.
  It left the route's parameters out for a project whose `public/js/pp.d.ts`
  had no `RouteParams`; `cargo rahti upgrade` writes the current file.
- A Fluent term declared twice in one locale, or a term and a message that
  share a name, fails the build and names both files. The server stopped with
  a panic when it started. See "Configuration" in `localization.md`.
- `cargo rahti dev` rebuilds on an edit to a catalog under `lang/` when the
  project sets no `i18n.dir`, and `cargo rahti status` calls a server stale
  for an edit under the directory `i18n.dir` names. Each watched the other's
  directory only.
- `cargo rahti upgrade --force` with no path leaves `public/js/app.js`,
  `public/llms.txt` and `public/favicon.ico` as the project has them. It
  wrote the scaffold's copies over them.
- A link or a navigation to `#2024`, `#v1.2` or a percent-encoded id scrolls
  to the element with that id. The runtime read the hash as a CSS selector,
  so such a link scrolled nowhere and logged an error. See "Links" in
  `pulsepoint-navigation.md`.
- A release with a Breaking entry is a new minor version, so `cargo update`
  alone never brings one. See "One Rahti" in `stability.md`.
- A2A answers a body that is too large, or is not JSON by its content type,
  with `Cache-Control: no-store`, as it answers every other request.
- The documents are corrected where they said what the code does not do:
  the body a root layout is served with, a string literal for a number
  parameter of an rpc, date arithmetic in `application-timezone.md`, the
  typed sender in the `websockets.md` broadcast example, an unknown key in
  `rahti.config.json`, a symbolic link under `public/`, and what
  `cargo rahti upgrade` does when a release replaced a form. The steps for a
  native shell written before `0.3.8` are in that release's entry below.
- An rpc argument that does not fit is refused with the place and the reason:
  `items[1].cost`: expected a whole number, received a string. The answer
  carries it as `path` too, and never the value. See "Contract Diagnostics" in
  `rpc-and-uploads.md`. A socket's arguments and the frames `socket.recv`
  reads are refused in the same words. See "The Socket" in `websockets.md`.
- `pp.rpc` rejects with the message of a `rahti::Error` that application
  middleware answers with, which read `Request failed: 423 Locked`. See
  "Short-Circuit Responses" in `request-pipeline.md`.
- A socket that sends an enum's variant written out types its frames as the
  enum. The script read them as `unknown`, so correct code failed the check.
  `cargo rahti check` names each line that leaves a socket's frames without a
  type, as `note[socket-frames-open]`. See "The Rust Signature" in
  `websockets.md`.
- `cargo rahti status` lists a page whose URL application middleware answered
  as `note[answered-early]`. It stayed `untested`, and a visit called it
  painted.
- A type imported in a script's JSDoc is found by its path from the Rust file
  that writes it. See "Typed Scripts" in `pulsepoint.md`.
- What a socket handler has not read yet is held up to twice the message
  limit. It was 32 messages of any size.
- A message over the limit reaches `onError` and ends the connection. The
  browser reconnected and sent it again, for as long as the page was open.
- A socket handler that panics sends the error frame an `Err` sends. The page
  saw a normal close.
- The server pings a silent socket and drops one that does not answer. See "A
  Browser That Is Gone" in `websockets.md`.
- A browser that stays connected and stops reading is dropped after 40
  seconds. It held its handler, and every room that sent to it, for as long as
  it stayed connected.
- An `RpcStream` whose browser stays connected and stops reading is let go
  after 40 seconds: its producer's `send` returns `false`. See "Server
  Streaming" in `rpc-and-uploads.md`.
- `1e21` for an integer argument is refused as outside the type's range, not
  as a number with a fraction.
- `cargo rahti fmt` works in a project that was never built.
- A private route is private however its path is written. `/ES/account` under a
  `[locale]` segment and an escaped path such as `/%61ccount` were served with
  no session. See "How a route is matched" in `authentication.md`.
- The parts in front of a file an `RpcUpload` streams count against the
  request's 128 MiB, and a body over it answers 413 with the limit and the
  variable that raises it. They were read into memory with no limit.
- `cache::revalidate_path` finds a page whose path holds a letter outside
  ASCII, or a space, by the slug as it is stored. The page stayed cached until
  it expired. See "Page Revalidation" in `caching.md`.
- `rahti::serve` stops cleanly on `SIGTERM`, which `docker stop`, systemd and
  Kubernetes send, and on Ctrl+Break, a closed console or a shutdown on
  Windows. The process ended with its requests and jobs cut off. See "Serving
  and stopping" in `configuration-and-tooling.md`.
- `cargo rahti restart`, `dev` and `status` read the crates a project depends
  on by path outside its workspace. `restart` kept the old server and called
  it current after an edit to one of them and to a template.
- `let event: RoomEvent = …; socket.send(&event)` inside `tokio::select!`
  types the frame, as it does outside. `cargo rahti check` noted the line.
- Inside `tokio::select!`, a frame's type is read from the name in its scope,
  and from the parameter of a helper called there, `answer(&mut socket, said)`.
  A `match` arm that reused a name lost it, and `cargo rahti check` noted the
  documented form.
- A browser sees why its upload was refused. The server closed the connection
  on what was still being sent, so a 401, 403, 413 or 422 that came early was
  `Failed to fetch` on the page, from 300 KB up. See "Serving and stopping" in
  `configuration-and-tooling.md`.
- A room is taught as one `tokio::sync::broadcast` channel each browser's
  handler reads. A send per browser, which the document showed, let messages
  arrive out of order or one browser hold up the rest. See "Broadcast: One
  Message, Every Browser" in `websockets.md`.
- Signing in to an application on a phone lasts when it is left at once. The
  WebView writes cookies to disk every 30 seconds, and leaving with Back ended
  the process before that. A package writes them when it is left.
- A debug package on a phone prints the diagnostics it has no `.rahti/dev.log`
  for. It printed that the file could not be opened, for each.
- `cargo rahti check` answers an import such as `rahti::Prop` with the line to
  write, `use crate::rahti::client::Prop;`.
- `pp-for={…}` is refused with the quoted form to write (`RAHTI_FOR_BRACED`).
- `cargo rahti check` says what to pass, or to remove, for a `cancelled` guard
  on a call that cannot be cancelled.
- A static build writes an optional catch-all page at its URL without a
  parameter when the page declares no `static_paths()`.
- Stored text with braces shows as it was stored in a form field. `<input
  value=@{text} />` showed `&#123;x&#125;` for `{x}` and submitted that, and a
  `<textarea>@{text}</textarea>` stopped its whole page from rendering.
- A character reference in a quoted attribute value is the character, as in
  quoted text: `title="x &amp; y"` is `x & y`, where the page showed
  `x &amp; y`. A quoted value on a component's tag is a Rust string and is
  handed over as written.
- `cargo rahti status` lists the backend errors under `Backend:`, each with
  what recorded it, and its `Result:` line quotes the latest.
- `cargo rahti check` places an error about a script's `@{name}` on the line
  that writes it, and leaves out the unused imports of a file whose template
  was refused. A route file that is not UTF-8 is said to be one.
- Updated the JavaScript compiler to Oxc 0.164. The scaffold pins the
  Tailwind CLI to 4.3.5 and ships tailwind-merge 3.7.3. An explicit
  `css.version` remains the application's choice.

- Those six reports answer short, in the terminal, with `--json` and over MCP.
  `--full`, or `"full":true`, gives the report they gave before. `context
  brief <path>` is the same as `context <path>`.
- Queries are followed through `join!`, `try_join!`, methods and helpers in
  other files. A macro that could not be read is reported as not inspected
  instead of being passed over, and a component from `icon!` is no longer
  reported as unresolved.
- A new PostgreSQL or MySQL project keeps four connections open and asks a
  connection whether it works only after a minute without use. An unedited
  `src/db.rs` gets this by upgrading.
- A command that does not exist is answered with one line that names the
  nearest one. `cargo rahti status` no longer waits two seconds on Windows
  when no server runs.
- `cargo rahti generate data` lists what is wrong with a file in the order of
  its rows, and installs `src/tests/db_probe.rs` when it is missing.
- `{pp.props.children}` is answered with `@{children}`
  (`RAHTI_CHILDREN_AS_PROP`) instead of a list of prop types.
- A root layout with no `@{children}` is a compile error with a file, a line
  and a code (`RAHTI_ROOT_LAYOUT_CHILDREN`). It stopped the build script
  before, which hid every other error.
- `cargo rahti check` says what to declare for a component prop whose type has
  no `Default`.
- `cargo rahti upgrade` names "Changes to act on" only when it printed one,
  and points at `cargo rahti explain` otherwise.
- A 5xx answered with `Error::public` is `note[public-error]` in `cargo rahti
  status` instead of a failure. Every other 5xx still fails it, one worded with
  `with_public_message` included.
- A page returns any compatible axum response again, as `routing.md` says:
  one function renders or redirects, or sends a header with its page. 0.3.0
  had refused every type but `Html`, `Page<Html>` and `Redirect`. See
  "Filesystem Router" in `routing.md`.
- A `<select>` with no `value` whose options come from `pp-for` starts on its
  first option. It started on the last.
- A component that another component's `pp.effect` updates no longer stops
  after 50 updates. "Maximum update depth exceeded" counts only the renders
  that follow from one event, timer or mount.
- Client components nest 200 deep. The rest of the tree was missing past 40.
  A component that renders itself without an end stops there and is named.
  See "Splitting a Large Page" in `pulsepoint-performance.md`.
- A client that asks for JSON receives `application/problem+json` for a path no
  route answers, a method a `route.rs` does not export, and the rate limit's
  429. A browser, and a client that accepts anything, get what they got before.
  See "Errors for an API client" in `error-handling.md`.
- `cargo rahti status --visit` opens the pages under a root `{locale}` or
  `{lang}` in the default locale, and an entry page that redirects to a page
  that painted counts as reached. A localized application's visit failed
  before, with advice to sign in. See "Visiting Pages" in `diagnostics.md`.
- A bound SVG attribute or number field in a `pp-for` row no longer logs a
  browser error or warning about the text of its binding.
- The small files of one upload share 256 KiB of memory, and the rest of them
  go to one temporary file. Each file had 256 KiB of its own, so a request of
  500 files held 137 MB, and now holds 3 MB. Nothing more is refused. See
  "Buffered/Spilled Files" in `rpc-and-uploads.md`.
- An upload is taken from the connection no faster than it is written or read.
  What the disk or the handler had not come to yet gathered in memory.
- An upload that is refused or cut off part way deletes the temporary file it
  was writing. The file stayed in the spill directory.
- A page costs less to render. A list's rows are written into one buffer
  that `Html::concat` hands from row to row, where each row asked the
  allocator for its own; the quotes of a page's attributes are escaped for its
  description in half the time; and a request makes three fewer allocations
  on its way through the framework's layers. The benchmark's 100-row page
  takes 14.8 microseconds through the router against 18.4 and 170 allocations
  against 282, and two worker threads serve 8% more of them a second (4% more
  with Brotli). The bytes sent are the same.

## 0.3.12

### Changed

- `cargo rahti generate data` takes text keys that differ only in capitals or
  the spaces around them as the same row, and refuses them inside the file and
  against the table. `--exact` loads both. A migration already generated is
  not affected. See "Load a data file" in `database.md`.
- It refuses before it writes what a database refuses when the migration runs:
  a key given twice in one row, a blank key, a NUL character, text longer than
  the entity's `column_type`, `--set` on a unique column, a key the database
  does not number and the file does not give, and rows that share a unique key,
  also one of several columns or one a link fills in.
- Its migration also refuses a row the database takes as equal to one it holds,
  such as `Leon` and `León` on MySQL. Rolling back removed both. Regenerate or
  edit a load that has not run yet on a MySQL database that holds such rows.
- `--skip <column>` leaves the column out when the file writes it in camelCase.
- Numbers with a fraction are read from JSON as exactly the number written, in
  a data file and in an rpc. The last digit of one with 16 or 17 digits could
  be another.
- It loads fewer rows to a statement when they are large, so they fit the
  packet a MySQL server takes.
- `--link` follows a relation to a column that is not the id. It adds rows that
  have to name the loaded one also when a third table names both, and looks up
  those that only may. The relation fields of SeaORM's
  `HasOne`, `HasMany` and `BelongsTo` are read as relations, and an entity's
  `rename_all` and names like `type_` as SeaORM names their columns, here and
  in `cargo rahti db verify` and `inspect table`.
- `cargo rahti generate table` and `generate data` keep a table or column name
  with a single letter in it: the migration creates `x_y`, and not `xy`.
- Migrations can be generated in the same second, and on a day that has one
  named for the clock. Two files of one name, or one file for two tables, each
  get a migration.

## 0.3.11

### Added

- `cargo rahti generate data` fills linked tables from the same file.
  `--link <key>=<table>.<column>` looks a value up and keeps its id in the row
  or in a join table, or adds the values to a table of the row's own, and
  `--lines <key>` stores a list as lines of one text. See "Linked tables" in
  `database.md`.

## 0.3.10

### Added

- `cargo rahti status` and `check` note content that is on the page and
  cannot be seen: an element of almost no height over its own content, with
  its classes, the viewport and, when a flex column shrank it, that cause.
  See "Content That Collapsed" in `diagnostics.md`.
- `cargo rahti status` lists the API endpoints called under this boot, with
  their last status, and the ones nothing called. `--json` and MCP
  `server_status` carry it as `api`. See "What the Verdict Covers" in
  `diagnostics.md`.
- `cargo rahti generate data <table> <file.json> --key <column>` writes a
  migration that loads a JSON file of rows, and its test. The file is checked
  row by row first; the load is one transaction, is refused when a key is
  taken, and rolls back. See "Load a data file" in `database.md`.

### Fixed

- A route given to `cargo rahti` in Git Bash on Windows is read as it was
  typed. See "Scaffold CLI" in `configuration-and-tooling.md`.
- A failing binding in a page is reported with the page's file as its
  `component`. See "Browser Record" in `diagnostics.md`.

## 0.3.9

### Added

- A page can refuse CLI screenshots with `data-rahti-no-screenshot`.
  Security reports flag stale manifests and match database sites to
  RPC declarations by source file and function.
- `cargo rahti security [table]` and MCP context kind `security` locate
  declared guards and database access candidates using static metadata.
  MCP masks additional credential keys. Framework crates that depend on
  serde_json require at least 1.0.157.
- `pp.redirect(url, { replace: true })` puts the next page in the place of
  the history entry the reader is on, so Back passes a page that only
  forwards. See "`pp.redirect(url)`" in `pulsepoint-navigation.md`.

### Changed

- A generator rescan refreshes manifest freshness evidence even when the
  contracts are identical.
- MCP status and route views summarize runtime evidence with route patterns,
  counts and source sites. Detailed diagnostics stay in the local CLI.
- MCP `recent_diagnostics` returns categories and known source locations
  instead of raw log records. Local logs retain detailed diagnostics.
- The PulsePoint bundle is smaller and mounts long lists faster. Every
  message is said in full, in development and in production, as before.
- A bound control shows its binding's value again after an edit no handler
  took, `checked={…}` as `value={…}` does, and after its form's reset; a
  handler that rewrites what is typed keeps the caret in place. See "Form
  Controls" in `pulsepoint.md`.
- A cleanup that runs because a dependency changed reads the props its
  effect ran with; `pp.props` is the newest everywhere else. An error
  boundary is given a thrown `null`, `0` or `""` as an `Error`. See
  `pulsepoint-hooks.md`.
- A navigation that starts while another is loading takes its place. See
  "Loading Regions" in `pulsepoint-navigation.md`.

### Fixed

- Generator help flags print usage without writing a route, registering
  tests or requiring a project.
- A renderer refusal in forwarded children can name the writer, parent,
  rejected binding and component calls. Conflicting textarea bindings
  are diagnosed by `html!` as `RAHTI_UNRENDERABLE`.

## 0.3.8

### Added

- `cargo rahti native dev --target android|windows --detach` runs the
  application under the project's development server on a device or in a
  window, so an edit is applied with `cargo rahti restart` and the page
  reports in `cargo rahti status` without rebuilding a package.
- `cargo rahti native status`, `devices`, `screenshot`, `open` and `logs`
  report the device session, take a PNG, open another screen and read the
  device's or window's log.
- The scaffold's agent rules teach the device development loop.

### Changed

- A `native/` shell generated before 0.3.8 is refreshed with
  `cargo rahti native init` after `cargo rahti upgrade`; `native dev`
  refuses an older shell. `init` regenerates every file under `native/`
  that is still as it was generated and lists the ones that were edited:
  move each edit into the regenerated file, or take the file back with
  `cargo rahti native init --force` and make the edit again. `dev` no longer
  rebuilds a package for an edit: it runs the application under the
  project's development server and builds only a shell that opens it.

## 0.3.7

### Added

- The development workspace checks the demo's migrations, entities, session
  and job stores on SQLite, PostgreSQL, MySQL and MariaDB. It reports query
  measurements for page loads, navigation and CRUD RPCs on each engine. The test runner
  stays in the development checkout.
- `cargo rahti db verify postgres` compares model declarations with the
  public schema of a PostgreSQL database selected through libpq.
- `cargo rahti check --test <name-filter>` runs a focused test selection.
- `Browser::expect_no_errors` waits for the page to settle before checking errors.
- Rebuilt panes with matching ids and `data-preserve-scroll="true"` on both
  pages keep their scroll offsets on app navigation.

### Changed

- Updated Rust dependencies, including Oxc 0.163 for JavaScript analysis
  and windows-sys 0.101 for the CLI's process memory readings.
- Rahti checks and database probes serialize access to test executables.
- The SQLite probe's fixture test runs independently of application migrations.
  Explicit schema verification and lookup plans still run the migrations.

## 0.3.6

### Added

- Agent guides suggest bounded queries, pagination and progressive loading
  for growing collections. Layout and interaction choices remain optional.
- Missing private page paints surface sign-in RPC candidates and local
  session options. Browser visits identify confirmed authenticated paints
  and suggest recovery steps for failed sign-ins.
- Agents can rank task candidates, trace cache invalidation and callable
  guards, check live page session policies, set measurement budgets, link
  browser RPCs to server and database events, and compare saved plans.
- CLI and MCP expose capability discovery, file impact and route verification
  plans. Exact manifest pattern lookups distinguish catch-all routes from
  single-parameter routes at the same level.
- Database projects can generate a table with a round-trip test, compare
  migrated SQLite schemas, try indexes on a scratch database, inspect saved
  PostgreSQL and MySQL plans, compare query snapshots and measure pool
  acquisition and transaction overlap. Samples support explicit result
  counts and browser traces link possible repeated RPC fetches.
- `inspect table` and MCP table context expose declared columns, relations,
  migration index evidence and direct reader and writer candidates.
- Development database samples for pages, RPCs and jobs, query candidates
  in CLI and MCP context, advisory slow, repeated, failed and possible N+1
  query findings, and isolated query-count measurements for tests.

- Nested components can share a combined rendering plan. Navigation can
  send just the current template values when PulsePoint holds the fixed
  pieces. Projected leaves under `data-rahti-hydrate="visible"` can wait
  for visibility or interaction before mounting.
- Release builds prepare fixed sections of eligible mixed templates once,
  including their JSON escaping and safe initial HTML. Dynamic text and
  attributes retain their evaluation order and escaping.
- Versioned production assets carry immutable client component templates.
  Full documents and SPA navigation responses reference them by import key.
  PulsePoint reuses compatible server-rendered elements, including projected
  leaf components, and builds mismatches locally.

### Changed

- Ordinary requests keep navigation plan state out of the response future.
  Request logs and development timings share one copy of the request URI.
  On x86-64 with SSE2, page descriptions scan 16 bytes at a time for JSON
  escapes while preserving the same script-safe output.
- Pages write their initial markup and route description into the final
  document buffer. Adjacent identical empty client tags with a projected
  leaf reuse the same sanitized markup within that render.
- Release builds reuse fixed markup and eligible page projections. Rahti
  prepares immutable client definitions and their direct imports once per
  process. Rust values and server composition still run for each render.
- Page caching separates full documents and PulsePoint navigation responses
  so a navigation cannot remove the initial HTML from a later full load.

## 0.3.5

### Changed

- Full page loads now apply a slotted wrapper's server-computed class before
  PulsePoint mounts, keeping flex layouts such as sidebars in place.

## 0.3.4

### Changed

- Initial documents reserve room for the route description and validate the
  description's UTF-8 once. Document assembly inserts head markup before
  the body. Whole-response Brotli uses the smallest supported window that
  covers the input, up to the encoder's maximum. Each worker reuses one
  bounded Brotli command buffer, released with its other encoder memory
  after idleness.

## 0.3.3

### Added

- Route context identifies directly awaited Rust helpers and reports
  development server timings for documents and PulsePoint navigation.
  `diagnose`, `status` and `check` flag slow routes, increases in median
  server time and large documents. See "Route performance" in `diagnostics.md`.

## 0.3.2

### Added

- `cargo rahti status --visit` now supports `--browser-session` (with `--wait`
  and `--revoke-session`) for zero-credential, in-browser approved local dev
  session handoff, and `--screenshot` (with `--full-page` and `--viewport`)
  to capture PNGs of painted pages under `.rahti/screenshots/`. See
  "Visiting Pages" and "Visual Verification (`--screenshot`)" in
  `diagnostics.md`.

## 0.3.1

### Added

- Client components can place server icons, badges and wrappers directly.
  Children keep the enclosing script and row scope. Self-closing server
  calls can read instance values when Rust places the parent.
  See "Server components inside a client template" in
  `rendering-and-components.md`.

## 0.1.0

The first beta. What an application builds on is "The Surface" in
`stability.md`, and every release after this one records here what it
changes.
