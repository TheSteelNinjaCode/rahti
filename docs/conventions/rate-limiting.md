# Rate Limiting

Rahti applies one process-local sliding-window request budget to dynamic HTTP
traffic. The generated router installs it outside page, API, RPC, auth, CSRF,
and error work, and inside the security-header middleware. A refused request
therefore avoids application work and still receives the normal browser
security headers.

The default is **200 requests per client IP per minute** outside development
mode and 2,000 in development mode, retaining no more
than 10,000 client buckets. Defaults require no startup call.

## What is counted

Pages, API routes, RPCs, redirects, missing routes, and WebSocket handshakes
share the client's budget. So do the framework's own dynamic routes: the
client registry at its plain path `/_rahti/client.js`, which a full page load
requests in development mode, the `/mcp/` endpoint when MCP is enabled, and
the `/a2a` endpoint and its Agent Card when A2A is enabled. A request is
counted before its bearer token is checked, so guessing a token spends the
guesser's budget.
These requests are exempt:

- `OPTIONS` preflight requests;
- `/health` and `/ready`, those two exact paths;
- Rahti's `/__rahti` development subtree, the reload script included, in
  development mode only;
- an existing `GET` or `HEAD` file beneath the configured `public/` root;
- a `GET` or `HEAD` under the versioned prefix `/_rahti/v/<version>/…` that
  names an existing public file or the client registry, which is how a
  production page loads both.

Public-file exemption is based on the resolved file, not a URL extension or
directory prefix. `/css/app.css` is exempt only when that file exists beneath
`public/`; `/css/missing.css` is an ordinary limited 404, and so are
`/health/anything` and, outside development mode, `/__rahti/anything`. Decoded traversal
cannot turn a file outside `public/` into an exemption. A symbolic link
inside `public/` is followed, as the file server follows it: keep none there
that points at a file the application does not mean to serve. A path
an application route claims is never a public file, even when `public/` holds a
file of that name: the route answers it, so it is limited like the route, and
the file system is not consulted for it.

## Responses and headers

An admitted dynamic response receives:

| Header | Meaning |
| --- | --- |
| `RateLimit-Limit` | requests in the current policy |
| `RateLimit-Remaining` | requests left in the current client window |
| `RateLimit-Reset` | seconds until the oldest counted request expires |

Existing response values win. When the budget is exhausted, Rahti answers
HTTP 429 with `Cache-Control: no-store` and adds `Retry-After` with the same
reset duration. An RPC receives
the normal JSON error shape (`{"error":"…"}`), so `pp.rpc` rejects normally.
A client whose `Accept` asks for JSON receives `application/problem+json`, as
"Errors for an API client" in `error-handling.md` describes; other requests
receive a small HTML response.

## Choosing the budget

The default is a safety net sized for one person on one page. Everything a
browser asks for counts — the document, every `pp.rpc`, each WebSocket
handshake — and every client behind one address shares one bucket. Three
shapes outgrow it, and each is answered by configuration, not by an
environment variable:

- **A page that polls.** A dashboard calling `pp.rpc` every 2 seconds spends
  30 requests a minute per open tab, before anything else on the page. Prefer
  a push: a `#[socket]` is one handshake for as long as it stays open, and a
  streaming rpc is one request however long it runs. When polling is the right
  tool, poll no faster than the data changes, stop while the tab is hidden,
  and raise the budget to cover the tabs a person keeps open.
- **Several tabs.** Each open tab spends from the same bucket.
- **An office, a school, or a mobile carrier.** Many people arrive from one
  public address, and behind a trusted proxy from one forwarded address.
  Budget for the busiest address you expect, not for one person.

A page that outgrows it works on your machine, where the default is 2,000, and
is refused in production. A development server therefore counts the calls each
page's scripts make, and `cargo rahti status` names a page past 200 in one
minute as `note[over-budget]`. The note is given only while the application has
installed no budget of its own, which is the same in both.

Raise it at startup, in `initialize_application`:

```rust
use crate::rahti::rate_limit::{self, RateLimit};

// 1,000 dynamic requests per address per minute.
rate_limit::configure(RateLimit::per_minute(1_000));
```

A client's bucket holds the time of every request admitted in the window, 16
bytes or more each, so a limit in the millions costs memory in step with the
traffic. For a load test, which comes from one address, install
`RateLimit::disabled()` instead of a very large number.

The router-wide limit is coarse on purpose. It cannot tell a page view from a
sign-in attempt, and an attacker who rotates addresses is a new client on every
request. Protect a sign-in, a password reset, or a costly action with a
[per-key budget](#per-key-budgets) as well.

## Configuration

Install a complete policy during `initialize_application`, before building the
router:

```rust
use std::time::Duration;
use crate::rahti::rate_limit::{self, RateLimit};

rate_limit::configure(RateLimit {
    requests: 600,
    window: Duration::from_secs(60),
    max_clients: 25_000,
    trust_forwarded_headers: false,
    ..RateLimit::default()
});
```

`exempt_paths` is the list of exempt route subtrees. Its default holds the
`/__rahti` development subtree in development mode and nothing otherwise;
`/health` and `/ready` are exempt regardless and are not on it. To exempt one
more subtree, add it with `exempt`, which keeps what is there:

```rust
rate_limit::configure(RateLimit::default().exempt("/api/hooks"));
```

Assigning `exempt_paths` *replaces* the list, so the development tooling
starts spending the budget. Use `exempt` unless replacing the list is the
point.

The default budget is 200 requests per minute in production and 2,000 in
development mode (`RAHTI_DEV`, or a debug build when it is unset). Everything
on a developer's machine — the browser, an editor's preview pane polling the
server, scripts, coding agents — is one client, `127.0.0.1`, and spends the
production budget on its own. The constants are
`rate_limit::PRODUCTION_REQUESTS` and `rate_limit::DEVELOPMENT_REQUESTS`.

`RateLimit::per_second`, `per_minute`, and `per_hour` provide concise starting
policies. `RateLimit::disabled()` disables the middleware without removing the
generated layer. A positive policy requires a nonzero window and
`max_clients`, and each exempt path must start with `/` and contain no `?`,
`#`, or whitespace; `configure` panics on an invalid policy.

Exempt paths cover their subtree, except `/`, which covers only the root. Do
not exempt a mutation, sign-in endpoint, or expensive dynamic route merely
because a monitoring tool calls it frequently.

Calling `configure` replaces the policy and clears all existing buckets. This
is useful for deterministic integration-test setup, but production startup
should call it at most once.

## Per-key budgets

`rahti::rate_limit::Budget` is a budget a handler spends by a key it chooses —
the account a sign-in names, the address a reset is sent to — so the limit
follows the thing being attacked rather than the address attacking it. It is
a `static` beside the handler; `Budget::new` is `const`, so there is no
startup call:

```rust
use std::time::Duration;
use crate::rahti::rate_limit::Budget;
use crate::rahti::rpc;

/// Five sign-in attempts per account per fifteen minutes, from anywhere.
static SIGN_IN: Budget = Budget::new(5, Duration::from_secs(15 * 60));

#[rpc]
pub async fn sign_in(email: String, password: String) -> rahti::Result<Signed> {
    let account = email.trim().to_lowercase();
    SIGN_IN.spend(&account)?;
    let user = crate::auth::check_password(&account, &password).await?;
    SIGN_IN.forgive(&account);
    rahti::auth::sign_in(&user);
    Ok(Signed { next: "/account".into() })
}
```

`spend(key)` counts one request, or returns HTTP 429 with the public message
"Too many attempts. Please wait and try again." and the seconds until the key
may try again in its details, `retryAfter` — on the rpc wire,
`failure.body.retryAfter`. The message names no key, so it does not confirm
that an account exists. A refused request is not counted, so waiting is always
enough. `forgive(key)` clears a key after a success, and `remaining(key)`
reads what is left.

Where each key has a rate of its own, an API key or a plan, `spend_within`
takes it, and `requests` in `Budget::new` is only what `spend` allows:

```rust
/// `api_key.rate_per_minute` requests per key per minute.
static API: Budget = Budget::new(600, Duration::from_secs(60));

API.spend_within(&api_key.id.to_string(), api_key.rate_per_minute)?;
```

A changed rate counts from the next request, against what the key has already
spent.

Spend before the expensive or sensitive work: a password hash checked before
the budget is a CPU cost the attacker still controls. Normalize the key the way
the application compares it (trimmed, lower-cased email), or a variant spelling
is a fresh budget. A budget holds at most `Budget::MAX_KEYS` (10,000) keys and
evicts one to admit another, and it is process-local like the router-wide
limit: a restart forgets it and two processes keep two budgets.

## Client identity and proxies

`rahti::serve`, which `main.rs` calls, gives each request its transport peer
address. Forwarding headers are ignored by
default: a directly connected client can write `X-Forwarded-For` itself and
otherwise obtain a new bucket with every request.

Behind a trusted reverse proxy, opt in only when the application server cannot
be reached directly and the proxy **replaces**, rather than appends to,
client-supplied `X-Forwarded-For`:

```rust
rate_limit::configure(RateLimit {
    trust_forwarded_headers: true,
    ..RateLimit::default()
});
```

Rahti accepts only a valid first IP address and falls back to the transport
peer when the header is absent or malformed. A custom server host must also
serve the router with connect information; without a transport peer (and
without a trusted valid forwarded address), the middleware deliberately does
not invent a shared `unknown` bucket. Such a request is admitted without being
counted and carries no `RateLimit-*` headers, so a custom host that omits
connect information has no rate limit at all.

## Process and deployment boundary

Buckets are in memory, bounded by `max_clients`, and disappear on restart.
When the table is full, an existing bucket is evicted without scanning the
entire table for perfect recency; that scan would itself become a CPU attack
under address churn. This makes memory and admission work predictable, but
sustained address churn can weaken the local limit. Multiple Rahti processes
also have independent budgets.

Use this middleware as the application-instance safety net, and a `Budget`
for per-account limits within one process. A deployment that needs a durable,
globally coordinated, or DDoS-grade limit must additionally enforce it at the
reverse proxy, gateway, or shared rate-limit service. Do not store authoritative rate-limit state in
Rahti's ordinary cache: cache eviction must not change what a caller is
allowed to do.

## Testing

An in-process router request has no network peer unless the test supplies one:

```rust
let mut request = axum::http::Request::builder()
    .uri("/account")
    .body(axum::body::Body::empty())?;
request.extensions_mut().insert(axum::extract::ConnectInfo(
    "192.0.2.10:3000".parse::<std::net::SocketAddr>()?,
));
```

Test admission, the 429 response, reset after the window, independent clients,
trusted-proxy behavior, and each deliberate exemption. Keep tests using a
temporary installed policy isolated because `configure` is process-wide.
