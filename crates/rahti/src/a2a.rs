//! Inbound Agent2Agent (A2A) 1.0 over JSON-RPC: direct replies, tasks, and
//! streamed task updates for an application-owned handler.

use std::{convert::Infallible, env, future::Future, pin::Pin, sync::Arc};

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, RawQuery, Request, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;
use tokio_stream::{Stream, StreamExt, wrappers::BroadcastStream};

use crate::app_url::Configured;

#[cfg(feature = "a2a-client")]
mod client;
mod tasks;

#[cfg(feature = "a2a-client")]
pub use client::{Client, Outgoing, Received};
pub use tasks::Progress;

const VERSION: &str = "1.0";

/// The caller name the single `RAHTI_A2A_TOKEN` authenticates as.
pub const DEFAULT_CALLER: &str = "default";

/// Public metadata for the application's agent.
pub struct Agent {
    pub name: &'static str,
    pub description: &'static str,
    pub version: &'static str,
    /// Every capability the Agent Card advertises. A2A has one endpoint and
    /// does not route by skill: the handler decides which one a message is
    /// for.
    pub skills: &'static [Skill],
    /// The organization behind the agent, when the card should name one.
    pub provider: Option<Provider>,
    /// Where a person can read about the agent.
    pub documentation_url: Option<&'static str>,
    /// An icon a client may show beside the agent.
    pub icon_url: Option<&'static str>,
}

/// The organization an Agent Card names as the agent's provider.
pub struct Provider {
    pub organization: &'static str,
    pub url: &'static str,
}

/// An application capability published on the Agent Card.
pub struct Skill {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub tags: &'static [&'static str],
    /// Example prompts a client may show or send. May be empty.
    pub examples: &'static [&'static str],
}

/// One message from a calling agent, as the handler receives it.
#[derive(Debug, Clone)]
pub struct Message {
    /// The message's text parts, joined by a newline. Empty when the message
    /// carried only data.
    pub text: String,
    /// The message's structured `data` parts, in order.
    pub data: Vec<Value>,
    /// The conversation this message belongs to: the caller's `contextId`,
    /// or a fresh one when the caller sent none. The reply carries the same
    /// value, so a caller that sends it back continues the conversation.
    pub context_id: String,
    /// The caller's own identifier for this message.
    pub message_id: String,
    /// The message's `metadata` object, when the caller sent one. Caller
    /// supplied and unverified: never treat it as identity or permission.
    pub metadata: Option<Value>,
    /// Which credential authenticated the request: the name of an entry in
    /// `RAHTI_A2A_CALLERS`, or [`DEFAULT_CALLER`] for `RAHTI_A2A_TOKEN`.
    /// Verified by the framework, unlike everything else in the message.
    pub caller: String,
}

type Work =
    Box<dyn FnOnce(Progress) -> Pin<Box<dyn Future<Output = crate::Result<Reply>> + Send>> + Send>;

/// What a handler answers with: text, structured data, or a task that
/// produces them later.
pub struct Reply {
    text: String,
    data: Vec<Value>,
    work: Option<Work>,
}

impl Reply {
    /// A direct text reply.
    pub fn text(text: impl Into<String>) -> Self {
        Reply {
            text: text.into(),
            data: Vec::new(),
            work: None,
        }
    }

    /// A direct reply of one structured value.
    pub fn data(value: Value) -> Self {
        Reply {
            text: String::new(),
            data: vec![value],
            work: None,
        }
    }

    /// Add a structured value after whatever the reply already holds.
    pub fn with_data(mut self, value: Value) -> Self {
        self.data.push(value);
        self
    }

    /// Answer with a task: the caller is told the work has started, and what
    /// `work` returns becomes the task's result.
    ///
    /// `work` runs on its own task, so it outlives the request that started
    /// it, and is stopped if the caller cancels. Tasks are held in this
    /// process's memory: a restart forgets them.
    pub fn task<F, Fut>(work: F) -> Self
    where
        F: FnOnce(Progress) -> Fut + Send + 'static,
        Fut: Future<Output = crate::Result<Reply>> + Send + 'static,
    {
        Reply {
            text: String::new(),
            data: Vec::new(),
            work: Some(Box::new(move |progress| Box::pin(work(progress)))),
        }
    }

    fn parts(&self) -> Vec<Value> {
        let mut parts = Vec::new();
        if !self.text.is_empty() || self.data.is_empty() {
            parts.push(json!({"text": self.text}));
        }
        parts.extend(
            self.data
                .iter()
                .map(|value| json!({"data": value, "mediaType": "application/json"})),
        );
        parts
    }
}

impl From<String> for Reply {
    fn from(text: String) -> Self {
        Reply::text(text)
    }
}

impl From<&str> for Reply {
    fn from(text: &str) -> Self {
        Reply::text(text)
    }
}

/// Mount the Agent Card and a bearer-authenticated endpoint for the given handler.
///
/// The Agent Card advertises the application's public origin, `APP_URL`; in
/// development mode an unset `APP_URL` is the address the listener bound.
/// With no origin and no credential, A2A stays inactive. The
/// handler receives each [`Message`] and returns a `String` or a [`Reply`].
/// An `Err` with a 4xx status is the caller's mistake and reaches it as
/// invalid params with the error's message; any other `Err` is an internal
/// error that carries only a message the application made public.
pub fn routes<F, Fut, R>(agent: Agent, reply: F) -> Router
where
    F: Fn(Message) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = crate::Result<R>> + Send + 'static,
    R: Into<Reply> + 'static,
{
    if agent.skills.is_empty() {
        eprintln!("rahti: A2A is inactive. Declare at least one skill in src/a2a_agent.rs.");
        return Router::new();
    }
    let origin = crate::app_url::configured();
    let token = env::var("RAHTI_A2A_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let named = env::var("RAHTI_A2A_CALLERS")
        .ok()
        .filter(|value| !value.trim().is_empty());
    if token.is_none() && named.is_none() && matches!(origin, Configured::Unset) {
        return Router::new();
    }
    // The listener binds after the router is built, so an origin development
    // mode takes from it is read when the card is asked for.
    let origin = match origin {
        Configured::Valid(origin) => Some(Some(origin)),
        Configured::Unset if crate::dev::enabled() => Some(None),
        Configured::Unset | Configured::Invalid => None,
    };
    match (origin, callers(token.as_deref(), named.as_deref())) {
        (Some(origin), Some(callers)) if !callers.is_empty() => {
            configured_routes(agent, origin, callers, reply)
        }
        _ => {
            eprintln!(
                "rahti: A2A is inactive. Configure APP_URL and RAHTI_A2A_TOKEN or RAHTI_A2A_CALLERS; see docs/conventions/a2a.md."
            );
            Router::new()
        }
    }
}

fn valid_token(token: &str) -> bool {
    token.len() >= 32
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn valid_caller(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != DEFAULT_CALLER
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
}

/// Every credential the endpoint accepts, as `(caller, token)`.
///
/// `None` when a value is malformed: one bad entry disables A2A rather than
/// quietly dropping a caller the deployment meant to admit, or admitting one
/// under a name it did not mean.
fn callers(token: Option<&str>, named: Option<&str>) -> Option<Vec<(Arc<str>, String)>> {
    let mut callers: Vec<(Arc<str>, String)> = Vec::new();
    if let Some(token) = token {
        if !valid_token(token) {
            return None;
        }
        callers.push((DEFAULT_CALLER.into(), token.to_owned()));
    }
    for entry in named.unwrap_or_default().split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (name, token) = entry.split_once('=')?;
        let (name, token) = (name.trim(), token.trim());
        let repeated = callers
            .iter()
            .any(|(other, held)| &**other == name || held == token);
        if !valid_caller(name) || !valid_token(token) || repeated {
            return None;
        }
        callers.push((name.into(), token.to_owned()));
    }
    Some(callers)
}

/// `origin` is the public origin, or `None` to advertise the address the
/// development listener bound.
fn configured_routes<F, Fut, R>(
    agent: Agent,
    origin: Option<String>,
    callers: Vec<(Arc<str>, String)>,
    reply: F,
) -> Router
where
    F: Fn(Message) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = crate::Result<R>> + Send + 'static,
    R: Into<Reply> + 'static,
{
    let skills: Vec<Value> = agent
        .skills
        .iter()
        .map(|skill| {
            let mut card = json!({
                "id": skill.id,
                "name": skill.name,
                "description": skill.description,
                "tags": skill.tags,
            });
            if !skill.examples.is_empty() {
                card["examples"] = json!(skill.examples);
            }
            card
        })
        .collect();
    let mut card = json!({
        "name": agent.name,
        "description": agent.description,
        "version": agent.version,
        "supportedInterfaces": [{
            "url": Value::Null,
            "protocolBinding": "JSONRPC",
            "protocolVersion": VERSION,
        }],
        "capabilities": {
            "streaming": true,
            "pushNotifications": false,
            "extendedAgentCard": false,
        },
        "defaultInputModes": ["text/plain", "application/json"],
        "defaultOutputModes": ["text/plain", "application/json"],
        "securitySchemes": {"bearer": {"httpAuthSecurityScheme": {"scheme": "Bearer"}}},
        "securityRequirements": [{"schemes": {"bearer": {"list": []}}}],
        "skills": skills,
    });
    if let Some(provider) = agent.provider {
        card["provider"] = json!({"organization": provider.organization, "url": provider.url});
    }
    if let Some(url) = agent.documentation_url {
        card["documentationUrl"] = json!(url);
    }
    if let Some(url) = agent.icon_url {
        card["iconUrl"] = json!(url);
    }

    let tasks = Arc::new(tasks::Tasks::default());
    let rpc = post(
        move |Extension(caller): Extension<Caller>,
              RawQuery(query): RawQuery,
              headers: HeaderMap,
              request: Result<Json<Value>, JsonRejection>| {
            dispatch(
                Call {
                    caller,
                    query,
                    headers,
                },
                request,
                reply.clone(),
                tasks.clone(),
            )
        },
    )
    .layer(DefaultBodyLimit::max(32 * 1024))
    .layer(middleware::from_fn_with_state(
        Credentials::from(callers),
        authorize,
    ));
    Router::new().route("/a2a", rpc).route(
        "/.well-known/agent-card.json",
        get(move || async move {
            let Some(origin) = origin.or_else(crate::app_url::development_url) else {
                // Development mode with no listener of its own to name.
                return StatusCode::NOT_FOUND.into_response();
            };
            let mut card = card;
            card["supportedInterfaces"][0]["url"] = json!(format!("{origin}/a2a"));
            Json(card).into_response()
        }),
    )
}

/// Every credential the endpoint accepts, as `(caller, token)`.
type Credentials = Arc<[(Arc<str>, String)]>;

/// The verified name of the credential a request carried.
#[derive(Clone)]
struct Caller(Arc<str>);

async fn authorize(State(callers): State<Credentials>, mut req: Request, next: Next) -> Response {
    let provided = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, credential)| credential.trim_start_matches(' ').to_owned());
    // Every credential is compared, whichever matches, so the time taken
    // does not say which caller a guess came close to.
    let mut caller = None;
    if let Some(provided) = provided {
        for (name, token) in callers.iter() {
            if bool::from(provided.as_bytes().ct_eq(token.as_bytes())) {
                caller = Some(name.clone());
            }
        }
    }
    if let Some(caller) = caller {
        req.extensions_mut().insert(Caller(caller));
        return next.run(req).await;
    }

    (
        StatusCode::UNAUTHORIZED,
        [
            (header::WWW_AUTHENTICATE, "Bearer realm=\"Rahti A2A\""),
            (header::CACHE_CONTROL, "no-store"),
        ],
    )
        .into_response()
}

struct Call {
    caller: Caller,
    query: Option<String>,
    headers: HeaderMap,
}

impl Call {
    /// The protocol version the caller asked for: the header, or the query
    /// parameter of the same name.
    fn version(&self) -> Option<&str> {
        self.headers
            .get("a2a-version")
            .and_then(|header| header.to_str().ok())
            .or_else(|| {
                self.query.as_deref()?.split('&').find_map(|pair| {
                    let (name, value) = pair.split_once('=')?;
                    name.eq_ignore_ascii_case("a2a-version").then_some(value)
                })
            })
            .map(str::trim)
    }
}

/// What a method answers with.
enum Outcome {
    /// One JSON-RPC result.
    Value(Value),
    /// A stream of results: what is already known, then whatever the task
    /// reports until it ends.
    Stream(Vec<Value>, Option<broadcast::Receiver<Value>>),
}

async fn dispatch<F, Fut, R>(
    call: Call,
    request: Result<Json<Value>, JsonRejection>,
    reply: F,
    tasks: Arc<tasks::Tasks>,
) -> Response
where
    F: FnOnce(Message) -> Fut,
    Fut: Future<Output = crate::Result<R>>,
    R: Into<Reply>,
{
    let request = match request {
        Ok(Json(request)) => request,
        Err(JsonRejection::JsonSyntaxError(_)) => {
            return respond(
                Value::Null,
                Err(RpcError::plain(-32700, "Invalid JSON payload")),
            );
        }
        Err(error) => {
            return (
                error.status(),
                [(header::CACHE_CONTROL, "no-store")],
                "Invalid request body",
            )
                .into_response();
        }
    };
    let id = request
        .get("id")
        .filter(|id| id.is_string() || id.is_number() || id.is_null());
    let method = request.get("method").and_then(Value::as_str);
    let (Some(id), Some(method), Some("2.0")) = (id, method, request["jsonrpc"].as_str()) else {
        return respond(Value::Null, Err(RpcError::plain(-32600, "Invalid request")));
    };
    if call.version() != Some(VERSION) {
        return respond(
            id.clone(),
            Err(RpcError::protocol(
                -32009,
                "VERSION_NOT_SUPPORTED",
                "Use A2A-Version: 1.0",
            )),
        );
    }

    let caller = &*call.caller.0;
    let params = &request["params"];
    let result = match method {
        "SendMessage" => send_message(params, caller, reply, &tasks, false).await,
        "SendStreamingMessage" => send_message(params, caller, reply, &tasks, true).await,
        "ListTasks" => tasks.list(caller, params).map(Outcome::Value),
        "GetTask" | "CancelTask" | "SubscribeToTask" => match nonempty(params.get("id")) {
            None => Err(invalid_params("Expected a task ID")),
            Some(task) => match method {
                "GetTask" => history_length(params)
                    .and_then(|history| tasks.get(caller, task, history))
                    .map(Outcome::Value),
                "CancelTask" => tasks.cancel(caller, task).map(Outcome::Value),
                _ => tasks.subscribe(caller, task).map(|(task, updates)| {
                    Outcome::Stream(vec![json!({"task": task})], Some(updates))
                }),
            },
        },
        "GetExtendedAgentCard" => Err(unsupported("Unsupported operation")),
        "CreateTaskPushNotificationConfig"
        | "GetTaskPushNotificationConfig"
        | "ListTaskPushNotificationConfigs"
        | "DeleteTaskPushNotificationConfig" => Err(RpcError::protocol(
            -32003,
            "PUSH_NOTIFICATION_NOT_SUPPORTED",
            "Push notifications are unavailable",
        )),
        _ => Err(RpcError::plain(-32601, "Method not found")),
    };
    respond(id.clone(), result)
}

async fn send_message<F, Fut, R>(
    params: &Value,
    caller: &str,
    reply: F,
    tasks: &Arc<tasks::Tasks>,
    streaming: bool,
) -> Result<Outcome, RpcError>
where
    F: FnOnce(Message) -> Fut,
    Fut: Future<Output = crate::Result<R>>,
    R: Into<Reply>,
{
    let configuration = &params["configuration"];
    if !configuration["taskPushNotificationConfig"].is_null() {
        return Err(RpcError::protocol(
            -32003,
            "PUSH_NOTIFICATION_NOT_SUPPORTED",
            "Push notifications are unavailable",
        ));
    }
    let message = &params["message"];
    let Some(message_id) =
        nonempty(message.get("messageId")).filter(|_| message["role"] == "ROLE_USER")
    else {
        return Err(invalid_params("Expected a user message with a messageId"));
    };
    // A task here runs to its end without asking for more input, so there is
    // never one a further message can be addressed to.
    if let Some(task) = nonempty(message.get("taskId")) {
        tasks.get(caller, task, Some(0))?;
        return Err(unsupported("This task accepts no further messages"));
    }
    for reference in message["referenceTaskIds"].as_array().into_iter().flatten() {
        tasks.get(caller, reference.as_str().unwrap_or_default(), Some(0))?;
    }

    let Some(parts) = message["parts"]
        .as_array()
        .filter(|parts| !parts.is_empty())
    else {
        return Err(invalid_params("Expected at least one message part"));
    };
    let mut texts = Vec::new();
    let mut data = Vec::new();
    for part in parts {
        if !part["raw"].is_null() || !part["url"].is_null() {
            return Err(unsupported_content());
        }
        match (part["text"].as_str(), part.get("data")) {
            (Some(text), None) => texts.push(text),
            (None, Some(value)) => data.push(value.clone()),
            _ => return Err(unsupported_content()),
        }
    }
    let text = texts.join("\n");
    if text.trim().is_empty() && data.is_empty() {
        return Err(invalid_params("Expected a nonempty text or data message"));
    }

    if let Some(modes) = configuration.get("acceptedOutputModes") {
        let Some(modes) = modes.as_array() else {
            return Err(invalid_params("Expected acceptedOutputModes to be a list"));
        };
        let accepted = |mode: &Value| mode == "text/plain" || mode == "application/json";
        if !modes.is_empty() && !modes.iter().any(accepted) {
            return Err(unsupported_content());
        }
    }

    let context = match nonempty(message.get("contextId")) {
        Some(context) => context.to_owned(),
        None => new_id()?,
    };
    let received = Message {
        text,
        data,
        context_id: context.clone(),
        message_id: message_id.to_owned(),
        metadata: message.get("metadata").filter(|m| m.is_object()).cloned(),
        caller: caller.to_owned(),
    };
    let reply: Reply = reply(received).await.map_err(handler_error)?.into();

    let parts_sent = reply.parts();
    let Some(work) = reply.work else {
        let message = json!({"message": {
            "contextId": context,
            "messageId": new_id()?,
            "role": "ROLE_AGENT",
            "parts": parts_sent,
        }});
        return Ok(if streaming {
            Outcome::Stream(vec![message], None)
        } else {
            Outcome::Value(message)
        });
    };

    let history = json!({
        "messageId": message_id,
        "contextId": context,
        "role": "ROLE_USER",
        "parts": parts,
    });
    let (id, task, mut updates) = tasks.start(caller, &context, history, work)?;
    if streaming {
        return Ok(Outcome::Stream(vec![json!({"task": task})], Some(updates)));
    }
    if configuration["returnImmediately"] == true {
        return Ok(Outcome::Value(json!({"task": task})));
    }
    // The channel closes when the task reaches its final state.
    while !matches!(
        updates.recv().await,
        Err(broadcast::error::RecvError::Closed)
    ) {}
    Ok(Outcome::Value(
        json!({"task": tasks.get(caller, &id, None)?}),
    ))
}

fn history_length(params: &Value) -> Result<Option<usize>, RpcError> {
    match params.get("historyLength") {
        None | Some(Value::Null) => Ok(None),
        Some(length) => length
            .as_u64()
            .map(|length| Some(length as usize))
            .ok_or_else(|| invalid_params("historyLength must be zero or more")),
    }
}

/// A handler's `Err`, as the caller may see it.
///
/// A 4xx is the caller's mistake and its message is public by construction.
/// Anything else is ours: the diagnostic is recorded here and the caller
/// receives only a message the application deliberately made public.
fn handler_error(error: crate::Error) -> RpcError {
    error.record("a2a");
    let code = if error.status().is_client_error() {
        -32602
    } else {
        -32603
    };
    RpcError::plain(code, error.client_message(false))
}

fn nonempty(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn new_id() -> Result<String, RpcError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| RpcError::plain(-32603, "Could not generate an ID"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn invalid_params(message: &'static str) -> RpcError {
    RpcError::plain(-32602, message)
}

fn unsupported(message: &'static str) -> RpcError {
    RpcError::protocol(-32004, "UNSUPPORTED_OPERATION", message)
}

fn unsupported_content() -> RpcError {
    RpcError::protocol(
        -32005,
        "CONTENT_TYPE_NOT_SUPPORTED",
        "Only text and data parts are supported",
    )
}

fn task_not_found() -> RpcError {
    RpcError::protocol(-32001, "TASK_NOT_FOUND", "Task not found")
}

struct RpcError(Value);

impl RpcError {
    fn plain(code: i32, message: &str) -> Self {
        Self(json!({"code": code, "message": message}))
    }

    fn protocol(code: i32, reason: &'static str, message: &'static str) -> Self {
        Self(json!({
            "code": code,
            "message": message,
            "data": [{
                "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                "reason": reason,
                "domain": "a2a-protocol.org",
            }],
        }))
    }
}

fn respond(id: Value, result: Result<Outcome, RpcError>) -> Response {
    let body = match result {
        Ok(Outcome::Stream(known, updates)) => return stream(id, known, updates),
        Ok(Outcome::Value(result)) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(RpcError(error)) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

/// A stream of JSON-RPC responses, one per server-sent event, that ends when
/// the task does or the process is told to stop.
fn stream(id: Value, known: Vec<Value>, updates: Option<broadcast::Receiver<Value>>) -> Response {
    let updates: Pin<Box<dyn Stream<Item = Value> + Send>> = match updates {
        // A reader that fell behind skips what it missed and still sees the
        // stream end.
        Some(updates) => Box::pin(BroadcastStream::new(updates).filter_map(Result::ok)),
        None => Box::pin(tokio_stream::empty()),
    };
    let events = tokio_stream::iter(known).chain(updates).map(move |result| {
        let body = json!({"jsonrpc": "2.0", "id": id, "result": result});
        Some(Ok::<Event, Infallible>(
            Event::default().data(body.to_string()),
        ))
    });
    let events = events.chain(tokio_stream::once(None));
    // `axum::serve` shuts down by waiting for every open connection, so a
    // stream still running would hold the process open.
    //
    // Left out of this crate's own tests: the shutdown channel is
    // process-wide, and a stream read there would race whatever the shutdown
    // tests are doing on another thread.
    #[cfg(not(test))]
    let events = events.merge(tokio_stream::once(crate::shutdown::watch()).then(
        |shutdown| async {
            shutdown.fired().await;
            None
        },
    ));
    let events = events.map_while(|event| event);
    (
        [(header::CACHE_CONTROL, "no-store")],
        Sse::new(events).keep_alive(KeepAlive::default()),
    )
        .into_response()
}

#[cfg(test)]
#[path = "tests/a2a.rs"]
mod tests;
