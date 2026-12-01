//! Calling another agent: discovery through its Agent Card, then A2A 1.0
//! JSON-RPC to the endpoint the card advertises.

use std::time::Duration;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use super::VERSION;
use crate::{Error, app_url::valid as valid_origin};

/// A message to send to another agent.
#[derive(Debug, Clone, Default)]
pub struct Outgoing {
    pub text: String,
    /// Structured values, each sent as its own `data` part.
    pub data: Vec<Value>,
    /// The conversation to continue: the `context_id` of an earlier answer.
    pub context_id: Option<String>,
    pub metadata: Option<Value>,
}

impl From<&str> for Outgoing {
    fn from(text: &str) -> Self {
        Outgoing {
            text: text.to_owned(),
            ..Outgoing::default()
        }
    }
}

impl From<String> for Outgoing {
    fn from(text: String) -> Self {
        Outgoing {
            text,
            ..Outgoing::default()
        }
    }
}

/// What another agent answered: a direct message, or a task and its result
/// so far.
#[derive(Debug, Clone)]
pub struct Received {
    /// The answer's text parts, joined by a newline. For a task, the text of
    /// its artifacts.
    pub text: String,
    /// The answer's structured `data` parts.
    pub data: Vec<Value>,
    /// The conversation, to pass back as [`Outgoing::context_id`].
    pub context_id: String,
    /// Set when the agent answered with a task.
    pub task_id: Option<String>,
    /// The task's state, such as `TASK_STATE_WORKING` or
    /// `TASK_STATE_COMPLETED`.
    pub state: Option<String>,
    /// The task's status message: its progress, or why it failed.
    pub note: Option<String>,
    /// The JSON-RPC result exactly as received.
    pub raw: Value,
}

impl Received {
    /// Whether this is a task that has not reached a final state.
    pub fn is_running(&self) -> bool {
        matches!(
            self.state.as_deref(),
            Some("TASK_STATE_SUBMITTED" | "TASK_STATE_WORKING")
        )
    }
}

/// A connection to one remote agent.
///
/// Everything a remote agent returns is untrusted input: validate it like
/// any other request data before acting on it, and never render it as
/// trusted markup.
pub struct Client {
    http: reqwest::Client,
    endpoint: String,
    card: Value,
    token: Option<String>,
}

impl Client {
    /// Read the Agent Card at `origin` and connect to its A2A 1.0 JSON-RPC
    /// endpoint.
    ///
    /// `origin` is a scheme and host with an optional port, HTTPS only;
    /// development mode also accepts loopback HTTP. The card's endpoint must
    /// be on that same origin, and redirects are not followed, so a bearer
    /// token is only ever sent to the host named here.
    pub async fn discover(origin: &str) -> crate::Result<Self> {
        Self::discover_in(origin, crate::dev::enabled()).await
    }

    pub(super) async fn discover_in(origin: &str, development: bool) -> crate::Result<Self> {
        if !valid_origin(origin, development) {
            return Err(Error::internal(format!(
                "A2A client: `{origin}` is not an HTTPS origin"
            )));
        }
        let origin = origin.trim_end_matches('/');
        // A second install is refused, which is the answer wanted: one is in
        // place.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| Error::internal(format!("A2A client: {e}")))?;

        let card_url = format!("{origin}/.well-known/agent-card.json");
        let response = http
            .get(&card_url)
            .send()
            .await
            .map_err(|e| Error::internal(format!("A2A client: {card_url}: {e}")))?;
        if !response.status().is_success() {
            return Err(Error::internal(format!(
                "A2A client: {card_url} answered {}",
                response.status()
            )));
        }
        let card: Value = response
            .json()
            .await
            .map_err(|e| Error::internal(format!("A2A client: {card_url} is not JSON: {e}")))?;

        let endpoint = card["supportedInterfaces"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|interface| {
                interface["protocolBinding"] == "JSONRPC" && interface["protocolVersion"] == VERSION
            })
            .and_then(|interface| interface["url"].as_str())
            .ok_or_else(|| {
                Error::internal(format!(
                    "A2A client: {card_url} offers no A2A {VERSION} JSON-RPC interface"
                ))
            })?
            .to_owned();
        if !endpoint.starts_with(&format!("{origin}/")) {
            return Err(Error::internal(format!(
                "A2A client: the card at {origin} points at another origin, {endpoint}"
            )));
        }

        Ok(Client {
            http,
            endpoint,
            card,
            token: None,
        })
    }

    /// Authenticate every call with this bearer token.
    pub fn bearer(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// The remote agent's card: its name, description and skills.
    pub fn card(&self) -> &Value {
        &self.card
    }

    /// Send a message and wait for the answer. An agent that answers with a
    /// task is waited on until the task ends.
    pub async fn send(&self, message: impl Into<Outgoing>) -> crate::Result<Received> {
        self.send_with(message.into(), false).await
    }

    /// Send a message without waiting for a task to end: the answer is the
    /// direct reply, or the task as it has just started. Follow a task with
    /// [`Client::task`].
    pub async fn start(&self, message: impl Into<Outgoing>) -> crate::Result<Received> {
        self.send_with(message.into(), true).await
    }

    /// A task's current state and result.
    pub async fn task(&self, id: &str) -> crate::Result<Received> {
        let result = self.call("GetTask", json!({"id": id})).await?;
        Ok(received(result))
    }

    /// Ask the agent to stop a running task.
    pub async fn cancel(&self, id: &str) -> crate::Result<Received> {
        let result = self.call("CancelTask", json!({"id": id})).await?;
        Ok(received(result))
    }

    async fn send_with(&self, outgoing: Outgoing, immediately: bool) -> crate::Result<Received> {
        let mut parts = Vec::new();
        if !outgoing.text.is_empty() {
            parts.push(json!({"text": outgoing.text}));
        }
        parts.extend(
            outgoing
                .data
                .into_iter()
                .map(|value| json!({"data": value, "mediaType": "application/json"})),
        );
        let mut message = json!({
            "messageId": new_id()?,
            "role": "ROLE_USER",
            "parts": parts,
        });
        if let Some(context) = outgoing.context_id {
            message["contextId"] = json!(context);
        }
        if let Some(metadata) = outgoing.metadata {
            message["metadata"] = metadata;
        }
        let result = self
            .call(
                "SendMessage",
                json!({
                    "message": message,
                    "configuration": {
                        "acceptedOutputModes": ["text/plain", "application/json"],
                        "returnImmediately": immediately,
                    },
                }),
            )
            .await?;
        Ok(received(result))
    }

    async fn call(&self, method: &str, params: Value) -> crate::Result<Value> {
        let mut request = self
            .http
            .post(&self.endpoint)
            .header("A2A-Version", VERSION)
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}));
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let endpoint = &self.endpoint;
        let response = request
            .send()
            .await
            .map_err(|e| Error::internal(format!("A2A client: {endpoint}: {e}")))?;
        if !response.status().is_success() {
            return Err(Error::internal(format!(
                "A2A client: {endpoint} answered {} to {method}",
                response.status()
            )));
        }
        let mut body: Value = response.json().await.map_err(|e| {
            Error::internal(format!("A2A client: {endpoint} did not answer JSON: {e}"))
        })?;
        if let Some(error) = body.get("error").filter(|error| !error.is_null()) {
            return Err(Error::internal(format!(
                "A2A client: {method} failed with {}: {}",
                error["code"],
                error["message"].as_str().unwrap_or("no message")
            )));
        }
        Ok(body["result"].take())
    }
}

/// A `SendMessage` result (`{"message": …}` or `{"task": …}`), or the bare
/// task `GetTask` and `CancelTask` answer with.
fn received(raw: Value) -> Received {
    let (message, task) = if raw["message"].is_object() {
        (Some(&raw["message"]), None)
    } else if raw["task"].is_object() {
        (None, Some(&raw["task"]))
    } else {
        (None, Some(&raw))
    };

    let mut texts = Vec::new();
    let mut data = Vec::new();
    let mut read = |parts: &Value| {
        for part in parts.as_array().into_iter().flatten() {
            if let Some(text) = part["text"].as_str() {
                texts.push(text.to_owned());
            } else if let Some(value) = part.get("data") {
                data.push(value.clone());
            }
        }
    };
    if let Some(message) = message {
        read(&message["parts"]);
    }
    for artifact in task
        .and_then(|task| task["artifacts"].as_array())
        .into_iter()
        .flatten()
    {
        read(&artifact["parts"]);
    }

    let subject = message.or(task).unwrap_or(&Value::Null);
    let text_of = |value: &Value| value.as_str().map(str::to_owned);
    Received {
        text: texts.join("\n"),
        data,
        context_id: text_of(&subject["contextId"]).unwrap_or_default(),
        task_id: task.and_then(|task| text_of(&task["id"])),
        state: task.and_then(|task| text_of(&task["status"]["state"])),
        note: task.and_then(|task| text_of(&task["status"]["message"]["parts"][0]["text"])),
        raw,
    }
}

fn new_id() -> crate::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|_| Error::internal("A2A client: could not generate a message id"))?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
