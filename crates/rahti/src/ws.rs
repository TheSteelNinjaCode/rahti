//! Holding a line open to the browser.
//!
//! An rpc is a question with one answer, and a stream is an answer that
//! arrives in pieces. A socket is the third shape: both sides may speak, at
//! any time, for as long as the page is open. The client half is
//! `pp.socket(…)` in the bundled runtime; this module is the server half,
//! and `#[socket]` is what puts a function on it:
//!
//! ```
//! # use rahti::socket;
//! use rahti::ws::Socket;
//!
//! #[socket]
//! pub async fn echo(label: String, mut socket: Socket) {
//!     while let Ok(Some(text)) = socket.recv::<String>().await {
//!         if !socket.send(&format!("{label}: {text}")).await {
//!             break; // The browser is gone.
//!         }
//!     }
//! }
//! ```
//!
//! From the browser:
//!
//! ```js
//! const sock = pp.socket("echo", { label: "you" }, {
//!     onMessage: value => append(value),
//! });
//! sock.send("hello");
//! ```
//!
//! ## The wire
//!
//! Every socket connects to one endpoint, [`WS_PATH`], naming its function in
//! the `name` query parameter. The arguments do not travel in the URL — a URL
//! is logged by every proxy on the way — but as the first text frame, one
//! JSON object, exactly the payload `pp.rpc` would have posted. Every frame
//! after that is one JSON value, in either direction.
//! The browser sends `{"__pp":"ping"}` to check a quiet connection. The
//! socket pump answers `{"__pp":"pong"}` before application code sees it;
//! single-key `__pp` control frames are reserved by the wire.
//!
//! One endpoint rather than one per page because an upgrade is a GET, and the
//! page already owns GET on its own URL. The names are therefore
//! application-wide, like component rpc names, and checked for collisions the
//! same way: at build time from the scan, and again at startup over
//! everything the linker actually assembled.
//!
//! ## Who may connect
//!
//! A browser sends `Origin` on every WebSocket handshake and cookies with it,
//! and nothing in the same-origin policy stops another site from opening one.
//! So the handshake is refused when `Origin` disagrees with `Host` — the
//! WebSocket counterpart of the rpc CSRF check. A request with no `Origin` at
//! all is a non-browser client and passes; it holds no cookies worth
//! forging.
//!
//! `#[socket(auth)]` refuses the handshake with a 401 unless the request
//! carries a session, before the connection is upgraded. Inside the handler,
//! `rahti::auth::session()` answers the way it does in an rpc.
//!
//! ## Failure
//!
//! There is no status line inside an open connection, so failure is a frame:
//! `{"error": "…"}`, the same shape an rpc failure travels as, followed by a
//! close. The client runtime hands it to `onError`. A handler that returns
//! `rahti::Result<()>` gets this for free on `Err`; a handler that returns
//! nothing simply closes when it returns.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::Query;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade, close_code};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use futures_util::{FutureExt, SinkExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};

use super::error::Error;
use super::rpc::{json_error, unfit};

#[cfg(test)]
#[path = "tests/ws.rs"]
mod tests;

/// Where every socket connects. The function is named in the `name` query
/// parameter; everything else waits for the first frame.
// The path carries the PulsePoint runtime's name, not this framework's: the
// client half is the same `pp.socket(…)` whichever backend serves it, so
// every backend answers on the same endpoint.
pub const WS_PATH: &str = "/__pulsepoint/ws";

/// PulsePoint control frames have exactly one `__pp` key. Other objects,
/// including application values that happen to contain `__pp`, pass through.
fn control_frame(text: &str) -> Option<bool> {
    // Most frames are the application's, and are parsed once, by `recv`.
    if !text.contains("\"__pp\"") {
        return None;
    }
    let Value::Object(map) = serde_json::from_str::<Value>(text).ok()? else {
        return None;
    };
    if map.len() != 1 {
        return None;
    }
    Some(map.get("__pp")?.as_str() == Some("ping"))
}

/// How long the server waits for the first frame — the arguments — before
/// giving up on a connection that opened and said nothing.
const ARGS_TIMEOUT: Duration = Duration::from_secs(10);

/// How far either side may run ahead before the pump applies backpressure.
const CHANNEL_CAPACITY: usize = 32;

/// How large one message from the browser may be when nothing says otherwise.
///
/// What an rpc's JSON may be. A connection holds the messages its handler has
/// not read yet, so the limit is also what bounds its memory.
pub const DEFAULT_MAX_SOCKET: usize = 1024 * 1024;

/// Read instead of [`DEFAULT_MAX_SOCKET`], in bytes.
pub const MAX_SOCKET_ENV: &str = "RAHTI_MAX_SOCKET";

/// The limit on one message from the browser, its arguments included. Read
/// from the environment once.
pub fn max_socket() -> usize {
    static VALUE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *VALUE.get_or_init(|| {
        super::upload::size_from_env(MAX_SOCKET_ENV)
            .filter(|limit| *limit > 0)
            .unwrap_or(DEFAULT_MAX_SOCKET)
    })
}

/// What a connection reserves for reading, for as long as it is open.
///
/// The library's own choice is 128 KiB, which is most of what a quiet
/// connection costs. A longer message still arrives whole, and one of a
/// megabyte takes as long to read.
const READ_BUFFER: usize = 8 * 1024;

/// How often the pump asks whether the browser is still there.
///
/// A connection quiet for one whole period is pinged, and one that lets the
/// next period pass without a word is dropped. Every WebSocket client answers
/// a ping by itself, whatever its page is doing.
const LISTEN_PERIOD: Duration = Duration::from_secs(super::stalled::PATIENCE.as_secs() / 2);

fn listen_period(name: &str) -> Duration {
    if cfg!(test) && name.starts_with("test_ws_quick") {
        return Duration::from_millis(500);
    }
    LISTEN_PERIOD
}

/// The browser took nothing for as long as it may.
struct Gone;

/// Whether a frame had to wait for the browser to make room for it.
struct Waited(bool);

/// Write one frame, or find that nobody is reading.
///
/// A write waits when the network's buffers are full, and nothing is read
/// meanwhile, so no ping can tell. A browser that stopped reading would hold
/// its handler, and every room that sends to it, for as long as it stayed
/// connected.
async fn deliver(ws: &mut WebSocket, message: Message, period: Duration) -> Result<Waited, Gone> {
    let size = match &message {
        Message::Text(text) => text.len(),
        _ => 0,
    };
    let limit = super::stalled::patience(period * 2, size);
    let started = tokio::time::Instant::now();
    match tokio::time::timeout(limit, ws.send(message)).await {
        Ok(Ok(())) => Ok(Waited(started.elapsed() > Duration::from_millis(50))),
        _ => Err(Gone),
    }
}

/// How long a refused connection stays open after its close frame. The rest
/// of an oversized message is still arriving, and closing on unread bytes
/// resets the connection, which can take the refusal with it.
const LINGER: Duration = Duration::from_secs(2);

/// How long the pump waits to be told what a panic said. It is told as soon
/// as the unwinding ends, unless the socket had gone to a task of its own.
const CRASH_TOLD: Duration = Duration::from_secs(1);

/// The shim `#[socket]` writes, type-erased so entries of different
/// signatures sit in one collection — the socket counterpart of `RpcHandler`.
pub type SocketHandler = fn(Map<String, Value>, Socket) -> Pin<Box<dyn Future<Output = ()> + Send>>;

/// One `#[socket]`, submitted by the macro at the point it is written.
///
/// Found at link time, like an `RpcEntry`: the linker is the one place every
/// socket in the binary is present at once, whichever file each was written
/// in.
pub struct SocketEntry {
    /// The name the browser connects with, which is the function's own.
    pub name: &'static str,
    /// Where it was written, for the message when two of them collide.
    pub source: &'static str,
    /// `#[socket(auth)]`: refuse the handshake without a session.
    pub auth: bool,
    pub handler: SocketHandler,
}

inventory::collect!(SocketEntry);

/// Every registered socket, in whatever order the linker produced.
fn entries() -> impl Iterator<Item = &'static SocketEntry> {
    inventory::iter::<SocketEntry>.into_iter()
}

/// Refuse a binary in which two sockets answer to one name.
///
/// The same rule, and the same reason, as `check_rpc_names`: the client sends
/// a name and nothing else, so the names have to differ across everything
/// linked into the binary.
pub fn check_socket_names() {
    let all: Vec<&SocketEntry> = entries().collect();
    if let Some((first, second)) = duplicate(&all) {
        panic!(
            "rahti: two sockets are named `{}`.\n  {}\n  {}\n  \
             The client connects with a name and nothing else, so the names \
             have to differ across everything linked into this binary.",
            first.name, first.source, second.source
        );
    }
}

/// The first pair sharing a name, if there is one. Separated from the panic
/// so the rule can be tested without a binary that refuses to start.
fn duplicate<'a>(entries: &[&'a SocketEntry]) -> Option<(&'a SocketEntry, &'a SocketEntry)> {
    let mut seen: Vec<&'a SocketEntry> = Vec::new();
    for entry in entries {
        if let Some(other) = seen.iter().find(|s| s.name == entry.name) {
            return Some((other, entry));
        }
        seen.push(entry);
    }
    None
}

/// The socket endpoint, as one merged `Router`.
///
/// Called by the generated router when the app declares a `#[socket]`
/// anywhere. Carries its own auth layer for the same two reasons the rpc
/// router does: `#[socket(auth)]` is a check against the session, and a
/// handler may want to know who connected.
pub fn routes() -> Router {
    check_socket_names();
    Router::new()
        .route(WS_PATH, get(upgrade))
        .layer(super::auth::layer())
}

/// The handshake: who is calling, whether they may, and then the upgrade.
///
/// Everything that can be refused is refused here, as an ordinary HTTP
/// response, because this is the last moment one can be sent — past the
/// upgrade there is no status line left.
async fn upgrade(
    ws: WebSocketUpgrade,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = check_origin(&headers) {
        return response;
    }

    let name = match params.get("name").map(String::as_str) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => {
            return json_error(
                StatusCode::BAD_REQUEST,
                "rahti: this connection named no socket.\n  \
                 Open it as `pp.socket(\"name\", { … })` — the client runtime \
                 sends the name in the `name` query parameter.",
            );
        }
    };

    let Some(entry) = entries().find(|entry| entry.name == name) else {
        return json_error(
            StatusCode::NOT_FOUND,
            format!(
                "rahti: no socket named `{name}`.\n  \
                 Mark the function `#[socket]` — the name the client connects \
                 with is the function's own."
            ),
        );
    };

    // Before the upgrade, so the refusal is a 401 the client can read rather
    // than a connection that opens and immediately closes.
    let session = super::auth::session();
    if entry.auth && session.is_none() {
        return json_error(
            StatusCode::UNAUTHORIZED,
            format!(
                "rahti: the socket `{name}` needs a signed-in session.\n  \
                 It is `#[socket(auth)]`, so it answers only while the browser \
                 is carrying one — sign in, or drop the `auth` if the socket \
                 is meant to be open."
            ),
        );
    }

    let handler = entry.handler;
    let ws = ws
        .read_buffer_size(READ_BUFFER)
        .max_message_size(max_socket())
        .max_frame_size(max_socket());
    ws.on_upgrade(move |socket| {
        // The upgrade callback runs outside the request that carried the
        // cookie, so the session read above is scoped back in — which is what
        // lets a handler call `rahti::auth::session()` and get the visitor
        // who opened the connection.
        super::auth::scope_session(session, run(name, handler, socket))
    })
}

/// One connection, from first frame to close.
async fn run(name: String, handler: SocketHandler, mut ws: WebSocket) {
    let args = match first_frame(&mut ws).await {
        Ok(Some(args)) => args,
        // Closed before saying anything — a refresh mid-handshake. Not an
        // error, and nobody left to tell.
        Ok(None) => return,
        Err(FirstFrame::TooLarge) => return refuse_size(&name, &mut ws).await,
        Err(FirstFrame::Unreadable(message)) => {
            super::dev::record_server("error", "socket", &message);
            let _ = ws.send(Message::Text(error_frame(&message).into())).await;
            let _ = ws.send(Message::Close(None)).await;
            return;
        }
    };

    let socket_name = name.clone();
    let (socket, crash) = Socket::drive(name, ws);
    if let Err(panic_payload) = std::panic::AssertUnwindSafe(handler(args, socket))
        .catch_unwind()
        .await
    {
        let reason = panic_payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| panic_payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("socket handler panicked");
        super::dev::record_server(
            "error",
            "socket",
            &format!("rahti: socket `{socket_name}` panicked: {reason}"),
        );
        // What an rpc that panics answers, in the frame an `Err` answers with.
        let error = Error::internal(reason);
        let _ = crash.send(error.client_message(super::dev::enabled()).to_string());
    }
}

/// Whether reading failed because the browser sent more than [`max_socket`].
///
/// The WebSocket library's own type is not reachable through axum's error, so
/// this reads its words; the tests hold them.
fn too_large(error: &axum::Error) -> bool {
    error.to_string().contains("Message too long")
}

/// Refuse a message over the limit: the error frame, then the close code that
/// says so (1009), which no `pp.socket` reconnects after.
async fn refuse_size(name: &str, ws: &mut WebSocket) {
    let limit = max_socket();
    let error = Error::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "rahti: the socket `{name}` was sent a message over its limit of {limit} bytes.\n  \
             Send data that large through an rpc, as an `RpcFile`, or raise \
             `{MAX_SOCKET_ENV}`."
        ),
    );
    error.record("socket");
    let message = error_frame(error.client_message(super::dev::enabled()));
    let refusal = async {
        let _ = ws.send(Message::Text(message.into())).await;
        let _ = ws
            .send(Message::Close(Some(CloseFrame {
                code: close_code::SIZE,
                reason: "message too large".into(),
            })))
            .await;
        tokio::time::sleep(LINGER).await;
    };
    tokio::select! {
        _ = tokio::time::timeout(LINGER * 2, refusal) => {}
        _ = super::shutdown::watch().fired() => {}
    }
}

/// Why the first frame did not become arguments.
enum FirstFrame {
    TooLarge,
    Unreadable(String),
}

/// The first text frame: the arguments, as one JSON object.
///
/// `Ok(None)` is a connection that closed first. `Err` is a frame that was
/// sent and could not be read — worth an error frame back, because someone
/// wrote a client that almost speaks the wire.
async fn first_frame(ws: &mut WebSocket) -> Result<Option<Map<String, Value>>, FirstFrame> {
    let frame = tokio::time::timeout(ARGS_TIMEOUT, async {
        loop {
            match ws.recv().await {
                Some(Ok(Message::Text(text))) => return Ok(Some(text)),
                Some(Ok(Message::Close(_))) => {
                    // Reading the peer's close queues its acknowledgement.
                    let _ = ws.flush().await;
                    return Ok(None);
                }
                None => return Ok(None),
                // Ping and pong are answered below this API; binary has no
                // place in a JSON wire and is ignored the way stray frames
                // are everywhere else in it.
                Some(Ok(_)) => continue,
                Some(Err(error)) if too_large(&error) => return Err(FirstFrame::TooLarge),
                Some(Err(_)) => return Ok(None),
            }
        }
    })
    .await
    .map_err(|_| {
        FirstFrame::Unreadable(
            "rahti: a socket opened and sent no arguments.\n  \
             The first frame is the payload — one JSON object, `{}` when the \
             function takes nothing. `pp.socket` sends it on open."
                .to_string(),
        )
    })??;

    let Some(text) = frame else {
        return Ok(None);
    };

    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        Ok(_) | Err(_) => Err(FirstFrame::Unreadable(
            "rahti: the first frame of a socket is not a JSON object.\n  \
             Arguments are named, so they arrive as `{ \"room\": … }` — \
             `pp.socket(\"name\", { room })` is what sends them."
                .to_string(),
        )),
    }
}

/// What a socket sends: any value Serde writes, or an [`Encoded`] one.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be sent over a socket",
    label = "add `#[derive(serde::Serialize)]` to `{Self}`",
    note = "a frame is one JSON value, so its type implements `serde::Serialize`; one frame for many browsers is a `rahti::ws::Encoded<T>`"
)]
pub trait SocketFrame {
    /// The frame as JSON, or `None` for a value that has none.
    #[doc(hidden)]
    fn json(&self) -> Option<Utf8Bytes>;
}

impl<T: Serialize> SocketFrame for T {
    fn json(&self) -> Option<Utf8Bytes> {
        match serde_json::to_string(self) {
            Ok(json) => {
                super::exact::notice::<T>("a socket sends", &json);
                Some(json.into())
            }
            Err(e) => {
                super::dev::record_server(
                    "error",
                    "socket",
                    &format!("rahti: a socket frame cannot be written as JSON — {e}"),
                );
                None
            }
        }
    }
}

impl<T> SocketFrame for Encoded<T> {
    fn json(&self) -> Option<Utf8Bytes> {
        self.0.json.clone()
    }
}

/// One frame for many browsers: written as JSON once, when it is made, and
/// shared by every socket that sends it.
///
/// A `tokio::sync::broadcast` channel carries it and each handler sends what
/// it hears. The script receives a `T`, checked like any other frame, and the
/// handler still reads the value: `post.author` is the `T`'s own field.
///
/// ```
/// use rahti::ws::{Encoded, Socket};
/// use tokio::sync::broadcast;
///
/// #[derive(serde::Serialize)]
/// pub struct Post { pub author: String, pub text: String }
///
/// async fn listen(me: String, socket: Socket, mut posts: broadcast::Receiver<Encoded<Post>>) {
///     while let Ok(post) = posts.recv().await {
///         let post: Encoded<Post> = post;
///         if post.author != me && !socket.send(&post).await {
///             break;
///         }
///     }
/// }
/// ```
pub struct Encoded<T>(Arc<EncodedFrame<T>>);

struct EncodedFrame<T> {
    value: T,
    json: Option<Utf8Bytes>,
}

impl<T: Serialize> Encoded<T> {
    /// Write the value as JSON. One that cannot be is logged as an error, and
    /// sending it answers `false`, as with any other frame.
    pub fn new(value: T) -> Self {
        let json = value.json();
        Self(Arc::new(EncodedFrame { value, json }))
    }
}

impl<T> Encoded<T> {
    /// How long the frame is, in bytes.
    pub fn size(this: &Self) -> usize {
        this.0.json.as_ref().map_or(0, |json| json.len())
    }
}

/// Another handle to the same frame.
impl<T> Clone for Encoded<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::ops::Deref for Encoded<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0.value
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Encoded<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Encoded").field(&self.0.value).finish()
    }
}

/// A type a `#[socket]` parameter can have: anything Serde reads from the
/// first frame's JSON.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a `#[socket]` parameter",
    label = "add `#[derive(serde::Deserialize)]` to `{Self}`",
    note = "a socket's arguments arrive as JSON in its first frame, so each type is owned and implements `serde::Deserialize`; the connection itself is the `Socket` parameter",
    note = "run: cargo rahti explain RAHTI_SOCKET_ARGUMENT"
)]
pub trait SocketArgument: DeserializeOwned {}
impl<T: DeserializeOwned> SocketArgument for T {}

/// Read one argument out of the first frame, by the parameter's own name.
///
/// The socket half of `RpcCall::arg`, minus the multipart fallback: the wire
/// is JSON end to end, so a value either fits or the message says where and
/// why not. The value itself is never in it: the message is logged and shown.
/// Called by the shim `#[socket]` writes; `func` is only here for the error.
pub fn arg<T: SocketArgument>(
    args: &Map<String, Value>,
    func: &str,
    name: &str,
) -> Result<T, String> {
    let value = args.get(name);
    T::deserialize(value.unwrap_or(&Value::Null)).map_err(|_| {
        let problem = unfit::<T>(name, value).problem;
        format!(
            "rahti: `{func}` could not read its `{name}` argument: {problem}.\n  \
             The browser opens `pp.socket(\"{func}\", {{ {name}: … }})`, and \
             the value has to match the parameter's type."
        )
    })
}

/// Refuse a connection whose arguments could not be read: the error frame,
/// then the close. Takes the socket because the conversation is over.
pub async fn refuse(socket: Socket, message: String) {
    super::dev::record_server("error", "socket", &message);
    socket.sender.error(&message).await;
}

/// A handler that returned `Err`: the same error frame, sent on the
/// [`ErrorSender`] the shim kept, because the handler consumed the socket
/// itself.
///
/// Logged the way an rpc failure is: an expected 4xx refusal ("that worker is
/// not running") as a warning, a 5xx as an error. The frame carries the
/// client-safe message, so an unexpected production failure is redacted here
/// exactly as it is in an rpc response.
pub async fn failed(sender: &ErrorSender, error: Error) {
    error.record("socket");
    sender
        .0
        .error(error.client_message(super::dev::enabled()))
        .await;
}

/// What the shim `#[socket]` writes keeps while its handler holds the
/// socket: the way an `Err` reaches the browser, through [`failed`]. It
/// carries the error frame and the close, and nothing else.
#[doc(hidden)]
pub struct ErrorSender(SocketSender);

/// The [`ErrorSender`] of a connection. Called by the shim `#[socket]`
/// writes, before the handler takes the socket.
#[doc(hidden)]
pub fn error_sender(socket: &Socket) -> ErrorSender {
    ErrorSender(socket.sender.clone())
}

/// `{"error": "…"}` — the frame shape the client runtime hands to `onError`.
/// Reserved on this wire the way the key is reserved in an rpc failure.
fn error_frame(message: &str) -> String {
    serde_json::json!({ "error": message }).to_string()
}

/// Refuse a handshake whose `Origin` disagrees with `Host`.
///
/// The same-origin policy does not cover WebSockets: another site's page can
/// open one here and the browser will attach the cookies. What that page
/// cannot do is forge its `Origin` header. Comparing authorities — not
/// schemes, which a TLS-terminating proxy rewrites — is the whole check.
#[allow(clippy::result_large_err)]
fn check_origin(headers: &HeaderMap) -> Result<(), Response> {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        // No `Origin` is a non-browser client: it carries no ambient cookies
        // for anyone to abuse, so there is nothing here to defend.
        return Ok(());
    };

    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    let origin_host = origin
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(origin);

    if !host.is_empty() && origin_host.eq_ignore_ascii_case(host) {
        return Ok(());
    }

    Err(json_error(
        StatusCode::FORBIDDEN,
        format!(
            "rahti: this socket handshake came from `{origin}`, and this \
             server is `{host}`.\n  \
             Sockets are same-origin: the page that opens one has to be \
             served by the host it connects to."
        ),
    ))
}

// ------------------------------------------------------------------ socket

/// The close a conversation ends with. It carries a code because one that
/// carries none reads as a dropped connection in the browser.
fn normal_close() -> Message {
    Message::Close(Some(CloseFrame {
        code: close_code::NORMAL,
        reason: "".into(),
    }))
}

/// What the pump is told to do, from however many senders exist.
enum Outgoing {
    Frame(Utf8Bytes),
    Close,
}

/// One open connection, as the handler holds it.
///
/// The last parameter of every `#[socket]` function. Receiving needs `&mut`;
/// sending does not, and [`Socket::typed_sender`] hands out a clone that
/// another task may hold.
///
/// Dropping it closes the connection, so a handler that returns is a
/// conversation that ends.
pub struct Socket {
    /// The function this connection is speaking to, for error messages.
    name: String,
    sender: SocketSender,
    /// Each message with its share of the connection's memory, given back
    /// when the handler takes it.
    incoming: mpsc::Receiver<(String, OwnedSemaphorePermit)>,
    /// Set when a panic is what let go of the socket.
    crashed: Arc<AtomicBool>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.crashed.store(true, Ordering::Release);
        }
    }
}

impl Socket {
    /// Put the raw connection on a pump and hand back the two ends.
    ///
    /// One task owns the `WebSocket` and both directions cross it, which is
    /// what lets [`SocketSender`] be a clonable mpsc handle rather than half
    /// a split — and gives shutdown one place to close every connection from.
    ///
    /// The second value is for a handler that panics: what is sent on it is
    /// the last frame the browser gets.
    fn drive(name: String, mut ws: WebSocket) -> (Socket, oneshot::Sender<String>) {
        let (out_tx, mut out_rx) = mpsc::channel::<Outgoing>(CHANNEL_CAPACITY);
        let (in_tx, in_rx) = mpsc::channel(CHANNEL_CAPACITY);
        let (crash, mut crash_rx) = oneshot::channel::<String>();
        let crashed = Arc::new(AtomicBool::new(false));

        let pump_name = name.clone();
        let pump_crashed = crashed.clone();
        tokio::spawn(async move {
            let name = pump_name;
            // Messages the handler has not read may weigh one message's limit
            // together. The pump reads while a byte of that is free, so a
            // connection holds less than twice the limit.
            let room_size = max_socket().min(u32::MAX as usize);
            let room = Arc::new(Semaphore::new(room_size));

            let period = listen_period(&name);
            let mut listen = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            listen.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let (mut heard, mut pinged) = (true, false);
            let (mut running, mut oversized) = (true, false);

            // Subscribed before the loop: a receiver only hears what is sent
            // after it subscribes.
            let shutdown = super::shutdown::watch();
            tokio::pin! {
                let stopped = shutdown.fired();
            }

            loop {
                tokio::select! {
                    out = out_rx.recv() => match out {
                        Some(Outgoing::Frame(text)) => {
                            match deliver(&mut ws, Message::Text(text), period).await {
                                Err(Gone) => break,
                                // Room was made for it, so somebody reads. An
                                // answer to a ping may have waited meanwhile.
                                Ok(Waited(true)) => heard = true,
                                Ok(Waited(false)) => {}
                            }
                        }
                        // `None` is every sender dropped — the handler
                        // returned. Either way the close is said out loud,
                        // with the normal code: a close that carries none
                        // reads as a dropped connection in the browser, which
                        // would reconnect and run the handler again.
                        Some(Outgoing::Close) | None => {
                            // Unwinding lets go of the socket a moment before
                            // the panic has been told as a message.
                            if pump_crashed.load(Ordering::Acquire) {
                                let mut message = super::error::UNEXPECTED_ERROR.to_string();
                                if running {
                                    let told = tokio::time::timeout(CRASH_TOLD, crash_rx).await;
                                    if let Ok(Ok(told)) = told {
                                        message = told;
                                    }
                                }
                                let _ = deliver(&mut ws, Message::Text(error_frame(&message).into()), period).await;
                            }
                            let _ = deliver(&mut ws, normal_close(), period).await;
                            break;
                        }
                    },
                    // A room may still hold a sender of a handler that is no
                    // longer there, which keeps the queue above open.
                    told = &mut crash_rx, if running => match told {
                        Ok(message) => {
                            while let Ok(Outgoing::Frame(text)) = out_rx.try_recv() {
                                if deliver(&mut ws, Message::Text(text), period).await.is_err() {
                                    break;
                                }
                            }
                            let _ = deliver(&mut ws, Message::Text(error_frame(&message).into()), period).await;
                            let _ = deliver(&mut ws, normal_close(), period).await;
                            break;
                        }
                        Err(_) => running = false,
                    },
                    _ = listen.tick() => {
                        // While the queue is full nothing is read, an answer
                        // to a ping included, so silence says nothing then.
                        let reading = in_tx.is_closed()
                            || (in_tx.capacity() > 0 && room.available_permits() > 0);
                        if heard || !reading {
                            (heard, pinged) = (false, false);
                        } else if pinged {
                            // Gone without a close: a network lost, a device
                            // asleep. Nobody is there to be told.
                            break;
                        } else {
                            pinged = true;
                            if deliver(&mut ws, Message::Ping(Default::default()), period).await.is_err() {
                                break;
                            }
                        }
                    }
                    // Wait for input capacity inside the selectable read.
                    // The handler may need us to drain its replies before
                    // it can read again. A dropped receiver still allows
                    // the pump to flush a final error frame and close.
                    (permit, msg) = async {
                        let permit = in_tx.reserve().await.ok();
                        drop(room.acquire().await);
                        let msg = ws.recv().await;
                        heard = true;
                        (permit, msg)
                    } => match msg {
                        Some(Ok(Message::Text(text))) => {
                            if let Some(is_ping) = control_frame(&text) {
                                if is_ping
                                    && deliver(&mut ws, Message::Text(r#"{"__pp":"pong"}"#.into()), period).await.is_err()
                                {
                                    break;
                                }
                                continue;
                            }
                            if let Some(permit) = permit {
                                // Only this task takes from the room, so what
                                // is free now cannot be less in a moment.
                                let weight = text.len().min(room.available_permits()) as u32;
                                if let Ok(weight) = room.clone().try_acquire_many_owned(weight) {
                                    permit.send((text.to_string(), weight));
                                }
                            }
                        }
                        Some(Ok(Message::Close(_))) => {
                            // Reading the peer's close queues its acknowledgement.
                            let _ = ws.flush().await;
                            break;
                        }
                        None => break,
                        Some(Ok(_)) => {}
                        Some(Err(error)) if too_large(&error) => {
                            oversized = true;
                            break;
                        }
                        Some(Err(_)) => break,
                    },
                    // `axum::serve` waits for open connections on shutdown,
                    // and an open socket never finishes on its own — the same
                    // reason every long-lived response in this crate watches.
                    _ = &mut stopped => {
                        let _ = ws.send(Message::Close(None)).await;
                        break;
                    }
                }
            }
            if oversized {
                // The handler learns that the conversation is over now, not
                // once the browser has been told.
                drop((in_tx, out_rx));
                refuse_size(&name, &mut ws).await;
            }
        });

        let socket = Socket {
            name,
            sender: SocketSender { tx: out_tx },
            incoming: in_rx,
            crashed,
        };
        (socket, crash)
    }

    /// Send one value. `false` means the browser is gone — navigated away, or
    /// closed the tab — and is the signal to stop, not an error to report.
    /// The same contract as `TypedRpcSender::send`.
    pub async fn send<T: SocketFrame>(&self, value: &T) -> bool {
        self.sender.send(value).await
    }

    /// The next value the browser sent.
    ///
    /// `Ok(None)` is the connection closing, which is how every socket
    /// conversation eventually ends — the natural loop is
    /// `while let Some(v) = socket.recv().await?`. `Err` is a frame that
    /// arrived and does not fit `T`; returned rather than skipped because a
    /// frame the handler cannot read is a client bug worth surfacing, and
    /// `?` in a fallible handler sends it back as the error frame. The error
    /// names the part that does not fit, as `frame.to`, and never the value.
    pub async fn recv<T: DeserializeOwned>(&mut self) -> crate::Result<Option<T>> {
        let Some(text) = self.text().await else {
            return Ok(None);
        };
        match serde_json::from_str::<T>(&text) {
            Ok(value) => Ok(Some(value)),
            Err(_) => {
                let problem = match serde_json::from_str::<Value>(&text) {
                    Ok(value) => unfit::<T>("frame", Some(&value)).problem,
                    Err(_) => "it is not JSON".to_string(),
                };
                Err(Error::new(
                    StatusCode::BAD_REQUEST,
                    format!(
                        "rahti: `{}` could not read a frame: {problem}.\n  \
                         Each frame is one JSON value, and it has to match the \
                         type `recv` asks for.",
                        self.name
                    ),
                ))
            }
        }
    }

    /// The next frame as it arrived, for a handler that would rather read it
    /// itself. `None` is the connection closing.
    pub async fn text(&mut self) -> Option<String> {
        self.incoming.recv().await.map(|(text, _)| text)
    }

    /// A sending handle for one frame type, which another task may hold.
    ///
    /// Cloneable, and a send that returns `false` is a connection to forget.
    pub fn typed_sender<T: SocketFrame>(&self) -> TypedSocketSender<T> {
        TypedSocketSender(self.sender.clone(), std::marker::PhantomData)
    }

    /// Whether the connection is still open, without sending anything.
    pub fn is_open(&self) -> bool {
        self.sender.is_open()
    }

    /// Say goodbye first. Dropping the socket closes it too; this is for
    /// closing while the value is still in scope.
    pub async fn close(self) {
        let _ = self.sender.tx.send(Outgoing::Close).await;
    }
}

impl std::fmt::Debug for Socket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Socket").field("name", &self.name).finish()
    }
}

/// A cloneable socket writer whose frame type is visible to the build.
pub struct TypedSocketSender<T>(SocketSender, std::marker::PhantomData<fn(T)>);

impl<T> Clone for TypedSocketSender<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), std::marker::PhantomData)
    }
}

impl<T: SocketFrame> TypedSocketSender<T> {
    /// Send a frame, returning false when delivery is no longer possible.
    pub async fn send(&self, value: &T) -> bool {
        self.0.send(value).await
    }

    /// Whether the connection is still open.
    pub fn is_open(&self) -> bool {
        self.0.is_open()
    }
}

/// The sending half of a [`Socket`]: the queue its pump writes from. A
/// handler reaches it through [`Socket::send`] and a [`TypedSocketSender`].
#[derive(Clone)]
struct SocketSender {
    tx: mpsc::Sender<Outgoing>,
}

impl SocketSender {
    /// Send one value. `false` means nobody is listening any more.
    async fn send<T: SocketFrame>(&self, value: &T) -> bool {
        let Some(json) = value.json() else {
            return false;
        };
        self.tx.send(Outgoing::Frame(json)).await.is_ok()
    }

    /// Whether the connection is still open, without sending anything.
    fn is_open(&self) -> bool {
        !self.tx.is_closed()
    }

    /// The error frame, then the close. What [`refuse`] and [`failed`] send.
    async fn error(&self, message: &str) {
        let _ = self
            .tx
            .send(Outgoing::Frame(error_frame(message).into()))
            .await;
        let _ = self.tx.send(Outgoing::Close).await;
    }
}
