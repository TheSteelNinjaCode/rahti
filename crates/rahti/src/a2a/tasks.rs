//! The tasks a handler started with [`Reply::task`](super::Reply::task).
//!
//! Held in this process's memory and bounded: a task is a spawned future, its
//! latest status, and its result once it has one. Each belongs to the caller
//! whose credential started it, and no other caller can see it.

use std::{
    collections::{HashMap, VecDeque},
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use futures_util::FutureExt;
use serde_json::{Value, json};
use tokio::{sync::broadcast, task::AbortHandle};

use super::{Reply, RpcError, Work, invalid_params, new_id, nonempty, task_not_found, unsupported};

/// Tasks kept at once, running and finished together.
const MAX_TASKS: usize = 1_000;
/// Tasks allowed to be running at once.
const MAX_RUNNING: usize = 64;
/// How long a finished task stays readable.
const RETAIN: Duration = Duration::from_secs(60 * 60);
/// Updates a slow reader may fall behind by before it skips some.
const UPDATES: usize = 256;

const WORKING: &str = "TASK_STATE_WORKING";
const COMPLETED: &str = "TASK_STATE_COMPLETED";
const FAILED: &str = "TASK_STATE_FAILED";
const CANCELED: &str = "TASK_STATE_CANCELED";
const STATES: [&str; 8] = [
    "TASK_STATE_SUBMITTED",
    WORKING,
    COMPLETED,
    FAILED,
    CANCELED,
    "TASK_STATE_INPUT_REQUIRED",
    "TASK_STATE_REJECTED",
    "TASK_STATE_AUTH_REQUIRED",
];

#[derive(Default)]
pub(super) struct Tasks(Mutex<Store>);

#[derive(Default)]
struct Store {
    entries: HashMap<String, Entry>,
    /// Task ids, oldest first.
    order: VecDeque<String>,
}

struct Entry {
    caller: String,
    context: String,
    state: &'static str,
    /// The latest progress note, or why the task failed.
    note: Option<String>,
    timestamp: String,
    artifacts: Vec<Value>,
    history: Vec<Value>,
    /// Open while the task runs; dropping it ends every reader's stream.
    updates: Option<broadcast::Sender<Value>>,
    abort: Option<AbortHandle>,
    finished: Option<Instant>,
}

impl Entry {
    fn running(&self) -> bool {
        self.finished.is_none()
    }

    fn status(&self, id: &str) -> Value {
        let mut status = json!({"state": self.state, "timestamp": self.timestamp});
        if let Some(note) = &self.note {
            status["message"] = json!({
                "messageId": format!("{id}-status"),
                "taskId": id,
                "contextId": self.context,
                "role": "ROLE_AGENT",
                "parts": [{"text": note}],
            });
        }
        status
    }

    fn task(&self, id: &str, history: Option<usize>, artifacts: bool) -> Value {
        let kept = history
            .unwrap_or(self.history.len())
            .min(self.history.len());
        let mut task = json!({
            "id": id,
            "contextId": self.context,
            "status": self.status(id),
            "history": self.history[self.history.len() - kept..],
        });
        if artifacts {
            task["artifacts"] = json!(self.artifacts);
        }
        task
    }

    fn status_update(&self, id: &str) -> Value {
        json!({"statusUpdate": {
            "taskId": id,
            "contextId": self.context,
            "status": self.status(id),
        }})
    }

    fn send(&self, update: Value) {
        if let Some(updates) = &self.updates {
            // No reader is not a failure: the task is still readable by id.
            let _ = updates.send(update);
        }
    }

    /// Move to a final state and end every reader's stream.
    fn finish(&mut self, id: &str, state: &'static str, note: Option<String>) {
        self.state = state;
        self.note = note;
        self.timestamp = now();
        self.finished = Some(Instant::now());
        self.abort = None;
        self.send(self.status_update(id));
        self.updates = None;
    }
}

fn now() -> String {
    jiff::Timestamp::now().to_string()
}

/// Reports a running task's progress to whoever is waiting on it.
///
/// Handed to the closure given to [`Reply::task`](super::Reply::task).
#[derive(Clone)]
pub struct Progress {
    tasks: Arc<Tasks>,
    id: String,
}

impl Progress {
    /// Say what the task is doing now. A streaming caller receives it at
    /// once; a polling caller reads it as the task's status message.
    pub fn report(&self, text: impl Into<String>) {
        let mut store = self.tasks.lock();
        if let Some(entry) = store.entries.get_mut(&self.id).filter(|e| e.running()) {
            entry.note = Some(text.into());
            entry.timestamp = now();
            entry.send(entry.status_update(&self.id));
        }
    }

    /// The task's id, as the caller knows it.
    pub fn task_id(&self) -> &str {
        &self.id
    }
}

impl Tasks {
    fn lock(&self) -> MutexGuard<'_, Store> {
        // A panic while holding the lock leaves the map itself intact.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Start `work` as a task of `caller`'s, returning its id, its first
    /// snapshot, and the updates that follow.
    pub(super) fn start(
        self: &Arc<Self>,
        caller: &str,
        context: &str,
        message: Value,
        work: Work,
    ) -> Result<(String, Value, broadcast::Receiver<Value>), RpcError> {
        let id = new_id()?;
        let mut store = self.lock();
        store.prune();
        let running = store.entries.values().filter(|e| e.running()).count();
        if running >= MAX_RUNNING || store.entries.len() >= MAX_TASKS {
            return Err(RpcError::plain(-32603, "Too many tasks are in progress"));
        }

        let (updates, reader) = broadcast::channel(UPDATES);
        let run = {
            let tasks = self.clone();
            let id = id.clone();
            let progress = Progress {
                tasks: self.clone(),
                id: id.clone(),
            };
            async move {
                let result = AssertUnwindSafe(work(progress))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| Err(crate::Error::internal("an A2A task panicked")));
                tasks.complete(&id, result);
            }
        };
        let entry = Entry {
            caller: caller.to_owned(),
            context: context.to_owned(),
            state: WORKING,
            note: None,
            timestamp: now(),
            artifacts: Vec::new(),
            history: vec![message],
            updates: Some(updates),
            // Spawned under the lock, so the task cannot finish before its
            // entry exists.
            abort: Some(tokio::spawn(run).abort_handle()),
            finished: None,
        };
        let task = entry.task(&id, None, true);
        store.entries.insert(id.clone(), entry);
        store.order.push_back(id.clone());
        Ok((id, task, reader))
    }

    fn complete(&self, id: &str, result: crate::Result<Reply>) {
        let mut store = self.lock();
        let Some(entry) = store.entries.get_mut(id).filter(|e| e.running()) else {
            return;
        };
        let result = result.and_then(|reply| match reply.work {
            None => Ok(reply),
            Some(_) => Err(crate::Error::internal(
                "an A2A task returned another task instead of a result",
            )),
        });
        match result {
            Ok(reply) => {
                let artifact = json!({
                    "artifactId": format!("{id}-result"),
                    "name": "result",
                    "parts": reply.parts(),
                });
                entry.send(json!({"artifactUpdate": {
                    "taskId": id,
                    "contextId": entry.context,
                    "artifact": artifact,
                    "lastChunk": true,
                }}));
                entry.artifacts.push(artifact);
                entry.finish(id, COMPLETED, None);
            }
            Err(error) => {
                error.record("a2a");
                entry.finish(id, FAILED, Some(error.client_message(false).to_owned()));
            }
        }
    }

    fn owned<'a>(store: &'a mut Store, caller: &str, id: &str) -> Result<&'a mut Entry, RpcError> {
        store
            .entries
            .get_mut(id)
            .filter(|entry| entry.caller == caller)
            .ok_or_else(task_not_found)
    }

    pub(super) fn get(
        &self,
        caller: &str,
        id: &str,
        history: Option<usize>,
    ) -> Result<Value, RpcError> {
        let mut store = self.lock();
        Ok(Self::owned(&mut store, caller, id)?.task(id, history, true))
    }

    pub(super) fn cancel(&self, caller: &str, id: &str) -> Result<Value, RpcError> {
        let mut store = self.lock();
        let entry = Self::owned(&mut store, caller, id)?;
        if !entry.running() {
            return Err(RpcError::protocol(
                -32002,
                "TASK_NOT_CANCELABLE",
                "The task has already finished",
            ));
        }
        if let Some(abort) = entry.abort.take() {
            abort.abort();
        }
        entry.finish(id, CANCELED, None);
        Ok(entry.task(id, None, true))
    }

    /// A running task's snapshot and the updates after it, taken together so
    /// none falls between them.
    pub(super) fn subscribe(
        &self,
        caller: &str,
        id: &str,
    ) -> Result<(Value, broadcast::Receiver<Value>), RpcError> {
        let mut store = self.lock();
        let entry = Self::owned(&mut store, caller, id)?;
        let Some(updates) = &entry.updates else {
            return Err(unsupported("The task has already finished"));
        };
        Ok((entry.task(id, None, true), updates.subscribe()))
    }

    pub(super) fn list(&self, caller: &str, params: &Value) -> Result<Value, RpcError> {
        let page_size = match params.get("pageSize") {
            None | Some(Value::Null) => 50,
            Some(size) => size
                .as_u64()
                .filter(|size| (1..=100).contains(size))
                .ok_or_else(|| invalid_params("pageSize must be between 1 and 100"))?
                as usize,
        };
        let offset = match nonempty(params.get("pageToken")) {
            None => 0,
            Some(token) => token
                .parse::<usize>()
                .map_err(|_| invalid_params("Unknown pageToken"))?,
        };
        let state = match params.get("status") {
            None | Some(Value::Null) => None,
            Some(state) => Some(
                state
                    .as_str()
                    .filter(|state| STATES.contains(state))
                    .ok_or_else(|| invalid_params("Unknown task status"))?,
            ),
        };
        let context = nonempty(params.get("contextId"));
        let history = super::history_length(params)?;
        let artifacts = params["includeArtifacts"] == true;

        let store = self.lock();
        // Newest first.
        let matching: Vec<(&String, &Entry)> = store
            .order
            .iter()
            .rev()
            .filter_map(|id| store.entries.get(id).map(|entry| (id, entry)))
            .filter(|(_, entry)| entry.caller == caller)
            .filter(|(_, entry)| context.is_none_or(|context| entry.context == context))
            .filter(|(_, entry)| state.is_none_or(|state| entry.state == state))
            .collect();
        let tasks: Vec<Value> = matching
            .iter()
            .skip(offset)
            .take(page_size)
            .map(|(id, entry)| entry.task(id, history, artifacts))
            .collect();
        let next = offset + tasks.len();
        Ok(json!({
            "tasks": tasks,
            "totalSize": matching.len(),
            "pageSize": page_size,
            "nextPageToken": if next < matching.len() { next.to_string() } else { String::new() },
        }))
    }
}

impl Store {
    /// Forget finished tasks that are past their keep, then the oldest
    /// finished ones while the store is full.
    fn prune(&mut self) {
        let now = Instant::now();
        let entries = &mut self.entries;
        entries.retain(|_, entry| {
            entry
                .finished
                .is_none_or(|finished| now.duration_since(finished) < RETAIN)
        });
        while entries.len() >= MAX_TASKS {
            let Some(oldest) = self
                .order
                .iter()
                .find(|id| entries.get(*id).is_some_and(|entry| !entry.running()))
                .cloned()
            else {
                break;
            };
            entries.remove(&oldest);
        }
        self.order.retain(|id| entries.contains_key(id));
    }
}
