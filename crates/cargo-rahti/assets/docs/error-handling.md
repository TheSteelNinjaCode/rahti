# Error Handling

Rahti separates expected client failures from unexpected internal failures,
keeps nested page error boundaries, and preserves machine-readable responses
for APIs and RPCs. The server records the diagnostic before client redaction;
production HTML or JSON must never be the diagnostic channel.

## Choosing an Error

A fallible page, API, or RPC returns `rahti::Result<T>`:

```rust
use axum::http::StatusCode;
use crate::rahti::{Error, Html, Result, html};

pub async fn page() -> Result<Html> {
    let order = find_order().await?
        .ok_or_else(|| Error::new(StatusCode::NOT_FOUND, "Order not found"))?;

    Ok(html! { <h1>@{order.number}</h1> })
}
```

Use the constructors according to who may read the message:

| Form | Diagnostic | Production client message |
| --- | --- | --- |
| `Error::new(4xx, message)` | `message` | `message` |
| `Error::new(5xx, message)` | `message` | generic |
| `Error::internal(message)` | `message` | generic |
| `Error::public(status, message)` | `message` | `message` |
| `Error::internal(diagnostic).with_public_message(message)` | `diagnostic` | `message` |
| an ordinary `std::error::Error` crossing `?` | its display text | generic |

Only a type implementing `std::error::Error + Send + Sync + 'static` crosses
`?`. A `String`, `&str`, `anyhow::Error` or `Box<dyn Error>` does not; write
`.map_err(Error::internal)?` for those.

The generic text is `An unexpected error occurred.`. A server status is private
by default even when constructed with `Error::new`; use `Error::public` only
when the exact text is intentionally safe, stable, and useful to every client.
`with_public_message` keeps a detailed operational diagnostic while replacing
only the client text.

`Error::public` also says that the answer was meant. In development `cargo
rahti status` reports a 5xx given with it as `note[public-error]`, and fails on
every other 5xx, one that `with_public_message` words included: a failure with
polite text is still a failure. The log level, the metrics and the
status sent are the same for both.

`Error::message()` returns the diagnostic for server-side decisions, and
`error.to_string()` writes the same text, for a log line or a job's
`JobError::retry(error.to_string())`. It is not
a value to copy into a response. `Error::status()` is its HTTP status and
`Error::details()` the value `with_details` attached (see "RPC Failures"),
`None` without one, so a test can assert both:

```rust
let error = save(input).await.unwrap_err();
assert_eq!(error.status(), StatusCode::CONFLICT);
assert_eq!(error.details(), Some(&serde_json::json!({ "field": "email" })));
```

The `ErrorInfo::message()` handed to a page boundary is already the
environment-appropriate client message.

## Page Boundaries

An `error.rs` exports:

```rust
use crate::rahti::{ErrorInfo, Html, html};

pub fn error(error: ErrorInfo) -> Html {
    let reference = error
        .request_id()
        .map(|id| format!("Reference: {id}"));

    html! {
        <section>
            <h1>@{error.reason()}</h1>
            <p>@{error.message()}</p>
            <small>@{reference}</small>
        </section>
    }
}
```

The nearest ancestor boundary receives the status, numeric code, canonical
reason, safe message, and optional production-observability request id. The
request id is a correlation reference, not authentication or a database id.

The boundary replaces the failed subtree. Layouts below it are skipped;
layouts above it still wrap the result, and a `layout.rs` beside the
`error.rs` counts as above it. A rendered boundary removes the
internal failure marker, so an outer boundary does not render the same failure
again. RPC responses never pass through page boundaries. A handler that
returns a bare 5xx response without `Error` is rendered by the nearest
boundary too, with the status's canonical reason as the message; a bare 4xx
response passes through unchanged.

If no boundary owns a failed page, or an unwrapped `route.rs` returns
`Error`, Rahti responds with `application/problem+json`:

```json
{
  "type": "about:blank",
  "title": "Conflict",
  "status": 409,
  "detail": "That name is already in use",
  "requestId": "gateway-42"
}
```

`requestId` is present when production observability is enabled. The problem
shape is also the safe fallback when rendering a layout or boundary panics;
it is not wrapped in the document that just failed.

### Errors for an API client

Rahti answers some requests before any handler of yours runs. A client that
asks for JSON gets those answers in the same problem shape:

| Answer | Asks for JSON | Everyone else |
| --- | --- | --- |
| 404, no route and no public file | `application/problem+json` | the root `not-found.rs`, or an empty 404 without one |
| 405, a method the `route.rs` does not export, with `Allow` | `application/problem+json` | an empty body |
| 429, the rate limit, with `Retry-After` | `application/problem+json` | a small HTML page |

A client asks for JSON when its `Accept` names `application/json` or an
`application/…+json` type and does not name `text/html`. `*/*` or no `Accept`,
which is what `fetch` and `curl` send on their own, gets the last column, so
send the header:

```javascript
const response = await fetch("/api/orders/42", {
    headers: { Accept: "application/json" },
});
```

A failure your own handler returns is a problem whatever the client asked for,
and an extractor's rejection, such as the 400 `axum::Json` answers for a
malformed body, keeps axum's plain text. Take the extractor as a `Result` to
word that one yourself.

## RPC Failures

An RPC keeps the PulsePoint wire rather than becoming an HTML page or Problem
Details response:

```json
{
  "error": "Order not found",
  "requestId": "gateway-42"
}
```

The status is preserved. `requestId` is optional and `error` remains the field
the browser runtime reads. `Error::with_details(...)` adds explicitly public
structured RPC context. Object fields are merged beside `error`, except that
neither `error` nor `requestId` can be overwritten. A non-object value is put
under `details`. Details reach the RPC wire only: a page boundary, a Problem
Details response, and a socket error frame carry the message without them.

The browser receives a `PulsePoint.RuntimeRpcError`: `message` contains `error`,
or the `detail` of a Problem Details body, as application middleware that
refuses a call with `rahti::Error` answers;
`status` contains the HTTP status, `errors` contains the validation field map
or `{}`, `requestId` contains the correlation id or `null`, and `body` contains
the parsed JSON response. A 401 or 403 that carries neither text reads
`Authentication required` or `Permission denied`; the response is in `body`.

Structured details follow the same exposure rule as the message: unexpected
production failures suppress them. Do not put a credential, raw session,
password material, token, connection string, or unapproved personal data in
public details.

Malformed RPC envelopes and mistyped arguments are HTTP 400. Validation
failures are HTTP 422 with their field map. Authentication, authorization,
CSRF, rate-limit, and upload refusals are described in `authentication.md`,
`authorization.md`, `security.md`, `rate-limiting.md`, and
`rpc-and-uploads.md`.

## Panics

Generated page groups catch handler panics and turn them into an internal
failure a boundary can render. The RPC router catches panics separately so a
fetch call always receives JSON. The application request pipeline also catches
a middleware, layout, or boundary panic and uses the caller's page/API or RPC
fallback shape.

A panic is an unexpected bug, not flow control. Return `Error` for a known
failure. Panic diagnostics are visible during development and recorded on the
server in production, but the production response is generic.

Streaming bodies and upgraded WebSocket conversations have already sent their
HTTP status when later work fails. Their errors therefore use their own stream
or socket protocol; an HTTP boundary cannot replace bytes already delivered.

## Logging, Correlation, and Caching

Every `Error` records its status and diagnostic through Rahti's backend
diagnostic path. Expected 4xx failures use `warn`; 5xx failures and panics use
`error`. Development writes the terminal and `.rahti/dev.log`. Production uses
the structured observability event stream and automatically includes the
current request id.

Framework error responses set `Cache-Control: no-store`: every response built
from a `rahti::Error`, every RPC error response, a `ValidationErrors` returned
from a `route.rs` handler, and a rate-limit 429. The development revalidation layer respects that
explicit policy. Page caching stores successful anonymous documents only and
never stores a failed response.

The request lifecycle record is separate from the error event: the lifecycle
record supplies method, path, status, and duration, while the error event holds
the diagnostic. Do not repeat request bodies, cookies, authorization headers,
or query secrets in either one.

## Production Boundary

Production redaction is active whenever Rahti development mode is off. A debug
build defaults development mode on and a release build defaults it off;
`RAHTI_DEV` overrides that choice: `1`, `true`, `on`, or `yes` turns it on,
and any other value turns it off. Never enable development mode on a public
deployment: it also enables development diagnostics and intentionally detailed
error messages.

An error page is a user experience, not an operational report. Show a useful
status, safe next action, and correlation reference. Keep stack traces,
database messages, filesystem paths, dependency payloads, and source details
in access-controlled server telemetry.
