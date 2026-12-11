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

The `BREAKING` table in `cargo-rahti` describes Rahti as it is now: when a
later change replaces an entry there, the entry is rewritten, and the
history is kept here.

`cargo rahti upgrade` prints the Breaking entries between the version a
project was last upgraded with and the tool's own, with the `file:line` of
every place the project uses the construct; see "Scaffold CLI" in
`configuration-and-tooling.md`.

## 0.0.117

### Fixed

- `cargo rahti stop` ends a `cargo rahti dev` watching the project, not only
  the server it started. The watch went on and rebuilt and restarted the
  server on the next save, so a stopped project came back; `stop` now asks
  the watch to end through `.rahti/dev-watch.json`, waits for it to exit,
  and says so. See "Development build profile" in
  `configuration-and-tooling.md`.
- A caller's `value={…}` on a component whose root is a `<select>`, with
  its options written between the component's tags, selects the option it
  names. The binding was written only as an attribute, which selects
  nothing, so on first load the select showed its last looped option while
  the state named another. The bundled PulsePoint runtime now applies it as
  the select's value, again once the options exist and after they change.

## 0.0.116

### Breaking

- A component file whose name is not snake_case is refused at the build.
  `NodeCard.rs` compiled with a `non_snake_case` warning on the generated
  `src/components/mod.rs`, a file the author cannot edit; the refusal names
  the file to rename to, `node_card.rs`.

### Added

- `rahti::rpc_extension::<T>()` reads, inside an `#[rpc]`, a value a layer
  put in the request's extensions, such as a tenant resolved by
  `request_pipeline` middleware. An rpc takes no request, and had no way to
  read one.
- `RAHTI_MAX_JSON` sets the limit on an RPC's JSON arguments, and on a
  multipart part that is not a file: 1 MiB by default, never above
  `RAHTI_MAX_UPLOAD`. Its 413 names the way past it for data the size of a
  file, an `RpcFile` parameter passed a `Blob`.
- `cargo rahti check` fails with `cache-never-applies` on a page that
  exports `cache()` outside a root `[locale]` segment while localization is
  on: every request to it bypasses the page cache, and nothing said so.
- `SecurityHeaders` writes `Cross-Origin-Opener-Policy`,
  `Cross-Origin-Embedder-Policy` and `Cross-Origin-Resource-Policy`, each
  off by default. Set, they are on every response, a worker served from
  `public/` included, which application middleware never reaches; see
  "Cross-origin isolation" in `security-middleware.md`.
- `cargo rahti status --visit … --sign-in <path> <rpc> '<json>'` signs the
  visit in through the application's own sign-in rpc, with a seeded test
  account, before it opens a page. Local servers only; the values are never
  printed, logged or stored.

### Changed

- A scripted component's first render puts its rendered nodes in place of
  the served template instead of morphing the template into them, unless the
  template holds state a fresh copy would lose (form controls, media, focus,
  a selection, a mounted child). On a page of 2,000 components the mount is
  about 9% shorter.
- The scaffold's `src/db.rs` opens SQLite in write-ahead logging. The
  rollback journal made every reader wait behind each commit, a fraction of
  the throughput of an application that writes per request. An existing
  application adds the same `PRAGMA journal_mode=WAL` to its own `db.rs`
  (database.md "Reaching the Connection").
- A GET for a path no route claims and the public directory does not hold
  goes to the 404 without the file server: 11 µs in process, from 60–90.
  The generated fallback is `::rahti::public_files(ServeDir…, missing)`. A
  public file is found with one `metadata` call instead of a
  `canonicalize`: 137 µs, from 190–290, on Windows.
- A block that is one component tag, such as a row written
  `html! { <Cell n=@{n} /> }`, is the component's markup as it returned it,
  with no buffer of the block's own: 2,000 such rows cost 91 µs, the same as
  calling `Cell(n)`, from 197.
- A script's server values are written in a single-quoted `pp-data`, so
  the JSON's double quotes are themselves and not `&quot;`: a page of 500
  rows is 26,173 bytes, from 46,117, and renders in 69 µs, from 115.
- A page the page cache answers is compressed once per encoding and kept,
  as a public file is, instead of for every reader: a Brotli hit costs
  16.1 µs of user time, from 45.6, and serves twice the requests.
- `MemoryStore` keeps its entries ordered by last use and by expiry, so a
  read or write no longer walks the store. A hit on a full store of 10,000
  entries costs 1.2 µs, from 98.6; a write 2.1 µs, from 223.
- A new Postgres or MySQL project's `.env` holds `DATABASE_URL` commented
  out, and the application starts without its database and says so; the
  scaffold's example, set unchanged, is refused at startup by name. A
  project's README says the same on every backend.
- `cargo rahti check` refuses a project whose SeaORM crates do not enable
  the driver `db.backend` names (`[db-backend]`). `database.md` lists the
  three settings a backend switch changes.

### Fixed

- A template with no `<script>`, built in Rust and placed only by
  script-less blocks up to the page's root, is reported as
  `RAHTI_UNSCOPED_BINDING` for each name it reads. Nothing answered for it,
  and `{online ? … : …}` rendered its false branch with no report.
- background-jobs.md says what a job's timeout stops: the handler's future,
  not a thread it started, so a retry can run beside blocking work still
  going. It shows the cancel flag such work checks.
- A brace in a value written into an attribute stays text wherever the
  attribute is. Three places evaluated it as a binding:
  - an element a page's or component's block placed inside a page served
    live (`pp-static`), whose attributes were read as props;
  - a scripted component a root layout places outside `@{children}`, served
    live with one layer of escaping, which the browser's parse removed, so
    `{hovered}` read the component's own state;
  - the root of a scripted component, where the value showed as `&#123;`.

  A block with client code now writes its values one layer up, as a
  document's deferred children are written, wherever it lands; PulsePoint
  never reads a boundary inside `pp-static` as props, and resolves the
  references on a boundary's root itself.
- A block in a `page.rs`, `layout.rs`, `error.rs` or `not-found.rs` with no
  client code — the page, or a row a helper in the file builds — is plain
  markup, as a component's is: named only when markup it places carries
  client code. Every such row was a `pp-component` the browser mounted
  (2,002 instances cost 201–221 ms against 47 ms).
- The type check of children with a script of their own, written in a row
  of their writer's `pp-for`, declares the row's variable rather than
  reading the writer's collection, which the children's script does not
  declare.
- `{...object}` on an element in a `pp-for` row spreads that row's object.
  The spread was left on the row as an attribute named after a placeholder,
  and the row got none of the object's attributes.
- A root layout's `@{children}` written between a component's tags
  (`<Toasts>@{children}</Toasts>`, a provider around every page) gets the
  document's boundary. It was placed raw, so a brace in a value — text a user
  wrote — reached the browser as a bare `{` and was evaluated as a binding of
  the page.
- A response body of unknown length is compressed without being asked for a
  frame after it has ended. A body built from a `stream::unfold` panicked the
  worker there, and the download failed, whenever the browser accepted
  compression.
- A page whose only braces are text — a value's, or one written `"&#123;"` —
  is served live, readable without JavaScript and to a crawler. It was
  deferred, so a `{` a user typed into a stored value blanked a public page
  without JavaScript. The live boundary is marked `pp-static`, and
  PulsePoint keeps a boundary so marked, and every boundary in it, as
  served: it never compiles it.
- A component placed in a root layout outside `@{children}` keeps working
  after the page mounts. The layout's chrome and the boundary around its
  children carry one id, and mounting the second destroyed the first and
  everything in it: a palette's dialogs, portalled to the body, vanished.
  PulsePoint now gives each later top-level boundary with a repeated id a
  name of its own, as it already did for nested ones.
- A handler inside portalled content runs in the component that portalled
  it, also when the target is inside another component: a combobox's list
  portalled into the dialog that holds it ran its handlers in the dialog.
- Children written between a component's tags inside children that carry a
  `<script>` of their own read that script's state. They were owned by the
  page around them, so each name the script declared was undefined in the
  browser.
- `if (result?.cancelled) return;`, the documented guard for a cancellable
  `pp.rpc`, is no longer refused with `RAHTI_RPC_RESPONSE_FIELD` when the
  rpc answers a struct.
- `cargo rahti status --visit` fails, with `visit`, when it reached nothing
  it was sent to: a named path that redirected or failed to load, or every
  page it chose. It said `Result: ok` with every private page redirected.
- A new Postgres or MySQL project's tests pass: its manifest gives SeaORM
  the SQLite driver in `[dev-dependencies]`, for the test database, and
  `cargo rahti upgrade` adds it to an existing one. Every test failed with
  `has no supporting driver`.
- A template holding several blocks with a `<script>` each — two `<Card>`
  bodies, say — has every block's bindings and handlers type-checked
  against its own script. None of them was checked, and a handler's `event`
  was reported as an implicit `any`.
- A component prop given a call that can never give a function —
  `on-close={setConfirming(false)}`, a state setter, or a callback calling a
  function that returns no value — is refused with `RAHTI_PROP_CALLED`,
  which names the arrow form. It compiled, ran once as the tag rendered,
  and gave the component `undefined`.
- A `Duplicate key values detected` report names the `key={…}` the block's
  rows are written with as its `at`. It gave only `blockAt`, the block's
  `<script>` line.
- A visitor signed out on a localized application's route without a locale
  segment, such as `/`, is sent to the localized sign-in page,
  `/es/signin?next=/`, when the sign-in page is served only under
  `[locale]`. They were sent to `/signin`, a 404.

## 0.0.115

### Added

- `cargo rahti status --visit [path...]` loads pages in a headless Chrome,
  Chromium or Edge that paints them, then reports. With no paths it loads
  every route under `note[untested]` that has no parameter, and every route
  under `note[no-frame]`. The `untested` and `no-frame` notes name it as
  their first next step.

### Changed

- A browser error in code written in one block and run in another —
  fragment-rooted children, a template built in a `let` — is placed where
  the page's render handed it to the block the runtime named. It listed the
  same source written in that block's file, or every line with that source.
- Children with a `<script>` of their own, written between a component's
  tags, get an id of their own: the writing block's, then `_c` and the line
  of the tag (`page_1a2b3c4d_c42`). They shared the writer's id, so a
  page's `blockAt` could name their script, and theirs the page's. A loop
  row still hands them its variables.
- A template edit applied without a build places a browser error on the
  edited file's lines. It named the file and line of other code, because the
  edit moved the registry's lines.
- A failing binding in children is reported once when one state change
  renders its host twice.
- A call the browser cuts off as the page is left, a stream above all, is
  cancelled and not logged; it failed `status` with `RPC error: TypeError`.
- A load counts for the page the router serves its path with: `/editor`
  proved `/{locale}` as well. A path that is no page now and reported
  nothing is not listed among the loaded routes.
- A page left more than half a second after its load with no frame has the
  `no-frame` cause `visible`, not `left`: it was not being painted.
- A template edit to a file no request has rendered resets the evidence of
  no route; it reset every route. A file edited and put back as it was built
  is neither stale nor listed as patched.
- An error a route reported before a template edit, and that a load of the
  route after the edit answered, is not carried over the next restart; it
  came back as `unresolved`.
- A template edit the server refuses to apply without a build names the
  line it changed; it named the line `html!` opens on.
- One failure reported by several instances of a block names each instance
  (`components`, printed `reported by …`); it quoted only the latest.
- A `console.warn` typed into the browser's console through a built-in such
  as `forEach`, or an awaited call, is not recorded as the page's. Neither
  is the browser's `ResizeObserver loop` notice.
- `cargo rahti check` lists every error carried over a restart for a route,
  with its count and place, and does not count a documentation example
  fenced `ignore` as an ignored test. `status` and `--json` give a
  carried error its `called from`. Open server values list their lines in order, a test-run
  render error is placed at column 1, and a dry run with nothing to change
  says so.

## 0.0.114

### Added

- `cargo rahti dev` runs the development server and replaces it on every
  edit, and is what the scaffold's `cargo dev` alias runs. It builds while
  the running server stays up, so a page keeps working through a build and
  through a compile error; the server writes to its terminal and Ctrl+C
  stops it. The alias ran `cargo watch -x run`, which stopped the server
  before building and needed cargo-watch installed.
- A compile error is shown over every open page, with the compiler's
  output, and a build in progress as a `Rebuilding…` badge. `cargo rahti
  dev` and `cargo rahti restart` both report it.
- `cargo rahti dev` applies an edit inside `html! { … }` to the running
  server without a build: markup, literal attributes, bindings, handlers and
  script bodies. The page reloads in a fraction of a second and shows a
  `Checking…` badge while the edit is compiled in the background, which
  reports a compile error over the page and regenerates the stylesheet.
  Any other edit builds as before, and the terminal says why.
- `cargo rahti restart` applies edits that are all inside templates to the
  running server and compiles them, without replacing it, and exits
  non-zero with the compiler's output when they do not compile.
  `--build` builds and replaces the server whatever was edited. While
  `cargo rahti dev` is running, `restart` waits for it and reports the
  result; the two built the same edit twice.
- `cargo rahti restart` and `cargo rahti dev` read the edited templates
  before they build or apply anything, and report what `html!` refuses in
  the template alone, in well under a second: markup the grammar refuses,
  client code that is not JavaScript, and a name nothing supplies. A
  refused edit is not applied to the running server. The compile reported
  these a few seconds later, after the edit was on the page.
- A `page`, `layout`, `error`, `loading` or `not_found` function that is
  missing, private or wrongly `async` is refused by the build with the file
  that declares it (`RAHTI_PAGE_FORM`, `RAHTI_CONVENTION_FUNCTION`), and a
  `page` or `route.rs` method the router cannot serve is a compile error
  that names the convention and the file (`RAHTI_PAGE_FORM`,
  `RAHTI_ROUTE_FORM`). Both were the web server's own trait error inside
  the generated `src/routes.rs`.
- A development server carries errors forward only from a session of the
  project's server, which a `listening` record in `.rahti/dev.log` marks.
  A browser test that broke a page on purpose, run while no server was up,
  left that route `unresolved` for the next server until it was loaded.
- `status` fails with the code `build` and the compiler's output
  (`build.output`) when the source does not compile; it said `stale`.
- A template edit applied to a running server starts the browser evidence
  again for the routes the edited file renders on: `status` lists those
  only once loaded since, and one that had reported an error is
  `unresolved` until it loads again. Every other route keeps what it
  proved.
- `status --json` lists `patchedFiles`: files the server runs through such
  an edit. They are not stale, and `status` waits for an edit's compile to
  end before it answers.

### Changed

- An open page reloads as soon as a replaced server listens. It waited for
  the browser's own reconnect, which is seconds.
- The dev server's `reload` and `css` events carry data. They carried none,
  which a browser drops, so a change under `public/` reached no open page.

## 0.0.113

### Changed

- A browser error's place is narrowed by the block the runtime named, so the
  same source in two blocks of one file is one line and not five. Places are
  listed in file and line order, and `atAmbiguous` is set whenever more than
  one is left, in one file or several.
- A browser record's `component` is the boundary the runtime named for the
  failure and `block` its id as the server wrote it; they were
  `reportedComponent` and `reportedBlock`. The boundary that held the
  focused element is `focused`, and is left out when there is none; it was
  `component`, written `""` on most records.
- A record that names a block and no code, such as a duplicate-key warning,
  carries `blockAt`, the line that block starts on, and `status` prints it.
- A redirect is recorded for `status` with production observability on as
  well as off, and `304 Not Modified` is not a redirect: a revalidated file
  was written as a redirect to nowhere and could clear a page route from
  `untested`.
- A restart carries reports of one error as one record with its count:
  records that differ in their stack, in a number the message quotes or in a
  numbered component instance no longer fill a route's five carried errors.
- A name the function's own body binds again is typed as the last `let`
  above the template: `Path(id): Path<String>` followed by
  `let id: i64 = parse(&id)?;` was "bound 2 times" and open. A name also
  bound inside a block, a closure or a pattern is still open.
- An open server value in a script that is not in a function's own `html!`
  says to move the script; its `next:` said to give a `let` a type, which
  cannot reach it.
- `cargo rahti check` fails on a binding its own test run rendered in a
  block that does not declare its name; it was a note. Its `tests` line
  counts `#[ignore]`d tests, its `server` line says how many page routes
  were loaded, and a pass with no page loaded says that no page is verified
  (`caveat` in `--json`). The exit code of such a pass stays `0`.
- A `console.warn` or `console.error` typed into the browser's console is
  not recorded as the page's.
- A client navigation away from a route before its first animation frame no
  longer leaves that route with a `no-frame` note: the frame is recorded for
  every route loaded since the one before it.
- A failing binding in children between a component's tags is reported
  once per state change. The runtime renders such children once to ask
  whether they changed and again when they did, and both renders reported.
- A page left before its first animation frame writes a `left` record, and
  its `no-frame` note has the cause `left` with the step to take; it read
  `visible`, the cause of a tab behind another tab.
- `status` lists one simulated-bridge call once with the routes it was made
  on (`native[].routes`; it was one entry per route with `route`).
- `cargo rahti build --static` lists the first twenty pages it wrote and of
  those that need a server, with how many more there are; every redirect and
  every skipped route is still listed.

## 0.0.112

### Breaking

- A runtime report that means the page is not what was written is a
  `[PP-ERROR]`, and fails `cargo rahti status` and `check` for its route.
  These were `[PP-WARN]` and sat under a green verdict: an unresolved
  `pp-ref`, a missing captured ref, `Invalid template child`, a `pp-for`
  collection that is not iterable or a directive that was skipped, a failed
  attribute interpolation or prop expression, `Hook order changed`,
  `Maximum update depth exceeded`, `Synchronous rerender limit exceeded`,
  an owned-template expansion past 32 levels, and a ref attachment or
  cleanup that failed. `Runaway renders`, the abandoned-reuse reports and
  the hook-usage warnings stay `[PP-WARN]`. See "Reading a Runtime Message"
  in `pulsepoint.md`.
- Fragment-rooted children that read a name of the block that wrote them
  fail `cargo rahti status` and `check` for their route,
  `RAHTI_UNSCOPED_BINDING`. They compiled, passed the render check and threw
  in the browser. See "Names a Block Can Read" in `pulsepoint.md`.
- A template built in a `let` inside a `#[component]` belongs to that
  component. Its children between another component's tags were shipped to
  the block of the file, so in a component with a script they read nothing
  and threw. See "Names a Block Can Read" in `pulsepoint.md`.
- An application's own client modules are imported by `public/js/app.js`,
  and `public/js/main.js` is the scaffold's. `main.js` was the only place an
  import could go, so the first shared helper turned the entry into an
  edited file `cargo rahti upgrade` no longer kept current. The scaffold now
  writes an `app.js` that is the application's, `main.js` imports it before
  the first mount, and the preload list follows its imports. See "Shared
  Client Helpers" in `pulsepoint.md`.

### Added

- `rahti::browser::Browser::settle()` waits until every `fetch` and XHR the
  page sent has been answered, for a test of an optimistic update that the
  server rolls back; `testing.md` has "Testing an Optimistic Update".
- `cargo rahti status` lists a page route that only ever answered with a
  redirect under `browser.coverage.redirected` and `note[redirected]`, and
  no longer as `untested`; the development log has a `redirect` record.
- A browser record carries `atAmbiguous` when the failing source is written
  in several files and nothing says which ran, and `calledFrom` for the
  binding or handler that called into a script line.
- A server value is typed from an extractor parameter
  (`Path(id): Path<i32>`), from `let Some(x) = … else`, and from the Rahti
  functions a page binds a value from (`rahti::authorization::allows` and
  the others "Typed server values" lists).
- `cargo rahti check` says how many tests passed beside a failure, how many
  browser tests were skipped for want of a browser, and notes a binding a
  test rendered outside its scope.

### Changed

- The runtime keeps a scripted block's loop row after its parent renders,
  binds a caller's `pp-ref` on a component tag inside another component's
  children and in a loop row, binds a root's own ref whose name the writer
  gives to a plain value, reuses rows whose keys hold quotes, angle brackets
  or braces, and runs a handler written in children in its writer's scope
  whatever the holder declares.
- A failed handler is one console line, `[PP-ERROR] Handler failed: <the
  handler> <the error>`; the `Code:` line that followed it is gone. Every
  runtime report carries the block that wrote the failing code.
- A browser error's place is narrowed by the block the runtime named, then
  by the route's own files, and is never another route's file. Reports that
  differ only in a number are one problem, and `browser.unresolved` lists
  each error once with its `count`.
- `cargo rahti status` with no page loaded says `no page is verified` in its
  verdict.
- `cargo rahti upgrade` rewrites no file whose bytes it would not change,
  so a second run leaves the server current.
- The 0.0.98 entry lists only tests that expect a 404 without a session.
- `cargo rahti fmt` rebuilds the route table when it names a deleted page.
- `cargo rahti build --static` writes no request record for the pages it
  renders.
- `rahti::auth::conformance` says at once when its store cannot be reached.

## 0.0.111

### Breaking

- A binding rendered in a block whose script does not declare the name it
  reads fails `cargo rahti status` and `check` for its route,
  `RAHTI_UNSCOPED_BINDING`. A `let piece = html! { <p>{tick}</p> }` or a
  helper function renders in the scope of whichever block places it; handed
  to a component with a `<script>` it read that component's scope and failed
  in the browser. In a build with debug assertions the `Html` carries the
  names it reads, and the block that renders it writes a `render` error to
  `.rahti/dev.log` for a name its script does not declare, with the
  binding's `file.rs:line`: `status` and `check` fail on the route without a
  browser, and `rahti::testing::render_errors()` lists it in a test. See
  "Names a Block Can Read" in `pulsepoint.md` and "Render Record" in
  `diagnostics.md`.
- A template written inside a server value of a block's markup is checked
  against that block's script. In
  `@{if admin { html! { … } } else { Html::empty() }}` a binding or handler
  that reads a name the block's script does not declare is refused,
  `RAHTI_UNKNOWN_NAME`. See "Names a Block Can Read" in `pulsepoint.md`.
- A route that reported an error before the last restart fails `cargo rahti
  status` and `check` until it is loaded again, `unresolved`. The server
  carries each such route's errors across the restart, so a verdict no
  longer turns green because nobody reopened a broken page. See "What the
  Verdict Covers" in `diagnostics.md`.
- `status --json` lists each distinct browser error once, and `note[hidden]`
  is `note[no-frame]` with a `cause`. `browser.problems[]` entries carry
  `count`, `routes`, `at`, `expression`, `file` and `frames`; `browser.note`
  and a problem's `route` and `atMs` are gone. See "How Problems Are Listed"
  in `diagnostics.md`.
- `cargo rahti check` fails on a `.rs` file under `src/tests/` that no `mod`
  line declares. Such a file is not compiled and its tests never run. See
  "Where Tests Live" in `testing.md`.
- A `macro_rules!` repetition `$(…)*` inside a `{…}` binding is refused,
  `RAHTI_MACRO_VARIABLE`, as is a comment inside a binding that holds a macro
  variable. Pass the whole binding as one `tt`. See "Templates" in
  `rendering-and-components.md`.
- `upgradedWith` in `rahti.config.json` is the version `cargo rahti upgrade`
  last brought the project to, and `createdWith` is never rewritten.
  `upgrade` measures the changes to act on from `upgradedWith`, falling back
  to `createdWith`. See "Scaffold CLI" in `configuration-and-tooling.md`.
- `cargo rahti upgrade` ends with the build, formatting, script-type and
  reuse checks, and exits 1 when the upgraded project fails one. The files
  are written either way. See "Scaffold CLI" in
  `configuration-and-tooling.md`.

### Added

- `cargo rahti build --static` writes a page that redirects to a page the
  export writes as a redirect document, so a `/` that redirects to a locale
  has a `dist/index.html`. Every other redirect is skipped with its real
  reason, a private route says it is private, and the report lists
  `redirects`. See "Redirects" and "What a Static Export Cannot Carry" in
  `static-generation.md`.
- `status`, `check` and MCP `server_status` list each open server value as
  `file.rs:line:column` with the line its name is bound on and why it is
  open: `scripts.serverValues.openValues` and `note[server-value-open]`.
- A browser error in `.rahti/dev.log`, `status`, `check` and MCP
  `recent_diagnostics` names where the failing code was written,
  `at: ["src/app/teams/page.rs:42"]`, with its `expression`. `html!` records
  each binding's and script's file and line in debug builds only.
- `status` and `check` say what the verdict covers: `Result: ok, for the 3
  of 17 page route(s) loaded under this boot`, and `note[untested]` lists the
  pages nothing loaded.

### Changed

- The PulsePoint bundle is rebuilt from the runtime's current source:
  - a scripted block written in a `pp-for` row reads its row and follows it;
  - a row value that contains `{…}`, rendered in a component's children
    inside a row, is text and is never evaluated;
  - children of a fragment-rooted component in a row read the row;
  - a root that writes `pp-ref={own}` beside `@{..bindings}` binds its own
    ref and the caller's, where the caller's replaced it;
  - a component root's own handlers and `pp-ref` stay the component's when
    the component is written in another component's children;
  - a context provider written in children provides;
  - `ontouchstart`, `ontouchmove`, `ontouchend`, `ontouchcancel`, `onfocusin`
    and `onfocusout` are bound in every browser;
  - a `pp-for` inside `<svg>` renders and updates without abandoning row
    patching, and nested component rows show their children at first mount;
  - client navigation takes `<html lang>` and `<html dir>` from the page it
    goes to;
  - `pp.context(undefined)` throws an error that names the problem;
  - keys are unique within one `pp-for`: two loops under one parent, or a
    loop beside keyed elements, may use the same keys;
  - every `[PP-ERROR]` carries `{ component, expression }`.
- `status` prints one entry per distinct error, errors first, with a count,
  its routes and at most three frames; the count it prints is the count it
  lists.
- An edit under `src/tests/` no longer makes the running server stale.
- `note[no-frame]` is also said for a page that reported itself visible,
  such as a tab behind another tab.
- `cargo rahti upgrade` wires the browser tests it adds: the `browser-test`
  feature on the `rahti` dev-dependency, `mod browser;` in an edited
  `src/tests/mod.rs`, and the `open()` helper in an edited
  `src/tests/support.rs`. What it cannot add it prints, with the lines.
- The scaffold's `src/tests/browser.rs` loads the home page and expects no
  browser error. It reads nothing the starter page says, so it holds in an
  application whose pages are its own.
- `cargo rahti upgrade` always replaces `public/js/pp-reactive-v2.min.js` and
  `public/js/pp.d.ts`. A bundle whose hash the ledger did not recognise was
  kept as the author's, and the application ran an older runtime.
- "Changes to act on" lists only the places that need an edit. The 0.0.107
  entry describes a spread as it is since 0.0.110 and is found component by
  component, where it matched any file with a `<script>`. Every entry says
  where the project meets it: `Used in:` or `Not in source:`.
- "Changes to act on" gains the releases back to 0.0.98: the 404 page under
  the auth guard, the scope fragment-rooted children read, the 404 for an
  rpc POST to a page with no rpc, the typed rpc error, the duplicate-code
  check, and markup formatting.
- A compiler warning in a crate outside the project, such as a path
  dependency, no longer fails `cargo rahti check`.
- A `macro_rules!` variable inside a `{…}` binding is substituted,
  `cx={points[$i]?.x}`; it reached the page as `$i`. A `$x:literal` variable
  is accepted as an attribute value and as text.
- The scaffold's test `setup()` installs the application calendar as
  startup does. `testing.md` gains "Installing What Startup Installs" and
  "Adding Browser Tests to a Project That Has None".
- `cargo rahti fmt` repeats rustfmt and markup formatting until neither
  changes the other's output, so one run is enough and `fmt --check` passes
  right after it.
- `rahti::browser`'s `click`, `double_click` and `fill` say how many elements
  the selector matched and why each of the first three could not be
  clicked.
- `rahti::auth::conformance` no longer races a test that signs in: its rows
  expire in 2100, and a failure names the rule that broke.
- `rahti`'s A2A client uses rustls with the `aws-lc-rs` provider, which
  compiles C: an application with the `a2a-client` feature needs a C
  compiler where it is built.
- The `explain` entry for `RAHTI_DUPLICATE_CLIENT_CODE` states what counts as
  wiring and what is compared. `native-packaging.md` says touch is not
  simulated, and `pulsepoint.md` what an image placeholder is.

## 0.0.110

### Changed

- A handler on a component tag is a prop of that component wherever the
  component spreads `bindings`. Spread on the root of a component that has a
  `<script>`, `onclick={save()}` is the function `pp.props.onclick`, and the
  root is given a call of it that the component owns; before, only a spread
  below the root made it a prop, and the root took the caller's handler as
  its own. A click runs what the caller wrote either way.
- A component's root may write a handler beside `@{..bindings}`. The two are
  last-wins, and the component's handler calls `pp.props.onclick?.(event)`
  to run the caller's. The render refused a caller's handler there before.
- A handler prop written as a function, `onclick={save}`, is called with the
  event when the component calls the prop.

## 0.0.109

### Breaking

- `pp-style` is refused: a dynamic style is the `style` attribute, bound to
  CSS text. The runtime no longer rewrites `pp-style` to `style` or merges it
  with a static `style`, so declarations that never change are part of the
  bound string. See "Template syntax" in `pulsepoint.md`.
- `pp-spread={...object}` is refused: an object is spread as `{...object}`,
  where an attribute name goes. An element takes one, and a component tag
  takes none: the object is one named prop, spread inside the component as
  `{...pp.props.name}`. See "Template syntax" in `pulsepoint.md`.

### Added

- "The Model" in `pulsepoint.md`: the seven rules every PulsePoint
  convention applies. "Reading a Runtime Message" there: each `[PP-ERROR]`
  and `[PP-WARN]` with its cause and fix.

### Changed

- The PulsePoint bundle is rebuilt from the runtime's current source. A list
  whose rows hold components renders its unchanged rows without testing each
  one against every component that was passed children, and a component
  nested in list rows is given its identity without probing every identity
  already handed out.
- A component in a `pp-for` row may keep a string, number or boolean prop on
  the row under its inert `pp-prop-*` name.

## 0.0.108

### Breaking

- `cargo rahti status` exits 1 when a page loaded under this boot reported an
  error or the job store failed, and 0 whenever nothing failed. A script that
  branches on the exit code reads it as the report's `ok`; `status --json`
  carries `ok`, `failures` and `notes`. See "What `status` Exits With" in
  `diagnostics.md`.
- An `<img>` that fails to load is an error of its page, and fails `cargo
  rahti status`. `src={url || null}`, an empty `src` and `"data:,"` each fail
  to load. See "Value Rendering" in `pulsepoint.md`.
- `buildOutput.large` is gone from `status --json` and MCP `server_status`.
  Read the `build-output` entry of the report's `notes`, said past
  `buildOutput.warnAtGiB` in `rahti.config.json`. See "Build output" in
  `configuration-and-tooling.md`.
- `rahti::browser::Browser::goto` is an error on a page that gets no animation
  frame. A browser test loads a page that is shown and does not replace
  `requestAnimationFrame`. See "A Hidden Page Runs No Animation Frames" in
  `testing.md`.

### Added

- Each loaded page reports whether it was visible and whether an animation
  frame has run. `cargo rahti status`, `status --json`, `cargo rahti check`
  and MCP `browser_status` carry a `hidden` or `no-frame` note for a route
  tested on a page that was not being painted.
- `rahti::browser` reads native-picker state: `is_open(selector)`,
  `show_picker(selector)`, and `expect_animation_frame()`. "Changing When a
  Picker Opens or Closes" in `pulsepoint-web-apis.md` is the supported
  pattern, with its test.
- `cargo rahti check` adds a `picker-untested` note for native-picker
  behaviour no test reads.
- The build-output sweep removes the build directories of dependency
  versions `Cargo.lock` no longer names, on the first restart after an
  upgrade. `restart` and `status` add a `build-output` note past
  `buildOutput.warnAtGiB`, 5 GiB by default.
- `cargo rahti upgrade` ends with the changes to act on and the files that
  use them.
- `stability.md` and this document.

## 0.0.107

### Breaking

- A `{…}` binding spread with `@{..bindings}` in a block that has a
  `<script>` is a prop of the component. This release made it so below the
  root, and 0.0.110 on the root as well. The caller's scope evaluates it,
  the element is given `pp.props.name`, and a handler arrives as a function.
  The spread is written as a plain name and the block's root is an element.
  A handler the component writes for the same event goes after the spread
  and calls the caller's as `pp.props.onchange?.(event)`. See "Passing
  everything to the input" in `rendering-and-components.md`.

### Changed

- PulsePoint renders a state change that follows an `input` or `change`
  event without waiting for an animation frame, so a page that is not being
  painted still updates its bindings.

## 0.0.106

### Breaking

- A value binding spread with `@{..bindings}` below the root of a block that
  has a `<script>` is refused at render, and the `pp-pass` relay that carried
  it is removed. 0.0.107 accepts that spread as a prop; write the form its
  entry names.

## 0.0.105

### Breaking

- A handler spread with `@{..bindings}` onto an element below a scripted
  root runs in the scope of whoever wrote the component's tag. A function
  the component declares under the same name is not the one called.

## 0.0.104

### Breaking

- A value binding spread with `@{..bindings}` below the root of a scripted
  block is carried by the runtime, and the generated `fwd-*` props that
  carried it are gone. 0.0.107 replaced this with props; write the form its
  entry names.
- `cargo rahti check` fails on client code written twice,
  `RAHTI_DUPLICATE_CLIENT_CODE`: a script function, or a block of markup with
  its handlers, that a second template repeats. See "Shared Client Helpers"
  in `pulsepoint.md`.
- `cargo rahti fmt` formats `html!` markup after rustfmt, and `cargo rahti
  check` fails on a file it would change. See "Formatting authored markup" in
  `configuration-and-tooling.md`.

## 0.0.102

### Breaking

- The error a `try` around `pp.rpc` catches is typed: its `errors` is
  `Record<string, string[]>`. A script that gave a string state
  `failure.errors?.field` is a type error, and reads the first message as
  `failure.errors.field?.[0]`. See "Typed Scripts" in `pulsepoint.md`.

## 0.0.98

### Breaking

- The root `not-found.rs` is rendered under the auth guard. An unknown URL
  beneath a private route sends a signed-out visitor to sign in, where it
  answered 404 to everyone. See "Reading the session" in `authentication.md`.
- Fragment-rooted (`<>…</>`) children written between component tags read the
  scope of the component that finally places them with `@{children}`, where
  the documents said they read the block that writes them. See "Names a
  Block Can Read" in `pulsepoint.md`.
- An rpc POST to a page that declares no rpc answers 404, where it answered
  405, in an application that has an `#[rpc]` anywhere. See "Client Options"
  in `rpc-and-uploads.md`.
