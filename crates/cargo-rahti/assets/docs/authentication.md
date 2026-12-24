# Authentication

`rahti::auth` provides two things: a **signed session cookie**, and a
**policy** that says which URLs require one. Users, passwords, registration,
password resets, roles, and permission data belong to the application.

There is deliberately no OAuth provider, no user table, and no role system in
the authentication module. `rahti` has no database dependency and never sees
a password. For action and resource checks, use the separate generic ability
gate described in `authorization.md`.

## Ownership

| Piece | Owner |
| --- | --- |
| Session cookie, encode/decode, expiry | `rahti::auth` |
| Route guard and redirects | `rahti::auth_guard()`, installed by generated code |
| `#[rpc(auth)]` | `rahti-macros` |
| Which routes are private | the application, in `src/auth.rs` |
| Users, hashing, sign-up rules | the application |
| Named abilities and typed resource policies | the application, through `rahti::authorization` |

The application half is `src/auth.rs` — the policy and the password check —
plus whatever the application builds around it: a `user` entity and its
migration, a sign-in page, and the private pages the policy protects.

## The session

One cookie:

```text
rahti_session = <base64url(payload)>.<base64url(hmac-sha256(payload))>
```

The payload is `{"user": <whatever you signed in>, "exp": <unix seconds>}`.

- **Signed, not encrypted.** Anyone holding the cookie can read the payload.
  Put an id and the handful of fields the UI needs in it. Never a hash, a
  token, an email verification state you rely on, or anything you would not
  show the user.
- **Stateless unless recorded.** With no session store, nothing is stored
  server-side, so nothing can be revoked: a cookie is valid until it expires.
  Keep `validity` short, or record sessions; see "Revocable Sessions".
- **`HttpOnly`, `SameSite=Lax`, `Path=/`,** and `Secure` outside development.
  Unlike the CSRF cookie, nothing in the browser reads this one.
- **Expiry is checked on the server** from the payload, not from `Max-Age`.

## Environment

Three variables, read by `rahti::auth` from the environment or from `.env`. A
real environment variable always wins over the file.

| Variable | Required | Default | What it is |
| --- | --- | --- | --- |
| `AUTH_SECRET` | in production | a per-process random key | the HMAC signing key |
| `AUTH_COOKIE_NAME` | no | `rahti_session` | the cookie's name |
| `SESSION_LIFETIME_HOURS` | no | `1` | how long a session lasts |

`rahti::auth::SECRET_ENV`, `COOKIE_ENV` and `LIFETIME_ENV` are these three
names, for code that has to say which one is missing.

`cargo rahti new` generates the first two per project and writes them to
`.env`, so no two Rahti applications share a signing key or a cookie name. It
writes them whether or not the project has a database — `AUTH_SECRET` is not a
database setting. The same file sets `SESSION_LIFETIME_HOURS="8"`, so a
scaffolded application's sessions last eight hours; the framework default of
one hour applies when the variable is absent or empty.

### `AUTH_SECRET`

**In production, missing or placeholder means the server refuses to start.**
Not a warning: a process that keeps going has signed every session with a key
that is either in somebody's git history or different on each instance, and
nothing about it looks broken until it is. `change-me`, `changeme`, `secret`
and friends are recognized as placeholders, and anything under 16 characters
is rejected as too short to be a key.

**In development it falls back**, inventing a key and warning. A fresh clone
runs with no setup; the cost is that everyone is signed out on restart and a
second instance rejects the first's cookies.

"Production" is the absence of development mode: `RAHTI_DEV`, or a release
build when it is unset. A release-mode test run therefore needs the variable
set, the same as a deployment does.

The refusal only applies to an application that asked for auth by calling
`configure(AuthSettings::from_env())`. A project that never configures a policy
has no private routes and no sessions, and is not killed over a key it was
never going to use.

Generate one with:

```bash
openssl rand -base64 32
```

### `AUTH_COOKIE_NAME`

Validated as an RFC 6265 token: letters, digits, and ``-_.~!#$%&'*+^|` ``.
Anything else is refused at startup rather than passed through, because both
ways it fails are silent. A `Cookie` header is split on `;` and `=`, so a name
carrying either is written but can never be read back — every sign-in appears
to succeed and nobody stays signed in — and a `;` additionally injects whatever
follows it as a cookie attribute.

Not a credential — it is the project's identity under a shared parent domain.
`a.example.com` and `b.example.com` both write cookies to `.example.com`, so
two apps sharing a cookie name overwrite each other's sessions. Generated per
project so that case is handled before anyone runs into it, and the same name
has to be used everywhere that project runs: it is one value the deployment
copies from development rather than invents.

### `SESSION_LIFETIME_HOURS`

The only one of the three that is ordinary configuration. A whole number of
hours, greater than zero and at most 87600 (ten years). An empty value means
the default. `AuthSettings::from_env()` refuses a value that is present but
unreadable — `SESSION_LIFETIME_HOURS=24h` — rather than defaulting it: falling back
to one hour would sign people out all day for no visible reason, and there is
no environment in which a typo here is what someone meant.

### `.env`

`cargo rahti new` writes one `.env`, with this project's generated key and
cookie name in it, and git ignores it. Nothing is committed in its place — a
signing secret in git is not a secret. The three variables above are the whole
authentication list; the same file also documents non-authentication runtime
overrides. The reference is this section and the environment reference at
<https://rahti.tsnc.tech/docs/environment>.

That means a fresh clone has no `.env` at all. In development it still runs —
`AUTH_SECRET` is invented and warned about — and before it is deployed the
three values are written by hand or set in the environment. `AUTH_COOKIE_NAME`
is the one that has to be carried over rather than made up again.

`.env` is not tracked in the scaffold ledger, so `cargo rahti upgrade` never
rewrites it — it only ever adds a `DATABASE_URL` above what is already there,
and only when the project gains a database. That is what protects your
credentials from an upgrade.

`.env` is read by `rahti::load_env()`, which `AuthSettings::from_env`,
`AppTime::from_env`, `rahti::listen`, `rahti::app_url`, and the application's
`db::connect_if_configured` call. It is idempotent, so none of them has to know
which ran first, and a project without a database still reaches its variables.

## The policy

`cargo rahti new` writes no `src/auth.rs` and installs no policy:
`initialize_application` in `src/lib.rs` carries the `configure` lines as
comments, and until a policy is installed no route is private. To turn
authentication on:

1. Create `src/auth.rs` with a `pub fn settings() -> AuthSettings` (below).
2. Declare `mod auth;` in `src/lib.rs`.
3. In `initialize_application`, before `routes::router()` is called, write:

   ```rust
   rahti::auth::configure(auth::settings());
   ```

4. Install the same policy inside `setup()` in `src/tests/support.rs`; see
   "Testing" below.

`AuthSettings::from_env()` supplies the defaults; name only what differs. The
defaults are `private_routes` empty, `public_routes` `["/"]`, `auth_routes`
`["/signin", "/signup"]`, `signin` `"/signin"`, `after_signin` and
`after_signout` `"/"`, and `all_private` and `sliding` `false` — an application
whose sign-in page is not `/signin` sets both `signin` and `auth_routes`.

```rust
use crate::rahti::auth::AuthSettings;

pub fn settings() -> AuthSettings {
    AuthSettings {
        // Fixed lifetime. Set true to refresh the expiry on each
        // authenticated request and make it an idle timeout.
        sliding: false,
        private_routes: vec!["/account".to_string()],
        auth_routes: vec!["/signin".to_string()],
        after_signin: "/account".to_string(),
        after_signout: "/".to_string(),
        signin: "/signin".to_string(),
        ..AuthSettings::from_env()
    }
}
```

Keep `sliding` explicit in the application policy: `false` gives every
session the fixed lifetime from `SESSION_LIFETIME_HOURS`; `true` makes that
lifetime an idle timeout. The guard performs the refresh automatically on
authenticated requests — application handlers do not call a separate refresh
function.

| Field | Meaning |
| --- | --- |
| `secret` | HMAC key. `AUTH_SECRET`, or a per-process random one. |
| `cookie` | Cookie name. `AUTH_COOKIE_NAME`, default `rahti_session`. |
| `validity` | Session lifetime. `SESSION_LIFETIME_HOURS`, default one hour. |
| `sliding` | Re-issue on every authenticated request, making `validity` an idle timeout. Off by default. |
| `all_private` | Protect everything except `public_routes` and `auth_routes`. |
| `private_routes` | The routes that need a session. Read only when `all_private` is off. |
| `public_routes` | The exceptions. Read only when `all_private` is on. |
| `auth_routes` | Sign-in and sign-up: public, and redirected away from once signed in. |
| `signin` | Where a signed-out visitor to a private route is sent, with `?next=`. |
| `after_signin` | Default landing route. |
| `after_signout` | Where signing out lands. |
| `sessions` | A session store, which makes sessions revocable. `None` by default. |

Two ways round, and the choice is the application's:

- **Mostly public** — leave `all_private` off and list `private_routes`.
- **Mostly private** — set `all_private` and list `public_routes`.

`auth_routes` is never private under either mode. A login you must be logged in
to reach is a locked-out application.

In a localized application these paths stay application-relative: `/account`
matches `/en/account` and `/es/account`. The guard removes the active locale
before policy matching and adds it to configured sign-in and landing targets
on redirects, on a URL without a locale too when the target is served only
under `[locale]`. The concrete `next=` URL retains its locale. See
`localization.md`.

### How a route is matched

A listed route **covers its subtree**: `/account` protects `/account/billing`
and everything below it. `/` is the exception — it covers only itself, or
listing it as public would make the whole application public.

Segments may be written either the way the file tree writes them or the way
`src/routes.rs` writes them:

| Meaning | File-tree form | Axum form |
| --- | --- | --- |
| One dynamic segment | `/customers/[id]` | `/customers/{id}` |
| One or more | `/posts/[...id]` | `/posts/{*id}` |
| Zero or more | `/docs/[[...slug]]` | — |

A trailing slash is not a different route.

The policy answers the guard's question for any path, so a test or a handler
asks it rather than matching paths itself:

```rust
// The policy above: private_routes ["/account"], the default auth_routes.
let policy = rahti::auth::settings();
assert!(policy.is_private_route("/account/billing"));
assert!(policy.is_auth_route("/signin")); // a sign-in page is never private
assert!(!policy.is_public_route("/account"));
```

`is_public_route` and `is_private_route` read the lists as the table above
says: `is_private_route` is `false` for a sign-in page, and otherwise reads
`public_routes` when `all_private` is on and `private_routes` when it is off.
A request's path is compared as the router reads it: an escaped letter,
`/%61ccount`, and a locale in any case, `/ES/account`, are the route they lead
to. Write a route in the lists as its page is named, `/área`, not escaped.

## The guard

`rahti::auth_guard()` is installed by generated code as the outermost layer of
every page group, every `route.rs` group, and the rpc router — inside only
locale resolution, when the project configures `i18n`. The WebSocket router
carries the same guard itself. It is not
installed over `public/`: a stylesheet needs no session, and an all-private
application whose stylesheet redirected to the sign-in page would render that
page unstyled.

The layer is always generated. An application that never calls `configure` gets
the default policy, under which nothing is private, and pays one absent-cookie
lookup.

Per request, in order:

1. Decode and verify the cookie; discard it if expired. With a session
   store, also discard it unless the store still holds that session.
2. **RPC calls** (a request carrying the `X-PP-Function` header, which
   `pp.rpc` sends) on a private route with no
   session get `401` with `{"error": …}` — never a redirect, because `fetch`
   would follow it and hand the sign-in page's HTML to a caller expecting JSON.
3. **Navigations** to an auth route while signed in redirect to `?next=`, or to
   `after_signin`.
4. **Navigations** to a private route with no session redirect to
   `<signin>?next=<target>` with `303`. `<target>` is the request's path and
   query string, percent-encoded: `/account?tab=billing` becomes
   `?next=/account%3Ftab%3Dbilling`.
5. Otherwise the handler runs, inside a task-local session scope.
6. On the way out, whatever `sign_in` or `sign_out` asked for is written as a
   `Set-Cookie`, and recorded in or removed from the session store.

## Reading the session

Handlers take no framework state, so the session is reached by calling a
function — the same shape as `crate::db::db()`.

```rust
rahti::auth::is_authenticated() -> bool
rahti::auth::session()          -> Option<Session>
rahti::auth::user::<T>()        -> Option<T>   // T: DeserializeOwned
rahti::auth::sign_in(&value)                   // value: Serialize
rahti::auth::sign_in_as(subject, &value)       // subject: ToString
rahti::auth::sign_out()
rahti::auth::revoke_sessions(subject).await -> Result<u64, SessionStoreError>
rahti::auth::require()          -> Result<Session, Response>
```

A `Session` is read with `user() -> &serde_json::Value`,
`user_as::<T>() -> Option<T>`, `expires_at() -> u64` (unix seconds), and
`id() -> Option<&str>`, the id a session store holds it under.

`sign_in` and `sign_out` do not write headers. They record what the guard
should do, and the guard does it as the response leaves — so they are callable
from a page, an rpc, or a `route.rs` handler, and the caller returns whatever
it was going to return.

A response the guard sends for a request that carried a session, or that
signs in or out, is marked as that browser's alone: `Cache-Control: private,
no-cache` unless the handler set a `Cache-Control` of its own, and
`Vary: Cookie`. A shared cache — a proxy, a CDN — then never hands one
visitor's page to another. An anonymous response carries neither header, so a
public page stays cacheable.

The root `not-found.rs` is rendered under the guard too, so a signed-in
visitor's 404 page reads their session and its layout shows them signed in.
The route policy applies to it like any other path: an unknown URL beneath a
private route sends a signed-out visitor to sign in, as the private page it
might have been would.

Outside a request — a unit test — the session **reads** as `None` rather
than panicking. **Writing** there is reported as an error to
`.rahti/dev.log`: with no guard above the caller there is no response for the
cookie to be written to, so `sign_in` would return normally and leave the
visitor anonymous. The same applies to a spawned task, which outlives the
request that started it — call `sign_in` from the handler, not from work it
kicked off. A `#[socket]` handler can read the session, but it has no response
to carry a cookie: `sign_in` and `sign_out` there write none.

### Read the installed policy, not a rebuilt one

`rahti::auth::settings()` returns the policy `configure` installed. The
application's own `auth::settings()` in `src/auth.rs` *builds* one. Call the
builder once, during application initialization; read the installed one
everywhere else.

They are only the same object as long as nobody adjusts the policy before
installing it — and the builder goes through `AuthSettings::from_env`, which
refuses to start a release build on a bad `AUTH_SECRET`. A request handler is
no place to call something that can exit the process.

Reading the session costs nothing and hits no database, which also means it is
only as fresh as the last `sign_in`. Load the row when the value has to be
current, and call `sign_in` again after changing anything the payload carries.

## Protecting an RPC

```rust
#[rpc(auth)]
pub async fn rename(name: String) -> rahti::Result<SessionUser> { … }
```

`auth` is the only argument `#[rpc]` accepts. The check runs before the payload
is read and answers `401` with `{"error": …}` — the shape `pp.rpc` already
throws on, so the client needs no special case. The CSRF check runs earlier,
in the router's outer `rahti::csrf` layer, before the session guard: a call
without a valid token is answered `403` before `#[rpc(auth)]` is consulted.

**A route guard is not a substitute.** The guard decides who may load a page;
an rpc is a POST anyone can send, and a session that expires while a page is
open still has to be refused. Mark every rpc that reads or writes something
private, whether or not its page is listed in `private_routes`.

The identity comes from the session, never from the payload:

```rust
#[rpc(auth)]
pub async fn rename(name: String) -> rahti::Result<SessionUser> {
    // `SessionUser` is the application's own type: what `sign_in` was given.
    let signed_in = rahti::auth::user::<SessionUser>().expect("`#[rpc(auth)]` answered");
    // …operate on signed_in.id. An `id` parameter would let anyone
    // rename anyone.
}
```

`#[rpc(auth)]` registers under the same name and is dispatched identically.
The generated manifest marks the name in the route's `authRpcs` list (or sets
`auth: true` on a component RPC) so development tooling can report the
requirement. The generated router still enforces it at request time.

## Redirect safety

`?next=` arrives in a URL anyone can write, so it is checked in two places and
is never echoed back as it arrived:

- `rahti::auth` normalizes it before redirecting to it.
- The sign-in page checks it again before answering with it, because the
  value it echoes is the one that reaches the browser. That check is
  application code in the sign-in page; `rahti::auth` exports no function
  for it.

A scheme, a host, a protocol-relative `//host`, a backslash, or any control
character or whitespace (a browser drops a tab or newline from a URL, which
turns `/<tab>/host` into `//host`) falls back to the configured default. The check reads the whole target, so a `next` whose
query string contains `://`, a backslash, or `%2f%2f` falls back as well. Never build a redirect target from an unchecked request
parameter.

### PulsePoint's half of `?next=`

`?next=` is a shared convention, not a Rahti invention: the bundled PulsePoint
v2 runtime — `public/js/pp-reactive-v2.min.js` — knows the parameter by name
and completes it on the client. Two behaviours matter here:

- A server redirect target is accepted only when it is same-origin, and is kept
  whole: path, query and fragment.
- During an SPA navigation, when the response was redirected and the target
  carries a `next` parameter, the runtime **appends the original fragment to
  `next`**.

That last part is the piece the server cannot do. A browser never sends the
fragment, so an SPA click on `/account#billing` reaches Rust as `/account`, and
the guard can only write `?next=/account`. The runtime re-attaches `#billing`,
so the URL becomes `/signin?next=%2Faccount%23billing` and the visitor lands back
on the exact place they were headed.

The two halves are complementary — the runtime never *creates* `?next=`, it only
enriches one the server produced. Removing the server half would leave that
client behaviour with nothing to act on.

Verified round trip, signed out:

```text
SPA click /account#billing
  -> 303 Location: /signin?next=/account        (rahti::auth_guard)
  -> /signin?next=%2Faccount%23billing          (the runtime adds the fragment)
  -> sign in
  -> /account#billing
```

This is why the sign-in page's own `next` check must accept a `#` in the
value: by the time it comes back, the client has put one there.

## Passwords

Application-owned, in `src/auth.rs`. What a sound implementation looks like:

- argon2id with a fresh random salt per user, stored as a PHC string.
- A length floor and nothing else. Composition rules make passwords harder to
  remember and barely harder to guess.
- One error message for "no such user" and "wrong password", **and** a hash
  verified against a constant even when there is no user. Both are the same
  defence: a sign-in that fails faster or differently for an unknown address
  enumerates your users for whoever asks.
- Emails normalized before they are stored or looked up, with a unique index in
  the migration — the application's duplicate check is for the readable error;
  the constraint is what makes it true under a race.
- A wire type (a `SessionUser`) with no field for the hash, so what may leave the
  server is answered by a type rather than by care.
- Hashing off the request's thread, a few at a time. One argon2id hash is
  tens of milliseconds of processor and 19 MiB of memory, and an `async fn`
  that computes it after a query also holds that query's connection, on
  SQLite the only one: every query in the application waits for every sign-in:

  ```rust
  use tokio::sync::Semaphore;

  /// At most four at once: 76 MiB, however many sign in.
  static HASHING: Semaphore = Semaphore::const_new(4);

  async fn verified(password: String, stored: String) -> Result<bool> {
      let _turn = HASHING.acquire().await?;
      Ok(tokio::task::spawn_blocking(move || verify_password(&password, &stored)).await?)
  }
  ```
- A per-account attempt budget, spent before the hash is checked:
  `rahti::rate_limit::Budget`, keyed by the normalized email, so guessing one
  account's password is slow from any number of addresses. See "Per-key
  budgets" in `rate-limiting.md`.

## Revocable Sessions

A signed cookie proves a session was issued. It cannot say the session is
still wanted, so a copy taken before sign-out keeps working until it expires.
Recording sessions closes that. In a project with a database:

```bash
cargo rahti generate session-store
```

This writes three application-owned files, declares `pub mod session_store;`
in `src/lib.rs`, and adds the store to the `AuthSettings` in `src/auth.rs`
when that file ends its literal with `..AuthSettings::from_env()`:

| File | Purpose |
| --- | --- |
| `src/session_store.rs` | `SeaSessionStore`, the adapter |
| `src/models/session.rs` | the `session` table's entity |
| `src/migrations/m…_000003_create_session.rs` | the migration that creates it |

The generator refuses a project with no `db` object in `rahti.config.json`
and overwrites nothing. Apply the migration, and make sure the policy carries
the store:

```rust
AuthSettings {
    sessions: Some(std::sync::Arc::new(crate::session_store::SeaSessionStore)),
    ..AuthSettings::from_env()
}
```

Sign in with the account's stable id as the subject, so the account's
sessions can be found again:

```rust
rahti::auth::sign_in_as(account.id, &account);
```

What a store changes:

- **A session is a row.** The cookie carries a random session id beside the
  payload: `{"user": …, "exp": …, "sid": "…"}`. The row holds the id, the
  subject, and the expiry, never the payload.
- **Every request with a session cookie costs one lookup.** The guard asks
  the store whether that id is still held. A request with no cookie costs
  nothing.
- **Signing out ends the session everywhere.** `sign_out` deletes the row, so
  a copy of the cookie is refused on its next request.
- **An account can be signed out of every device.**
  `rahti::auth::revoke_sessions(account.id.to_string()).await` deletes every
  session started with `sign_in_as` for that subject and returns how many.
  Call it after a password change, and when an account is disabled. It
  includes the caller's own session; also call `sign_out()` to clear that
  cookie in the same response. Without a store it returns an error rather
  than a count of zero.
- **Signing in again replaces the session.** A handler that calls `sign_in_as`
  for a visitor who already has a session, to re-sign a changed payload, gets
  a new id, and the old one is deleted.
- **A store that cannot answer means signed out.** A failed lookup is logged
  under the `auth` target and the request is treated as anonymous. A sign-in
  whose row cannot be written sets no cookie. A database outage therefore
  signs visitors out; it never lets an unverifiable cookie through.
- **A cookie with no session id is refused.** A cookie signed while no store
  was installed carries none, so it is refused once a store is installed.
- **A sliding session keeps its id.** The refresh moves the row's expiry.
- **Expired rows are deleted** at most once an hour per process, on a sign-in.

`sign_in`, with no subject, still records the session and `sign_out` still
revokes it; only `revoke_sessions` cannot find it.

A WebSocket conversation is checked once, at its handshake. Revoking a
session does not close a socket that is already open.

Add a test that holds the adapter to the contract:

```rust
#[tokio::test]
async fn the_session_store_keeps_the_contract() {
    setup().await;
    rahti::auth::conformance(&crate::session_store::SeaSessionStore).await;
}
```

The contract may share its table with tests that sign in at the same time:
its rows expire in 2100, and its own purge runs at a time in 1970. A failure
begins `session store contract:` and names the rule that broke.

`setup().await` comes first: the contract asks a working store, so the
database is connected and migrated before the call. Without it the test
fails with `session store contract: the store cannot be asked anything`,
and that message carries the store's own error.

`rahti::auth::SessionStore` is a small trait, and `sessions` takes any
implementation that is `Debug + Send + Sync + 'static`. Each method returns a
`SessionStoreFuture`, a boxed future of `Result<T, SessionStoreError>`, and
every time is Unix seconds:

| Method | Does |
| --- | --- |
| `insert(SessionRecord)` | records a session that was just started |
| `is_live(id, now) -> bool` | whether `id` is recorded and `now` is before its expiry |
| `extend(id, expires)` | moves a recorded session's expiry; an unrecorded id stays unrecorded |
| `revoke(id)` | forgets one session |
| `revoke_subject(subject) -> u64` | forgets every session of that subject, returning how many |
| `purge(now) -> u64` | deletes sessions whose expiry is at or before `now`, returning how many |

A `SessionRecord` is `{ id: String, subject: Option<String>, expires: u64,
created: u64 }`. Build a failure with `SessionStoreError::new(message)`; the
message enters diagnostics, so it never carries a session id or a connection
string. `MemorySessionStore::new()` is the reference implementation and a
test double; it forgets everything when the process ends.

## Testing

Inside `setup()` in `src/tests/support.rs`, install the same policy
`initialize_application` installs:

```rust
rahti::auth::configure(crate::auth::settings());
rahti::authorization::configure(crate::auth::authorization());
```

Without it a suite exercises private routes that nothing protects. A suite
that signs in and then calls a protected rpc needs to carry both cookies —
the session and the CSRF token — from one response to the next request, the
way a browser would. `rahti::testing::Client` does that: keep one for the
test, sign in through it, and every later request carries the session.

```rust
let mut browser = rahti::testing::Client::new(crate::routes::router());
let credentials = r#"{"email":"ada@example.test","password":"correct horse battery"}"#;
let signed_in = browser.rpc("/signin", "sign_in", credentials).await;
assert_eq!(signed_in.status, StatusCode::OK, "{}", signed_in.body);

let account = browser.get("/account").await;
assert_eq!(account.status, StatusCode::OK);
```

An rpc sent without the CSRF cookie and its matching `X-CSRF-Token` header is
refused with `403`, not `401`. See `testing.md`.

## What is not here

- **OAuth providers.** No Google, no GitHub, no provider abstraction.
- **Built-in roles or a permissions table.** `rahti::auth` only knows whether
  a call has a session. Anything finer is a named ability or resource policy
  the application defines through `rahti::authorization`; see
  `authorization.md`.
- **Remember-me, refresh tokens, device lists, MFA.**
