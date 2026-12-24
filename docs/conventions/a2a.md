# Agent2Agent (A2A)

A2A lets another agent discover this application, authenticate, and send
messages to skills the application owns. Rahti implements
[A2A 1.0 over JSON-RPC](https://a2a-protocol.org/v1.0.0/specification/):
direct replies, tasks for work that outlives a request, streamed task
updates, text and structured data, and an optional client for calling other
agents. MCP is a separate option for developer tooling.

## Enable and configure

Choose A2A during project creation, run `cargo rahti new my-app --a2a`, or use
`cargo rahti upgrade --a2a` in an existing project. This adds the `a2a` Cargo
feature to the `rahti` dependency, records `"a2a": true` in
`rahti.config.json`, and writes `src/a2a_agent.rs` and this document. The
generated router declares that file as a module and merges its `routes()`;
do not declare it again in `src/lib.rs`.

The CLI generates a unique `RAHTI_A2A_TOKEN` in the ignored `.env`.
`cargo rahti upgrade` fills in a missing token for an A2A-enabled project
and preserves any existing assignment. Set `APP_URL` in the deployment
environment; a development server needs nothing more.

| Variable | Value |
| --- | --- |
| `APP_URL` | The application's public origin, which the Agent Card advertises, such as `https://app.example.com`: a scheme and host, with an optional port, and no path, query, or credentials. It must be HTTPS. Development mode also accepts loopback HTTP, such as `http://localhost:3000`, and with `APP_URL` unset advertises the address the server bound. It is the application's one address setting, not an A2A one; see "Application URL" in `configuration-and-tooling.md`. |
| `RAHTI_A2A_TOKEN` | A randomly generated bearer credential of at least 32 characters, using only letters, digits, `-` and `_`. A request that presents it is the caller named `default`, `rahti::a2a::DEFAULT_CALLER`. |
| `RAHTI_A2A_CALLERS` | Optional. One credential per calling agent, as comma-separated `name=token` pairs: `partner-a=<token>,partner-b=<token>`. A name is 1 to 64 lowercase letters, digits, `-` and `_`, and is not `default`; a token follows the rule above. Names and tokens are each unique. |

The origin and at least one credential are required to mount the endpoints,
and all three variables are read once at startup. With none set, A2A is
silently absent. With the credentials missing, an `APP_URL` missing outside
development mode, or any value that fails the rules above, A2A stays absent
and startup prints one line to stderr beginning `rahti: A2A is inactive.` One
malformed `RAHTI_A2A_CALLERS` entry disables A2A rather than dropping that
caller. A freshly scaffolded project answers in development as it is, because
the token is generated and the origin is the address the server bound; a
release build needs `APP_URL`. An inactive project answers `/a2a` and the
Agent Card path with the ordinary 404.

Give each calling agent its own entry in `RAHTI_A2A_CALLERS`. The handler is
told which one called, a caller's tasks are invisible to the others, and
removing one entry and restarting revokes that caller alone.

While `"a2a": true` is recorded, `/a2a` and `/.well-known/agent-card.json`
are reserved: a `page.rs` or `route.rs` resolving to either URL is a build
error. `.rahti/manifest.json` records the surface as `a2a` — its file,
endpoint, Agent Card path and protocol version, or `null` — and MCP
`project_summary` returns the same object.

## The application skills

`src/a2a_agent.rs` is application-owned. It declares the agent, the skills
advertised to clients, and the handler that answers:

```rust
use crate::rahti::a2a::{self, Agent, Message, Reply, Skill};

const SKILLS: &[Skill] = &[Skill {
    id: "application-info",
    name: "Application information",
    description: "Returns the public application name and version.",
    tags: &["application", "information"],
    examples: &["What is this application?"],
}];

pub(super) fn routes() -> axum::Router {
    a2a::routes(
        Agent {
            name: env!("CARGO_PKG_NAME"),
            description: "Answers with the application's name and version.",
            version: env!("CARGO_PKG_VERSION"),
            skills: SKILLS,
            provider: None,
            documentation_url: None,
            icon_url: None,
        },
        reply,
    )
}

async fn reply(_message: Message) -> rahti::Result<Reply> {
    Ok(Reply::text(format!(
        "{} {}",
        env!("CARGO_PKG_NAME"),
        env!("CARGO_PKG_VERSION")
    )))
}
```

`SKILLS` is the list the Agent Card publishes; add a `Skill` for each
capability, with at least one, or A2A stays inactive and startup says so.
`examples` may be empty. A2A has one endpoint and no skill in its request, so
every message reaches the same `reply`, which decides from the message what
is being asked. `provider` takes
`Some(a2a::Provider { organization: "…", url: "…" })`, and
`documentation_url` and `icon_url` take `Some("https://…")`; each appears on
the card only when set. Keep `pub(super) fn routes() -> axum::Router`, which
is what the generated router calls.

### What the handler receives

| `Message` field | Value |
| --- | --- |
| `text: String` | The caller's text. Several text parts arrive joined by a newline. Empty when the message carried only data. |
| `data: Vec<serde_json::Value>` | The message's structured `data` parts, in order. |
| `context_id: String` | The conversation: the caller's `contextId`, or a fresh one when it sent none. The answer carries the same value. |
| `message_id: String` | The caller's `messageId`. |
| `metadata: Option<serde_json::Value>` | The message's `metadata` object, when one was sent. |
| `caller: String` | The verified name of the credential used: an entry of `RAHTI_A2A_CALLERS`, or `default` for `RAHTI_A2A_TOKEN`. |

`caller` is the only field Rahti verifies. `text`, `data`, `context_id` and
`metadata` are chosen by the caller: validate them like any request input,
never read identity or permission from them, and treat a `context_id` as a
key any credential holder can present. Decide what a caller may do from
`caller`, in the handler, before reading or changing protected data.

Rahti keeps no conversation state. To hold a multi-turn conversation, store
what the application needs under `caller` and `context_id` in its own cache
or database; a caller continues a conversation by sending back the
`contextId` of an answer.

### What the handler returns

The handler returns `rahti::Result<Reply>`; a `String` or `&str` converts,
so `rahti::Result<String>` also works.

| Constructor | Answer |
| --- | --- |
| `Reply::text("…")` | One text part. |
| `Reply::data(json!({ … }))` | One structured `data` part, sent as `application/json`. |
| `.with_data(json!({ … }))` | A further `data` part after what the reply already holds. |
| `Reply::task(\|progress\| async move { … })` | A task; see below. |

### Tasks

Return `Reply::task` when the work should not hold the request open. The
closure returns the `rahti::Result<Reply>` that becomes the task's result:

```rust
use crate::rahti::a2a::{Message, Reply};

async fn reply(message: Message) -> rahti::Result<Reply> {
    if message.text != "report" {
        return Ok(Reply::text("Send `report`."));
    }
    Ok(Reply::task(move |progress| async move {
        progress.report("Collecting orders");
        let orders = load_orders(&message.caller).await?;
        progress.report("Summarizing");
        Ok(Reply::text(summarize(&orders)).with_data(serde_json::json!({
            "orders": orders.len(),
        })))
    }))
}
```

The work runs on its own Tokio task, so it continues after the request that
started it ends. `progress.report(text)` sets the task's status message; a
streaming caller receives it at once and a polling caller reads it from
`GetTask`. `progress.task_id()` is the id the caller knows the task by.

| Task state | When |
| --- | --- |
| `TASK_STATE_WORKING` | From the moment the task is created. |
| `TASK_STATE_COMPLETED` | The closure returned `Ok`. The reply is the task's one artifact, named `result`. |
| `TASK_STATE_FAILED` | The closure returned `Err` or panicked. The status message is the error's public message, or `An unexpected error occurred.` |
| `TASK_STATE_CANCELED` | The caller sent `CancelTask`. The work is stopped at its next `.await`. |

A task never asks for more input, so a message that names a `taskId` is
refused. Returning `Reply::task` from inside a task fails the task.

Tasks live in the memory of the process that started them. A restart forgets
every task, a load balancer may send `GetTask` to a process that never saw
it, and a finished task is readable for one hour. At most 64 tasks run at
once and 1,000 are kept; a message that would start one more is answered
with `-32603`. For work that must survive a restart, enqueue a `#[job]` from
the handler and answer with a direct reply the caller can follow up on.

### Handler errors

The status of the `rahti::Error` a handler returns says whose mistake it was:

```rust
use axum::http::StatusCode;

async fn reply(message: Message) -> rahti::Result<Reply> {
    let Some(id) = message.text.strip_prefix("order ") else {
        return Err(rahti::Error::new(
            StatusCode::BAD_REQUEST,
            "Send `order <id>`.",
        ));
    };
    let order = find_order(id).await?;
    Ok(Reply::text(format!("Order {id} is {}.", order.status)))
}
```

| Handler result | JSON-RPC error |
| --- | --- |
| `Err` with a 4xx status | `-32602` with the error's message |
| `Err` made with `Error::public` or `with_public_message` on a 5xx status | `-32603` with that public message |
| Any other `Err`, including one crossing `?` | `-32603` with `An unexpected error occurred.` |

A private diagnostic is never sent to the caller, in development mode
either; it is recorded in `.rahti/dev.log` during development.

## Discovery

`GET /.well-known/agent-card.json` is public. It advertises the configured
origin's `/a2a` URL with the `JSONRPC` binding and protocol version `1.0`,
`text/plain` and `application/json` input and output, streaming support, HTTP
bearer authentication, and every declared skill. It never contains a
credential or a caller name.

## Send a message

Send a `POST` to the endpoint advertised by the card with these headers. The
version may instead be the query parameter `?A2A-Version=1.0`.

```text
Authorization: Bearer <token>
A2A-Version: 1.0
Content-Type: application/json
```

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "SendMessage",
  "params": {
    "message": {
      "messageId": "app-info-1",
      "role": "ROLE_USER",
      "parts": [{"text": "What is this application?"}]
    }
  }
}
```

A message needs `role: "ROLE_USER"`, a nonempty `messageId`, and at least one
part. A part is `{"text": "…"}` or `{"data": <any JSON>}`; file parts (`raw`,
`url`) are refused. The message must carry some non-blank text or a data
part. `configuration.acceptedOutputModes`, when sent and nonempty, must
include `text/plain` or `application/json`. The request body is limited to
32 KiB.

A direct reply is a `message`:

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "message": {
      "contextId": "…",
      "messageId": "…",
      "role": "ROLE_AGENT",
      "parts": [{"text": "my-app 0.1.0"}]
    }
  }
}
```

When the handler answers with a task, the result is a `task` instead:

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "task": {
      "id": "…",
      "contextId": "…",
      "status": {"state": "TASK_STATE_COMPLETED", "timestamp": "2026-12-01T10:00:00Z"},
      "artifacts": [{"artifactId": "…", "name": "result", "parts": [{"text": "…"}]}],
      "history": [{"messageId": "…", "role": "ROLE_USER", "parts": [{"text": "report"}]}]
    }
  }
}
```

`SendMessage` waits for the task to end and returns it finished. With
`"configuration": {"returnImmediately": true}` it returns the task at once,
still `TASK_STATE_WORKING`, for the caller to follow.

## Methods

| Method | Answer |
| --- | --- |
| `SendMessage` | A `message`, or a `task` as described above. |
| `SendStreamingMessage` | A stream: one `message`, or a `task` followed by its updates. |
| `GetTask` | The task named by `id`. `historyLength` limits its history; `0` returns it empty. |
| `ListTasks` | The caller's tasks, newest first, filtered by `contextId` and `status`, paged by `pageSize` (1 to 100, default 50) and `pageToken`; `historyLength` limits each task's history. Artifacts are included only with `includeArtifacts: true`. |
| `CancelTask` | Stops a running task and returns it as `TASK_STATE_CANCELED`. |
| `SubscribeToTask` | A stream: the running task, then its updates. |

A stream is `text/event-stream`. Each event's `data:` line is a complete
JSON-RPC response whose `result` holds exactly one of `message`, `task`,
`statusUpdate` (a progress report or the final state) or `artifactUpdate`
(the result, with `lastChunk: true`). The stream ends when the task reaches
its final state. A reader that falls far behind may miss intermediate
updates; `GetTask` always returns the current task.

A caller sees only the tasks its own credential started. Push notifications
and extended Agent Cards are not offered.

## Failures

When an agent appears unavailable, first check the configured endpoint
and discovery response. A connection failure occurs before a JSON-RPC
reply. For a received response, inspect HTTP status and then the JSON-RPC
error. Check "Calling another agent" for client errors. A timeout cannot
establish whether a remote action completed. Avoid replaying writes.

Transport failures are HTTP statuses. Everything after a parsed JSON body is
HTTP 200 with a JSON-RPC `error`, on a streaming method too; A2A errors carry
a `data` entry whose `reason` is the name below and whose `domain` is
`a2a-protocol.org`.

| Condition | Answer |
| --- | --- |
| Missing or unknown bearer token | HTTP 401 with `WWW-Authenticate: Bearer realm="Rahti A2A"` |
| No `application/json` content type | HTTP 415 |
| Body over 32 KiB | HTTP 413 |
| Body is not JSON | `-32700` |
| Not a JSON-RPC 2.0 request with an `id` and a `method` | `-32600` |
| `A2A-Version` missing or not `1.0` | `-32009` `VERSION_NOT_SUPPORTED` |
| Unknown method | `-32601` |
| Invalid message, `pageSize`, `pageToken`, `status`, `historyLength`, or a missing task `id` | `-32602` |
| The handler returned a 4xx `Err` | `-32602` with the handler's message |
| A file part, a part with both `text` and `data` or with neither, or output modes with neither `text/plain` nor `application/json` | `-32005` `CONTENT_TYPE_NOT_SUPPORTED` |
| A task `id`, `taskId` or `referenceTaskIds` entry the caller does not own | `-32001` `TASK_NOT_FOUND` |
| `CancelTask` on a finished task | `-32002` `TASK_NOT_CANCELABLE` |
| A message addressed to an existing `taskId`, `SubscribeToTask` on a finished task, `GetExtendedAgentCard` | `-32004` `UNSUPPORTED_OPERATION` |
| A push notification method, or a message asking for push notifications | `-32003` `PUSH_NOTIFICATION_NOT_SUPPORTED` |
| The handler returned any other `Err`, or too many tasks are in progress | `-32603` |

Responses from `/a2a` are `no-store`.

## Calling another agent

The client is the separate `a2a-client` Cargo feature, because it brings an
HTTP client and TLS that an application which only answers agents should not
compile. Add it beside `a2a`:

```toml
rahti = { version = "…", features = ["a2a", "a2a-client"] }
```

Its TLS is rustls with the `aws-lc-rs` provider, which compiles C: the
machine that builds the application needs a C compiler (MSVC build tools on
Windows, `cc` elsewhere). An application without `a2a-client` compiles none
of it.

```rust
use crate::rahti::a2a::{Client, Outgoing};

let client = Client::discover("https://partner.example.com")
    .await?
    .bearer(partner_token);

let answer = client.send("What is order 7?").await?;
let text = answer.text;

let next = client
    .send(Outgoing {
        text: "And order 8?".into(),
        context_id: Some(answer.context_id),
        ..Outgoing::default()
    })
    .await?;
```

`Client::discover(origin)` reads the Agent Card at that origin and connects
to its A2A 1.0 JSON-RPC interface. The origin must be HTTPS, with loopback
HTTP accepted in development mode. The card's endpoint must be on the same
origin and redirects are not followed, so the bearer token is only ever sent
to the host the application named. `client.card()` is the card as JSON.

| Call | Result |
| --- | --- |
| `client.send(message)` | The answer. An agent that replies with a task is waited on until the task ends. |
| `client.start(message)` | The direct reply, or the task as it has just started. |
| `client.task(id)` | A task's current state and result. |
| `client.cancel(id)` | Asks the agent to stop a running task. |

A message is a `&str`, a `String`, or an `Outgoing { text, data, context_id,
metadata }`. The `Received` answer has `text`, `data`, `context_id`, and for
a task `task_id`, `state`, `note` (its status message) and `is_running()`;
`raw` is the JSON-RPC result as received.

Every failure — a transport error, a non-2xx status, a JSON-RPC error — is a
private `rahti::Error` with a 5xx status, so a remote agent's error text is
logged and never shown to this application's own caller by `?`. A task the
remote agent ran and failed is not one of them: `send` returns `Ok` with
`state` `TASK_STATE_FAILED`, so read `state` before using `text`. Everything a
remote agent returns is untrusted input: validate it before acting on it, and
render it only as escaped text. Keep each partner's token in the ignored
`.env` or the deployment environment and read it with `std::env::var`. Each
call has a 60-second timeout.

## Security and middleware

A bearer credential is the endpoint's only authentication. Each credential
identifies one caller by name and nothing more; the application decides what
that caller may do. The browser session, `#[rpc(auth)]`, the route policy in
`src/auth.rs`, CSRF, and the application request pipeline do not apply to
`/a2a`; security headers, compression, request observability, and the
per-client rate limit do. A stream counts as one request. Keep the handler
read-only and public-data-only until it checks `message.caller` against what
that caller is allowed to reach.

Credentials are secrets: keep them in the ignored `.env` or the deployment
environment, never in `rahti.config.json`, use a different value per caller
and per environment, and rotate one by replacing its entry and restarting.

## Testing

A2A reads its settings when the router is built, so a test sets them before
its first request and then drives the generated router like any other route:

```rust
const TOKEN: &str = "application-test-a2a-token-0123456789";

fn configure() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        std::env::set_var("APP_URL", "https://app.example.test");
        std::env::set_var("RAHTI_A2A_TOKEN", TOKEN);
    });
}

#[tokio::test]
async fn the_agent_answers_an_authorized_message() {
    configure();
    let request = Request::post("/a2a")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("A2A-Version", "1.0")
        .body(Body::from(
            r#"{"jsonrpc":"2.0","id":1,"method":"SendMessage","params":{"message":{
                "messageId":"m-1","role":"ROLE_USER","parts":[{"text":"hello"}]}}}"#,
        ))
        .unwrap();
    let response = crate::routes::router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}
```

Assert the 401 without a token as well, and each caller's limits once the
handler reads `message.caller`. See `testing.md` for the request helpers.
