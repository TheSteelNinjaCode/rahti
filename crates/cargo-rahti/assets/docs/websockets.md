# WebSockets

An rpc is a question with one answer, and a stream is an answer that arrives
in pieces. A socket is the third shape: both sides may speak, at any time,
for as long as the page is open.

WebSockets are optional. The `#[socket]` attribute and the `rahti::ws` module
exist only when the application's `rahti` dependency enables the `ws` cargo
feature:

```toml
# Keep the version already in Cargo.toml; add the feature.
rahti = { version = "…", features = ["ws"] }
```

The `ws` cargo feature is what compiles sockets, and the endpoint is mounted
as soon as one `#[socket]` exists. `"ws": true` in `rahti.config.json`
records the choice for `cargo rahti upgrade` and MCP; it changes no build
output. `cargo rahti new --ws` (or answering yes to "Use
WebSockets?") writes both, and so does `cargo rahti upgrade --ws`, which
folds `features = ["ws"]` into the `rahti` line in `Cargo.toml`, keeping its
version or path and the features beside it. Without the feature none of the
socket wire is compiled, and tokio-tungstenite is not a dependency.

## The Rust Signature

```rust
use rahti::ws::Socket;

#[socket]
pub async fn chat(room: String, mut socket: Socket) -> rahti::Result<()> {
    while let Some(message) = socket.recv::<String>().await? {
        if !socket.send(&message).await {
            break; // The browser is gone.
        }
    }
    Ok(())
}
```

Rules:

- `#[socket]` takes `auth`, or nothing. `#[socket(auth)]` refuses the
  handshake with a 401 unless the browser carries a session. There is no
  other argument.
- The function must be `async` — the conversation only exists behind
  `.await`.
- The last parameter is the `Socket`. Everything before it arrives in the
  connection's first frame, read by the parameter's own name: owned
  deserializable types, `Option<T>` for an optional argument. The frame is
  JSON end to end, so a value has to be JSON of the parameter's type — a
  number sent as a string is not converted. A missing or mistyped argument
  is an error frame, then the close, and the handler does not run. In a
  template's script the name and arguments of `pp.socket("name", { … })` are
  type-checked against the `#[socket]` by `cargo rahti restart` (see "Typed
  Scripts" in `pulsepoint.md`), and so are its frames: the script's `send`
  takes the types the handler reads with `socket.recv::<T>()`, and its
  `receive` callback gets the types the handler writes with
  `socket.send(&…)` — a struct written out, a variable declared with its
  type, a string, or a direct echo such as
  `while let Some(n) = socket.recv::<u32>().await? { socket.send(&n).await; }`.
  The echo types both directions as `number` when the socket and value
  names are unambiguous. A direction the handler reads with `text()` or an
  untyped `recv()`, or that it hands the socket or its sender to other code
  for, is open.
- Return nothing, or `rahti::Result<()>`. A socket answers through its
  frames, so a returned value would have nowhere to go — the macro refuses
  one. An `Err` reaches the browser as an error frame, then the close. It is
  handled the way an rpc failure is: a 4xx ("this worker is not running") is
  an expected refusal, logged as a warning, and its message is public; a 5xx
  is logged as an error, and outside development the browser receives the
  generic message, never the diagnostic.
- The original function remains callable from Rust, but only the wire builds
  a `Socket` — there is no way to construct one by hand.

Placement is the rpc rule: beside the page whose script opens it in that
`page.rs`, or in the file of the client component whose `<script>` opens it.
Not in layouts, errors, or `route.rs`.

Unlike page rpcs, **socket names are application-wide** wherever they are
written. Every connection arrives on one endpoint and is dispatched by name
alone, so a page's socket and a component's share one namespace. Two files
claiming one name is a compile error in the generated router, naming both
files, and the whole linked set is checked again at startup, the way
component rpc names are.

## The Socket

- `socket.recv::<T>().await` — the next frame as `T`. `Ok(None)` is the
  connection closing, which is how every conversation eventually ends; the
  natural loop is `while let Some(v) = socket.recv().await?`. `Err` is a
  frame that does not fit `T`, and `?` in a fallible handler sends it back
  as the error frame.
- `socket.send(&value).await` — one frame out. Returns `false` once the
  browser is gone; that is the signal to stop producing, not an error, the
  same contract as `RpcSender::send`.
- `socket.text().await` — the next frame as it arrived, for a handler that
  reads it itself.
- The build follows a socket passed directly to a named helper in the same
  module, including `self::handle`, by value or as `&socket` or `&mut socket`. Give the helper a
  single explicit `Socket`, `&Socket` or `&mut Socket` parameter.
  The contract lists such `helpers` with source lines. An unresolved
  direct handoff leaves both frame directions open.
- `socket.typed_sender::<Post>()` returns a cloneable
  `rahti::ws::TypedSocketSender<Post>`. Use it for broadcast lists and
  background tasks. Its `send(&post).await` takes the declared serializable
  type, and `is_open()` checks the connection. The build includes `Post`
  in the browser receive contract even if another function sends it.
  A separate untyped sender leaves that direction open.
- `socket.sender()` — a cloneable `SocketSender` another task may hold. A
  chat room is a list of these: keep one per connection in shared state, and
  a send that returns `false` is a connection to forget.
- `socket.is_open()` — whether the connection is open, without sending.
- `socket.close().await` — say goodbye first. Dropping the socket closes the
  connection too, so a handler that returns is a conversation that ends:
  both close with the normal code 1000, and the browser does not reconnect.
- Each direction buffers 32 frames. A full input queue pauses reads while
  the pump continues to forward replies and listen for shutdown.
  `send` waits while a slow browser's
  buffer is full, so a broadcast over many senders spawns a task or sets a
  timeout per sender, and a handler that only sends still drains `recv`.
- `rahti::auth::session()` answers inside a handler the way it does in an
  rpc: the session is read at the handshake and scoped around the
  conversation. `sign_in`/`sign_out` do not work here — there is no response
  left to write a cookie onto. A session revoked in a session store is
  refused at the next handshake; a conversation already open stays open.

A peer closing the connection gets its close frame acknowledged even if it
has not sent its arguments yet. Connections close themselves when the
process is told to stop, so an open
socket never holds Ctrl+C.

## The Client

```javascript
const sock = pp.ref(null);

pp.effect(() => {
    sock.current = pp.socket("chat", { room: "lobby" }, {
        onOpen: ({ reconnected }) => {
            if (reconnected) refreshRoom();
        },
        onMessage: value => …,
        onError: error => …,
        onClose: ({ code, reason, wasClean, willReconnect }) => …,
        onReconnecting: ({ attempt, delay }) => …,
    });
    return () => sock.current.close();
}, []);

function say() {
    sock.current.send({ text: "hello" });
}
```

Open a socket in a `pp.effect` with `[]` and close it in the cleanup. A
component script runs again on every render, so a `pp.socket` call at its
top level opens a new connection each time; and nothing closes a socket for
you, so one that is not closed outlives an SPA navigation and keeps
reconnecting.

`pp.socket` returns its handle synchronously. Frames sent before the
connection opens, or while reconnecting, are buffered and flushed after the
argument frame. The buffer holds at most 256 frames; `sock.send` returns
`false` if it is full or the handle is permanently closed. `sock.close()`
ends the handle without reconnecting. Its `readyState` reports `CONNECTING`
while a reconnect is waiting. A text frame that is not JSON reaches
`onMessage` as the raw string. `onError` also runs once when the first
connection never opens, and not for a failed reconnect.

A quiet connection sends `{"__pp":"ping"}` every 25 seconds by default.
Rahti answers with `{"__pp":"pong"}` before the ping reaches a `#[socket]`
handler. If no frame arrives within 20 seconds of a ping, the browser replaces
the connection. These single-key `__pp` objects are reserved control frames;
neither side delivers them to application message handlers. A payload with
other keys alongside `__pp` is an ordinary application frame.

An unexpected close reconnects with exponential backoff and jitter. The
browser's `online` event or a hidden tab becoming visible skips a pending
delay; a newly visible tab also pings an open connection. Each new connection
sends the original arguments again and runs the Rust handler from the top.
`onOpen` receives `{ reconnected }`, which is `false` for the first open and
`true` after a successful reconnect. `onClose` runs for every closed
connection and reports whether another attempt follows. `onReconnecting`
reports the attempt number and scheduled delay in milliseconds.

No reconnect follows an explicit `sock.close()`, a server error frame, a
normal 1000 close, or a policy close (1003, 1007, 1008, 1009, or 1010).
An HTTP handshake refusal happens before any WebSocket close code can be
delivered to browser JavaScript. The client may retry that opaque failure
with backoff. Use `reconnect: false` for a one-shot conversation or when an
expected refusal should end the attempt immediately. The options
`reconnectDelay` (default 1000 ms), `reconnectDelayMax` (30000 ms),
`maxReconnectAttempts` (unlimited), `heartbeatInterval` (25000 ms; `0`
disables it), and `heartbeatTimeout` (20000 ms) tune the behavior.

Every frame reaches `onMessage` as it arrives, and the state those calls
set renders once per animation frame: a socket sending 60 frames a second
costs one render per frame however many arrive between two. A handler that
needs every frame — a log, a chart's series — accumulates them in a
`pp.ref` and publishes the buffer to state; one that shows the latest value
just sets it. The browser gives a WebSocket no backpressure: frames
the page has not handled yet queue in its memory, and the server cannot tell
a slow page from a fast one. A producer faster than the page needs sends
deltas or samples — the newest position at a fixed rate, not every change —
rather than relying on the page to keep up.

Messages sent by the server during a disconnect are not replayed. A page
that must recover missed state should fetch it in `onOpen` when
`reconnected` is true; the socket transport does not persist messages.

### Exercising a reconnect in development

A development server's restart reloads every open page — the injected client
sees a new server and loads the page again — so `cargo rahti restart` opens
a fresh socket rather than reconnecting one. Two ways to watch the reconnect
path itself:

- In the browser's developer tools, set the Network panel to **Offline**,
  wait for `onClose` and `onReconnecting`, then set it back **Online**: the
  `online` event skips the pending delay and `onOpen` runs with
  `reconnected: true`.
- Run the server with live reload off, `RAHTI_DEV=0 cargo run`, stop it with
  Ctrl+C and start it again. With no development client on the page nothing
  reloads it, and the socket reconnects to the new process. Development
  diagnostics are off in this mode too.

## The Wire

- The connection is `GET /__pulsepoint/ws?name=<function>` upgraded to a
  WebSocket; `rahti::ws::WS_PATH` is that path, for a test that connects
  with a WebSocket client of its own. Only the name travels in the URL; the arguments are the first
  text frame — one JSON object, exactly the payload `pp.rpc` would have
  posted — because a URL is logged by every proxy on the way and an argument
  is data.
- The server waits 10 seconds for that first frame; a connection that sends
  none, or sends something other than a JSON object, receives an error frame
  and is closed.
- Every frame after that is one JSON value, in either direction. Binary
  frames are ignored.
- Single-key `__pp` objects are reserved for heartbeat control. A client
  `ping` receives a server `pong`; neither is passed to application code.
- A frame of the shape `{"error": "…"}` — that key alone — is reserved: it is
  how the server reports failure inside an open connection, where no HTTP
  status line exists any more. The client routes it to `onError`, not
  `onMessage`.
- Everything refusable is refused before the upgrade, as HTTP: an unnamed
  socket (400), an unknown one (404), a cross-origin page (403), a missing
  session on `#[socket(auth)]` (401).

## Who May Connect

The same-origin policy does not cover WebSockets: another site's page can
open one here and the browser attaches the cookies. What that page cannot do
is forge its `Origin` header, so the handshake is refused when `Origin`
disagrees with `Host` — the socket counterpart of the rpc CSRF check.
The comparison is `Origin`'s host and port against the `Host` header,
ignoring case, so a reverse proxy has to forward the `Host` the browser
used. Schemes are not compared (a TLS-terminating proxy rewrites them); a request
with no `Origin` at all is a non-browser client carrying nothing to forge,
and passes.

`#[socket(auth)]` is the call-side check, exactly as `#[rpc(auth)]` is:
listing a page in `private_routes` decides who may load the page, and the
attribute decides who may open the socket. Mark every socket that touches
something private.

The generated manifest records `auth: true` on that socket. This lets local
tooling describe the handshake requirement; it does not authenticate a tool
or replace the runtime session check.

## Broadcast: One Message, Every Browser

A handler's `Socket` speaks to the one browser that connected, so an echo
answers privately and two tabs never hear each other. That is the default on
purpose — a socket is a conversation. A chat room is the other shape, and it
is built out of `socket.sender()`: keep one cloned sender per connection in
shared state, and a broadcast is a walk down the list.

```rust
fn room() -> &'static Mutex<Vec<SocketSender>> {
    static ROOM: OnceLock<Mutex<Vec<SocketSender>>> = OnceLock::new();
    ROOM.get_or_init(|| Mutex::new(Vec::new()))
}

#[socket]
pub async fn chat_room(name: String, mut socket: Socket) -> Result<()> {
    room().lock().unwrap().push(socket.sender());
    while let Some(said) = socket.recv::<Said>().await? {
        broadcast(&name, said.text).await; // send on every sender in the room
    }
    Ok(())
}
```

Two rules keep it honest:

- Clone the list out from under the lock before sending — a `Mutex` guard
  must not be held across an `.await`.
- A send that returns `false` is a browser that left; prune on that answer
  (`senders.retain(SocketSender::is_open)`) rather than keeping a ledger.

The room state is the application's, like the database: Rahti provides the
senders and says nothing about how they are grouped. Rooms-by-name is a
`HashMap<String, Vec<SocketSender>>` keyed by an argument from the first
frame; the shape above is the one-room case.
