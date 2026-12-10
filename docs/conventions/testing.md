# Testing Conventions

Every Rahti application starts with a working, area-organized test suite:
`cargo rahti new` writes a collector, a shared request harness, and the first
page and RPC test modules under `src/tests/`. Grow that suite with the
application — a feature is not finished until a test drives it the way a
browser would.

Run it with:

```text
cargo test
```

## Where Tests Live

- `src/tests/` holds the application's tests, grouped by cohesive area rather
  than one file per individual test. `src/lib.rs` includes one collector:

  ```rust
  #[cfg(test)]
  #[path = "tests/mod.rs"]
  mod app_tests;
  ```

  `src/tests/mod.rs` declares the area modules, while `support.rs` owns only
  the setup and request helpers genuinely shared by several areas:

  ```text
  src/tests/
  ├── mod.rs
  ├── support.rs
  ├── pages.rs
  ├── rpc.rs
  ├── browser.rs   # the page in a real browser, after PulsePoint has run
  └── database.rs  # only when the project has a database
  ```

  A file under `src/tests/` runs only when a `mod` line declares it: one
  that no module declares is not compiled, its tests never run, and the
  suite passes with the count it had before. `cargo rahti check` fails on
  such a file (`test-not-compiled`) and names the `mod` line to add.

  The files remain modules in one library test binary. They retain
  crate-private access, share one-time setup, and do not relink the
  application once per area. Keep feature-specific helpers in their area
  file so `support.rs` does not become another oversized test file.

- A small unit test may sit beside the code it tests in an ordinary
  `#[cfg(test)] mod tests` block, as anywhere in Rust.

`src/tests/` rather than a root `tests/` directory, on purpose. The
application's startup lives in `src/lib.rs` so an optional native package
can call it, and its tests need crate-internal access — `crate::db`,
`crate::auth::settings()`, modules the library does not export. A root
`tests/` directory sees only public API, and every file there is a separate
test binary that links the application again. One module inside the library
sees everything and builds once.

`src/tests/` is not a route segment: it sits outside `src/app/`, so the
router never sees it.

## Running a Focused Area

The collector gives every test a module-qualified name. Run one area without
running the rest of the application suite:

```text
cargo test --lib app_tests::rpc
```

Run one test exactly when diagnosing a single behavior:

```text
cargo test --lib app_tests::rpc::the_rename_rpc_answers -- --exact
```

Splitting files organizes source and produces stable area filters; it does
not create process isolation. The modules still share globals, database
connections, and parallel test execution inside the same binary.

## Driving the Router

No server starts and no port binds. `crate::routes::router()` is the same
`axum::Router` the binary serves, and `rahti::testing::Client` sends requests
through it the way a browser would: it keeps every cookie a response sets,
drops every cookie a response clears, and sends what it holds with the next
request. The scaffolded `src/tests/support.rs` gives the suite three helpers
built on it:

```rust
pub(super) use axum::http::StatusCode;
pub(super) use rahti::testing::Client;

/// A browser over the real router, with nothing in it yet.
pub(super) async fn browser() -> Client {
    setup().await;
    Client::new(crate::routes::router())
}

/// GET a URL, as a fresh browser.
pub(super) async fn get(url: &str) -> (StatusCode, String) {
    let res = browser().await.get(url).await;
    (res.status, res.body)
}

/// Call an `#[rpc]` the way the browser does, as a fresh browser.
pub(super) async fn rpc(url: &str, name: &str, payload: &str) -> (StatusCode, String) {
    let res = browser().await.rpc(url, name, payload).await;
    (res.status, res.body)
}
```

`get` and `rpc` start from an empty browser each time. A test whose requests
build on one another — sign in, then load a private page — keeps one
`browser()` for the whole test. `Client` answers with a
`rahti::testing::Response`: `status`, `headers`, the `body` as text, and
`location()` and `json()` to read a redirect and a JSON body. `get(url)`,
`rpc(url, name, payload)`, and `send(request)` for any other method or header
are its requests; `cookie(name)`, `set_cookie`, and `remove_cookie` read and
change what it holds. Every request carries `Host: 127.0.0.1:3000` unless
`.host(…)` names another.

`setup()` is the suite's one-time installation, guarded by a
`tokio::sync::OnceCell` so the first request performs it and the rest wait.
Call it from the request helpers rather than from each test: a page is
often reached by tests that are not about what the setup installs, and a
handler that panicked for want of it would fail them for the wrong reason.

## Installing What Startup Installs

The suite builds `crate::routes::router()` itself and never calls
`initialize_application`. Whatever that function installs for the whole
process is therefore missing from every test unless `setup()` installs it
too, and nothing says so: the router runs on the framework's defaults, the
tests pass, and they tested a different application from the one that ships.

| Installed at startup with | Without it, a test runs with |
| --- | --- |
| `rahti::auth::configure` | no private routes: every page loads signed out |
| `rahti::authorization::configure` | no abilities: every `authorize` call is refused |
| `rahti::security::configure` | the default headers and Content Security Policy |
| `rahti::request_pipeline::configure` | no application middleware |
| `rahti::rate_limit::configure` | the default request budget |
| `rahti::observability::configure` | the default logging, and no readiness checks of the application's |
| `rahti::cache::configure` | the in-memory cache store |
| `rahti::time::configure` | UTC, whatever `APP_TIMEZONE` says |

A browser test is usually the first to notice. An application that widened
its Content Security Policy for a worker or a vendor SDK, and tests under
the default one, fails there with the browser's own words:

```text
Creating a TrustedTypePolicy named 'workers' violates the following Content
Security Policy directive: "trusted-types pulsepoint".
```

The rule: **`setup()` installs every process-wide policy
`initialize_application` installs.** Keep the two from drifting by writing
those installs once, in a function of `src/lib.rs` that both call:

```rust
// src/lib.rs

/// Every process-wide policy this application installs. Called by
/// `initialize_application` and by the test suite's `setup()`.
pub(crate) fn install_policies() -> Result<(), StartupError> {
    let app_time = rahti::time::AppTime::from_env()
        .map_err(|error| StartupError::new("timezone", error.to_string()))?;
    rahti::time::configure(app_time);

    rahti::auth::configure(auth::settings());
    rahti::authorization::configure(auth::authorization());
    // `security_headers()` is this application's own function: the
    // `SecurityHeaders` it serves, built as `security-middleware.md` shows.
    rahti::security::configure(security_headers());
    Ok(())
}

pub async fn initialize_application() -> Result<ApplicationRuntime, StartupError> {
    // The database connection goes here, when the project has one.

    install_policies()?;
    rahti::jobs::Jobs::new().install();

    Ok(ApplicationRuntime {
        router: routes::router(),
        host: routes::HOST,
        port: routes::PORT,
    })
}
```

```rust
// src/tests/support.rs

pub(super) async fn setup() {
    static READY: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();

    READY
        .get_or_init(|| async {
            // The test database goes here, when the project has one; see
            // "Testing Against the Database".

            crate::install_policies().expect("the application's policies");
        })
        .await;
}
```

List in `install_policies` only what the application installs: a project
with no `src/auth.rs` has no auth lines, and one that keeps the default
headers has no `security::configure`. When a later change adds a `configure`
call to startup, add it to this function and the tests have it.

Three things stay out of the shared function, because a test wants its own:

- **The database connection.** The application connects to `DATABASE_URL`;
  the suite connects to a file it deletes on the way in.
- **The job queue.** `Jobs::install` starts its workers on the runtime that
  calls it, and every `#[tokio::test]` has a runtime of its own. A test of a
  job calls the job function directly, or installs a queue inside that test.
- **The router.** Each helper builds one after `setup()` has run, which is
  the order the request pipeline needs: a router reads the installed
  middleware when it is built.

Every `configure` replaces what was installed before it, so a test that
needs a different policy, such as a rate limit of two requests, installs
its own and then affects every test running beside it in the same binary.
Give such a test a policy that harms nothing else, or restore the
application's with `crate::install_policies()` before it ends.

## Testing a Page

Assert the status and a fragment the page must render, not the whole
document — a test that snapshots every byte fails on every unrelated edit:

```rust
#[tokio::test]
async fn the_dashboard_renders() {
    let (status, body) = get("/dashboard").await;

    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("<h1"), "{body}");
}
```

A URL no `page.rs` claims answers with the 404 page and
`StatusCode::NOT_FOUND`; that is worth one test so a routing mistake is
caught as a wrong status rather than a missing page.

Rendering a page also tells whether a binding in it will throw in the
browser for want of its name. A template built on its own, in a `let` or a
function, reads the scope of the block that renders it, and Rahti follows it
there in a test build; `rahti::testing::render_errors()` lists what it
found, each with the `route`, the `file.rs:line` the binding is written
`at`, and the `message` (`RAHTI_UNSCOPED_BINDING`). Tests share a process,
so read the route the test asked for:

```rust
#[tokio::test]
async fn the_dashboard_binds_only_names_it_can_read() {
    get("/dashboard").await;

    let errors = rahti::testing::render_errors();
    assert!(errors.iter().all(|error| error.route != "/dashboard"), "{errors:#?}");
}
```

`cargo rahti check` fails on a binding its test run rendered this way,
whether or not a test reads the list: the binding throws in the browser.

The list is empty under `cargo test --release`, which follows nothing. See
"Names a Block Can Read" in `pulsepoint.md` for what is reported.

## Testing an RPC

An `#[rpc]` is called on the URL of the page that declares it, and the call
is CSRF-protected: the page's response hands out a token cookie, and the
POST must send it back twice — as the cookie, and as the `x-csrf-token`
header. `Client::rpc` performs the browser's flow exactly: with no token yet
it GETs the page and keeps the cookie, then POSTs to the same URL with the
function's name in `x-pp-function` and the token sent both ways.

```rust
#[tokio::test]
async fn the_rename_rpc_answers() {
    let (status, body) = rpc("/settings", "rename", r#"{"name":"Ada"}"#).await;

    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Ada"), "{body}");
}
```

The scaffold's `src/tests/rpc.rs` starts with a test of the starter page's
`hello` rpc. It is the one scaffolded test about the starter page's content:
replace it with a test of your own page's rpc when you replace
`src/app/page.rs`.

Every RPC deserves at least two tests: the success, and a malformed
payload — a missing field, a wrong type — asserting the call is refused
rather than answered. A function the page does not declare answers
`StatusCode::NOT_FOUND`, and a POST that carries no token pair answers
`StatusCode::FORBIDDEN`; both are framework behavior, so one test of each
per suite is plenty.

## Testing Auth

This section applies once the application has a `src/auth.rs` and
`initialize_application` installs its policy; `authentication.md` and
`authorization.md` show both. The guard the generated router installs reads
the policy installed by `rahti::auth::configure(...)`, and handlers read the
abilities installed by `rahti::authorization::configure(...)`. The test suite
must install the same two, once, from `setup()`:

```rust
rahti::auth::configure(crate::auth::settings());
rahti::authorization::configure(crate::auth::authorization());
```

A suite that skips these lines exercises private routes that nothing
protects — every test passes, and the protection was never tested. The
scaffolded `setup()` marks where the lines go. They are two of the installs
"Installing What Startup Installs" above moves into one function shared with
`initialize_application`; write them there once the application has one.

With the policy installed, a private route with no session answers
`StatusCode::SEE_OTHER` with a `location` header pointing at the sign-in
page and carrying the original destination:

```rust
#[tokio::test]
async fn a_private_route_redirects_a_signed_out_visitor() {
    let (status, body) = get("/profile").await;

    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
}
```

An `#[rpc(auth)]` with no session is refused with
`StatusCode::UNAUTHORIZED`. A private page answers a signed-out GET with a
redirect, which hands out no CSRF token, so take the token from a page
anyone may load first; what is refused is then the missing session rather
than a missing token:

```rust
#[tokio::test]
async fn an_authed_rpc_is_refused_without_a_session() {
    let mut browser = browser().await;
    browser.get("/").await;
    let res = browser.rpc("/profile", "rename", r#"{"name":"Ada"}"#).await;

    assert_eq!(res.status, StatusCode::UNAUTHORIZED, "{}", res.body);
}
```

Signed in, the same browser carries the session to every later request:

```rust
#[tokio::test]
async fn a_signed_in_visitor_reaches_their_profile() {
    let mut browser = browser().await;
    let credentials = r#"{"email":"ada@example.test","password":"correct horse battery"}"#;
    let signed_in = browser.rpc("/signin", "sign_in", credentials).await;
    assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.body);

    let profile = browser.get("/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.body);
}
```

Test both halves for anything private: the guard decides who may load the
page, the attribute decides who may make the call, and neither substitutes
for the other.

## Testing Against the Database

A project with a database tests against a real one: SQLite in a file, with
the application's own migrations run against it, connected once for the
whole test binary from `setup()`:

```rust
let path = std::env::temp_dir().join("my-app-tests.db");
let _ = std::fs::remove_file(&path);

let url = format!(
    "sqlite://{}?mode=rwc",
    path.display().to_string().replace('\\', "/")
);
crate::db::connect_to(&url).await.expect("a test database");
crate::db::migrate().await.expect("the migrations");
```

Two rules here are load-bearing; `database.md` explains both in full:

- **A file, not `:memory:`.** The connection is a process-wide static, but
  every `#[tokio::test]` builds its own runtime and drops it when the test
  ends. An in-memory database exists only while something is connected to
  it, so it vanishes with the first test's runtime and every later test
  fails with `no such table`. The symptom is tests that pass alone and
  fail together.
- **Delete the file on the way in, not on the way out.** A test binary has
  no reliable teardown, and starting from nothing is what makes a run
  repeatable.

Because the migrations run in `setup()`, any test that touches an entity
also proves the migration creates what the entity expects — a disagreement
between the two fails on the first query.

## Browser Tests

The router tests prove what the server sends. What PulsePoint then does with
it — state, bindings, effects, the DOM a library builds, what a click or a key
press changes — happens in a browser. `rahti::browser`, behind the
`browser-test` feature, drives one: it launches the installed Chrome,
Chromium or Edge headless, speaks the DevTools protocol to it, and needs no
WebDriver, Node, or browser download. The feature is on for tests only:

```toml
[dev-dependencies]
rahti = { version = "…", features = ["browser-test"] }
```

`src/tests/support.rs` opens a page in it. `open` serves the application on
a loopback port of its own, launches the browser, and loads the URL:

```rust
pub(super) async fn open(url: &str) -> Option<rahti::browser::Browser> {
    setup().await;
    let addr = rahti::browser::serve(crate::routes::router()).await;
    let mut browser = rahti::browser::Browser::launch()
        .await
        .expect("the browser starts")?;
    browser
        .goto(&format!("http://{addr}{url}"))
        .await
        .expect("the page loads");
    Some(browser)
}
```

Browser tests live in `src/tests/browser.rs`. This one drives a page at `/`
whose button calls an rpc and shows the answer in `<p id="greeting">`; point
the selectors at the page under test.

```rust
use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn the_button_shows_the_greeting() {
    let Some(mut browser) = open("/").await else {
        return; // no browser installed: skipped, with a note on stderr
    };

    assert_eq!(browser.text("#greeting").await.unwrap(), "");
    browser.click("button").await.unwrap();
    browser
        .wait_for_text("#greeting", "Hello from Rust.")
        .await
        .unwrap();
    assert!(browser.errors().is_empty(), "{:?}", browser.errors());
}
```

A form is filled and submitted the same way, and an attribute a binding
writes is read back:

```rust
browser.fill("input[name=title]", "Write the report").await.unwrap();
browser.click("button[type=submit]").await.unwrap();
browser.wait_for_text("li:last-child .title", "Write the report").await.unwrap();
assert_eq!(
    browser.attribute("li:last-child", "data-status").await.unwrap(),
    Some("open".to_string())
);
```

A browser test takes `#[tokio::test(flavor = "multi_thread")]`: the
application is served beside the browser that loads it.

- `goto`, `click`, `double_click`, `click_at`, `move_mouse`, `press`,
  `key_down`/`key_up` (hold a key), and `type_text` produce trusted input,
  the same kind a person does.
- `click` and `double_click` scroll the matching element into view and wait
  for a stable, unobstructed centre across animation frames before sending
  input. This lets SPA scroll restoration finish without invalidating the
  click position. `click_at` uses the exact coordinates supplied by the test.
  Only the first match is tried. When it is hidden, has no size, or stays
  covered or moving, the error says how many elements the selector matches
  and, for the first three, which element each is and why it cannot be
  clicked, so narrow the selector to the one meant.
- `fill(selector, text)` clicks a field and replaces what it holds, typed as
  an input method would, so the field's `oninput` handler runs.
- `text(selector)` is the trimmed text an element shows now, and
  `attribute(selector, name)` is one of its attributes, `None` when it does
  not carry it. Both are an `Err` naming the selector when nothing matches.
- `wait_for_text(selector, text)` waits until the element shows exactly that
  text, and when it gives up says what the element showed instead. Wait for
  what an rpc or an effect changes; never read it straight after the click.
- `eval::<T>(js)` reads a value back; `wait_for(js)` polls a condition for up
  to 30 seconds and, when it gives up, names the condition and any page
  errors. `wait_for_within(js, timeout)` takes its own limit.
- `settle()` waits until every `fetch` and XHR the page sent has been
  answered and two animation frames have run since, and when it gives up
  names the requests still unanswered. An event stream and a WebSocket stay
  open and are not waited for. See "Testing an Optimistic Update" below.
- `is_open(selector)` is whether the browser reports the element open with
  `:open`: the picker of a date, time, colour or file input or of a
  `<select>`, a `<details>`, a `<dialog>`. `show_picker(selector)` opens a
  native picker the way a user's gesture allows. See "Native Pickers and
  Controls" in `pulsepoint-web-apis.md` for a test that holds a picker's
  behaviour.
- `errors()` is every console error, uncaught exception and Content Security
  Policy violation so far. End a journey by asserting it is empty: a script or
  handler the page's policy blocked fails the test there.
- `RAHTI_BROWSER` names a browser executable when the search does not find
  one. Without a browser, `launch` answers `None` and the test returns early,
  so the suite still passes on a machine that has none. Set
  `RAHTI_BROWSER_REQUIRED=1` where the browser suite must run (CI, a release
  check): a missing browser then fails the test instead of skipping it.

### Testing an Optimistic Update

A page that updates optimistically shows its guess before the server has
answered, and takes it back when the server refuses. `wait_for` on the
guessed state passes at once, so a test that waits for it and stops has not
seen the answer: it passes whether the server accepted or refused.

Wait for the answer with `settle()`, then assert what the page shows:

```rust
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_move_goes_back() {
    let Some(mut browser) = open("/board").await else {
        return;
    };

    // The server refuses this move; the card shows in "Done" for a moment.
    browser.click("#card-7 [data-move='done']").await.unwrap();
    browser.settle().await.unwrap();

    assert_eq!(browser.text("#todo .card").await.unwrap(), "Locked card");
    assert!(browser.errors().is_empty(), "{:?}", browser.errors());
}
```

- Call `settle()` after the action, before the assertion. It returns once
  no request is in flight, so the page is showing what the server decided.
- Assert the final state with `text` or `eval`, never with `wait_for`: a
  wait is satisfied by the guess.
- To prove the guess itself, `wait_for` it first and `settle()` after.
- An update that arrives later over a socket or an event stream has no
  request to wait for; wait for what it changes with `wait_for_text`.

### Adding Browser Tests to a Project That Has None

A browser test needs five things, and a project missing one of them either
does not compile or, worse, compiles and runs no browser test at all. Check
each line:

1. **The `browser-test` feature, in `[dev-dependencies]`.** Write `rahti`
   there with the same source the `[dependencies]` line uses, a version or
   a path, and the one feature:

   ```toml
   [dependencies]
   rahti = { version = "…", features = ["ws"] }

   [dev-dependencies]
   rahti = { version = "…", features = ["browser-test"] }
   ```

   ```toml
   [dependencies]
   rahti = { path = "../rahti/crates/rahti" }

   [dev-dependencies]
   rahti = { path = "../rahti/crates/rahti", features = ["browser-test"] }
   ```

   Cargo builds one `rahti` for the tests with the features of both lines,
   so `ws`, `mcp` or `a2a` need not be repeated. Without the feature the
   suite fails to compile with an `E0433` that cannot find `browser` in
   `rahti`.
2. **`mod browser;` in `src/tests/mod.rs`**, beside the other areas. Without
   it `src/tests/browser.rs` is a file nothing compiles: `cargo test` gives
   no error and its test count does not change, and `cargo rahti check`
   fails on the file no `mod` line declares.
3. **The `open()` helper in `src/tests/support.rs`**, as written above. It
   calls `setup()`, so the page is served under the policies the
   application installs.
4. **`src/tests/browser.rs`**, starting with `use super::*;`, every test
   marked `#[tokio::test(flavor = "multi_thread")]` and starting with
   `let Some(mut browser) = open("/…").await else { return; };`.
5. **A browser on the machine**: an installed Chrome, Chromium or Edge.
   Nothing is downloaded. `RAHTI_BROWSER` names an executable the search
   does not find.

Then run the area with the browser required, and read the count:

```text
RAHTI_BROWSER_REQUIRED=1 cargo test --lib app_tests::browser
```

In PowerShell, set `$env:RAHTI_BROWSER_REQUIRED = "1"` first. `running 0
tests` means step 2 is missing; a pass without `RAHTI_BROWSER_REQUIRED` may
be a skip, which prints `rahti browser test skipped` on stderr. When the
first page fails with a Content Security Policy error the application does
not show in an ordinary browser, `setup()` is missing a policy: see
"Installing What Startup Installs".

### A Hidden Page Runs No Animation Frames

A page that is not shown gets no animation frames, and nothing scheduled on
one runs there: an animation, a library's draw loop, and `click`, which
waits for a position that holds across two frames. A test of such a page
could pass on what never rendered or wait thirty seconds and time out with
no reason given. `goto` therefore ends by waiting for one animation frame,
and when none comes within five seconds it is an `Err` that says so:

```text
http://127.0.0.1:52114/ loaded, but no animation frame ran within 5s: the page is not
being painted (document.visibilityState is `hidden`), so nothing scheduled on a frame runs: …
```

`wait_for` adds the same sentence to its failure when the page stopped being
painted while it waited.

- `Browser::launch` starts a browser whose page is shown, so the suite needs
  no setup for this.
- A test never replaces `requestAnimationFrame` in the page.
- `expect_animation_frame()` runs the check again after a step that could
  hide the page.
- Any other browser an agent drives, such as an editor's preview pane, has
  the same rule and no such check: `cargo rahti status` reports a page that
  was hidden, as "A Hidden Page Runs No Animation Frames" in `diagnostics.md`
  describes.

Test a journey — sign in, act, check what the page shows — and use the
browser for what only a browser can show; keep rules and data in the router
tests, which are faster and exact.

## What a Feature's Tests Cover

`cargo rahti generate page <route> [--rpc <name>]` writes a page with its
first tests, in a module of their own under `src/tests/`: the page renders,
and the rpc answers and refuses what it cannot use. Extend that module as
the page grows.

Adding a feature means adding its tests in the same change:

- a new page: it renders, and what it renders reflects its data;
- a new `#[rpc]`: the success, and a malformed payload refused;
- anything private: the route redirects without a session, and the
  `#[rpc(auth)]` refuses without one;
- a new table: an insert and a query through the entity, which exercises
  the migration for free;
- a bug fix: a test that fails on the old behavior;
- browser behavior a person would notice — a binding that must update, a
  window that must open and close, a library's DOM surviving a re-render:
  a browser test (see "Browser Tests" above).

Read `.rahti/dev.log` when something misbehaves in the browser; see
`diagnostics.md`.
