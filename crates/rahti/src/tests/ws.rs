//! The socket wire, from both ends.
//!
//! The unit half exercises what needs no connection: argument reading, name
//! collisions, the origin rule. The end-to-end half serves [`routes`] on a
//! real listener and dials it with a real WebSocket client, because an
//! upgrade cannot be faked through `tower::Service` — the connection it
//! hands over only exists on a live socket.

use std::future::Future;
use std::pin::Pin;

use axum::http::HeaderMap;
use axum::http::header;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite;

use super::*;

// ------------------------------------------------------------------- units

fn entry(name: &'static str) -> SocketEntry {
    SocketEntry {
        name,
        source: "here",
        auth: false,
        handler: |_, _| Box::pin(async {}),
    }
}

#[test]
fn duplicate_names_are_found() {
    let a = entry("feed");
    let b = entry("other");
    let c = entry("feed");

    assert!(duplicate(&[&a, &b]).is_none());
    let (first, second) = duplicate(&[&a, &b, &c]).expect("the pair");
    assert_eq!(first.name, "feed");
    assert_eq!(second.name, "feed");
}

#[test]
fn arg_reads_by_name() {
    let mut args = Map::new();
    args.insert("room".into(), json!("lobby"));
    args.insert("limit".into(), json!(3));

    assert_eq!(arg::<String>(&args, "chat", "room").unwrap(), "lobby");
    assert_eq!(arg::<u32>(&args, "chat", "limit").unwrap(), 3);
    // Absent reads as JSON null, so an `Option` parameter is optional.
    assert_eq!(arg::<Option<String>>(&args, "chat", "topic").unwrap(), None);
}

#[test]
fn arg_error_names_the_function_and_parameter() {
    let args = Map::new();
    let message = arg::<String>(&args, "chat", "room").unwrap_err();
    assert!(message.contains("`chat`"), "{message}");
    assert!(message.contains("`room`"), "{message}");
    assert!(message.contains("pp.socket"), "{message}");
}

#[derive(Debug, serde::Deserialize)]
#[expect(dead_code, reason = "the fields are only read from JSON")]
struct Move {
    from: u8,
    to: Vec<u8>,
}

/// The message is logged and shown, so it holds the place and the reason and
/// never what was sent.
#[test]
fn arg_error_says_where_and_why_without_the_value() {
    let mut args = Map::new();
    args.insert("room".into(), json!({ "secret": "hunter2" }));
    args.insert("first".into(), json!({ "from": 1, "to": [2, "hunter2"] }));
    args.insert("limit".into(), json!("hunter2"));

    let refusal = |message: String| {
        assert!(!message.contains("hunter2"), "{message}");
        message.lines().next().unwrap().to_string()
    };
    assert_eq!(
        refusal(arg::<Move>(&args, "chat", "first").unwrap_err()),
        "rahti: `chat` could not read its `first` argument: `first.to[1]`: \
         expected a whole number from 0 to 255, received a string."
    );
    assert_eq!(
        refusal(arg::<u32>(&args, "chat", "limit").unwrap_err()),
        "rahti: `chat` could not read its `limit` argument: \
         expected a number, received string."
    );
    assert_eq!(
        refusal(arg::<String>(&args, "chat", "room").unwrap_err()),
        "rahti: `chat` could not read its `room` argument: \
         expected a string, received object."
    );
    assert_eq!(
        refusal(arg::<String>(&args, "chat", "topic").unwrap_err()),
        "rahti: `chat` could not read its `topic` argument: \
         expected a string, received nothing."
    );
}

#[test]
fn only_single_key_pp_objects_are_control_frames() {
    assert_eq!(control_frame(r#"{"__pp":"ping"}"#), Some(true));
    assert_eq!(control_frame(r#"{"__pp":"pong"}"#), Some(false));
    assert_eq!(control_frame(r#"{"__pp":17}"#), Some(false));
    assert_eq!(control_frame(r#"{"__pp":"ping","text":"hi"}"#), None);
    assert_eq!(control_frame(r#""{\"__pp\":\"ping\"}""#), None);
}

fn headers(origin: Option<&str>, host: Option<&str>) -> HeaderMap {
    let mut map = HeaderMap::new();
    if let Some(origin) = origin {
        map.insert(header::ORIGIN, origin.parse().unwrap());
    }
    if let Some(host) = host {
        map.insert(header::HOST, host.parse().unwrap());
    }
    map
}

#[test]
fn origin_must_match_host() {
    // No Origin is a non-browser client, which carries nothing to forge.
    assert!(check_origin(&headers(None, Some("localhost:3000"))).is_ok());

    // The scheme is not compared — a TLS-terminating proxy rewrites it.
    let ok = [
        ("http://localhost:3000", "localhost:3000"),
        ("https://localhost:3000", "localhost:3000"),
        ("http://LOCALHOST:3000", "localhost:3000"),
    ];
    for (origin, host) in ok {
        assert!(
            check_origin(&headers(Some(origin), Some(host))).is_ok(),
            "{origin} should be allowed on {host}"
        );
    }

    let refused = [
        ("http://evil.example", "localhost:3000"),
        ("http://localhost:4000", "localhost:3000"),
        ("http://localhost", "localhost:3000"),
    ];
    for (origin, host) in refused {
        assert!(
            check_origin(&headers(Some(origin), Some(host))).is_err(),
            "{origin} should be refused on {host}"
        );
    }

    // A request with an Origin but no Host says nothing about who it is —
    // refused rather than guessed.
    assert!(check_origin(&headers(Some("http://localhost:3000"), None)).is_err());
}

// ------------------------------------------------------------- end to end

/// What `#[socket]` would have written for
/// `async fn echo(label: String, mut socket: Socket)`.
fn echo_shim(args: Map<String, Value>, socket: Socket) -> Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
        let label = match arg::<String>(&args, "test_ws_echo", "label") {
            Ok(value) => value,
            Err(message) => return refuse(socket, message).await,
        };
        let mut socket = socket;
        while let Ok(Some(text)) = socket.recv::<String>().await {
            if !socket.send(&format!("{label}: {text}")).await {
                break;
            }
        }
    })
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_echo",
        source: "src/tests/ws.rs",
        auth: false,
        handler: echo_shim,
    }
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_private",
        source: "src/tests/ws.rs",
        auth: true,
        handler: |_, _| Box::pin(async {}),
    }
}

/// Serve [`routes`] on an ephemeral port and hand back its address.
async fn serve() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, routes()).await.unwrap();
    });
    addr
}

type Frame = tungstenite::Message;

inventory::submit! {
    SocketEntry {
        name: "test_ws_burst",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, mut socket| Box::pin(async move {
            while let Some(seq) = socket.recv::<u32>().await.unwrap() {
                for _ in 0..8 {
                    if !socket.send(&seq).await {
                        return;
                    }
                }
            }
        }),
    }
}

#[tokio::test]
async fn full_input_queue_still_drains_replies_in_order() {
    let addr = serve().await;
    let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_burst"))
        .await
        .unwrap();
    ws.send(Frame::text("{}")).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        for seq in 0..128 {
            ws.feed(Frame::text(seq.to_string())).await.unwrap();
        }
        ws.flush().await.unwrap();
        for seq in 0..128 {
            for _ in 0..8 {
                let reply = ws.next().await.unwrap().unwrap();
                assert_eq!(reply.into_text().unwrap().as_str(), seq.to_string());
            }
        }
        ws.close(None).await.unwrap();
    })
    .await
    .expect("the socket stopped forwarding replies under backpressure");
}

#[tokio::test]
async fn echo_roundtrip() {
    let addr = serve().await;
    let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_echo"))
        .await
        .expect("handshake");

    // The first frame is the arguments.
    ws.send(Frame::text(r#"{"label":"you"}"#)).await.unwrap();
    ws.send(Frame::text(r#""hello""#)).await.unwrap();

    let frame = ws.next().await.unwrap().unwrap();
    assert_eq!(frame.into_text().unwrap().as_str(), r#""you: hello""#);

    // Closing from the browser side ends the conversation cleanly.
    ws.close(None).await.unwrap();
}

#[tokio::test]
async fn peer_close_is_acknowledged_before_and_after_arguments() {
    let addr = serve().await;
    for started in [true, false] {
        let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_echo"))
            .await
            .unwrap();
        if started {
            ws.send(Frame::text(r#"{"label":"me"}"#)).await.unwrap();
            ws.send(Frame::text(r#""ready""#)).await.unwrap();
            assert!(ws.next().await.unwrap().unwrap().is_text());
        }
        let close = tungstenite::protocol::CloseFrame {
            code: tungstenite::protocol::frame::coding::CloseCode::Normal,
            reason: "done".into(),
        };
        ws.close(Some(close.clone())).await.unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .unwrap();
        assert_eq!(reply.unwrap().unwrap(), Frame::Close(Some(close)));
    }
}

#[tokio::test]
async fn heartbeat_is_answered_without_reaching_the_typed_handler() {
    let addr = serve().await;
    let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_echo"))
        .await
        .expect("handshake");

    ws.send(Frame::text(r#"{"label":"you"}"#)).await.unwrap();
    ws.send(Frame::text(r#"{"__pp":"ping"}"#)).await.unwrap();
    ws.send(Frame::text(r#""hello""#)).await.unwrap();

    let pong = ws.next().await.unwrap().unwrap();
    assert_eq!(pong.into_text().unwrap().as_str(), r#"{"__pp":"pong"}"#);
    let echo = ws.next().await.unwrap().unwrap();
    assert_eq!(echo.into_text().unwrap().as_str(), r#""you: hello""#);
    ws.close(None).await.unwrap();
}

#[tokio::test]
async fn unknown_name_is_refused_before_upgrade() {
    let addr = serve().await;
    let error = connect_async(format!("ws://{addr}{WS_PATH}?name=nowhere"))
        .await
        .expect_err("no such socket");

    match error {
        tungstenite::Error::Http(response) => assert_eq!(response.status(), 404),
        other => panic!("expected an HTTP refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn auth_socket_needs_a_session() {
    let addr = serve().await;
    let error = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_private"))
        .await
        .expect_err("no session");

    match error {
        tungstenite::Error::Http(response) => assert_eq!(response.status(), 401),
        other => panic!("expected an HTTP refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn bad_first_frame_gets_the_error_shape() {
    let addr = serve().await;
    let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_echo"))
        .await
        .expect("handshake");

    // An array is not an argument object.
    ws.send(Frame::text("[1,2]")).await.unwrap();

    let frame = ws.next().await.unwrap().unwrap();
    let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert!(
        value.get("error").and_then(Value::as_str).is_some(),
        "expected the error frame, got {value}"
    );
}

#[tokio::test]
async fn missing_argument_gets_the_error_shape() {
    let addr = serve().await;
    let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_echo"))
        .await
        .expect("handshake");

    ws.send(Frame::text("{}")).await.unwrap();

    let frame = ws.next().await.unwrap().unwrap();
    let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    let message = value
        .get("error")
        .and_then(Value::as_str)
        .expect("the error frame");
    assert!(message.contains("`label`"), "{message}");
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_refuses",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, socket| Box::pin(async move {
            let sender = error_sender(&socket);
            failed(
                &sender,
                crate::Error::new(axum::http::StatusCode::NOT_FOUND, "This worker is not running."),
            )
            .await;
        }),
    }
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_breaks",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, socket| Box::pin(async move {
            let sender = error_sender(&socket);
            failed(&sender, crate::Error::internal("database password rejected")).await;
        }),
    }
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_moves",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, mut socket| Box::pin(async move {
            let sender = error_sender(&socket);
            if let Err(error) = socket.recv::<Move>().await {
                failed(&sender, error).await;
            }
        }),
    }
}

/// A frame that does not fit is refused as an argument is: the place and the
/// reason, never the value.
#[tokio::test]
async fn a_frame_that_does_not_fit_says_where_and_why_without_the_value() {
    let addr = serve().await;
    for (sent, problem) in [
        (
            r#"{"from":1,"to":["hunter2"]}"#,
            "`frame.to[0]`: expected a whole number from 0 to 255, received a string",
        ),
        (r#"{"from":1,"secret":"hunter2"}"#, "`frame` has no `to`"),
        (
            r#""hunter2""#,
            "`frame`: expected an object (`Move`), received a string",
        ),
        ("hunter2", "it is not JSON"),
    ] {
        let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_moves"))
            .await
            .expect("handshake");
        ws.send(Frame::text("{}")).await.unwrap();
        ws.send(Frame::text(sent)).await.unwrap();
        let frame = ws.next().await.unwrap().unwrap();
        let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        let message = value["error"].as_str().expect("the error frame");
        assert_eq!(
            message.lines().next().unwrap(),
            format!("rahti: `test_ws_moves` could not read a frame: {problem}.")
        );
        assert!(!message.contains("hunter2"), "{message}");
    }
}

async fn first_error_frame(name: &str) -> String {
    let addr = serve().await;
    let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name={name}"))
        .await
        .expect("handshake");
    ws.send(Frame::text("{}")).await.unwrap();
    let frame = ws.next().await.unwrap().unwrap();
    let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    value["error"]
        .as_str()
        .expect("the error frame")
        .to_string()
}

/// An expected refusal reaches the browser with its public message.
#[tokio::test]
async fn a_handler_refusal_sends_its_public_message() {
    assert_eq!(
        first_error_frame("test_ws_refuses").await,
        "This worker is not running."
    );
}

/// An unexpected failure is redacted outside development, as an rpc's is.
#[tokio::test]
async fn an_unexpected_handler_failure_is_redacted_outside_development() {
    let message = first_error_frame("test_ws_breaks").await;
    if crate::dev::enabled() {
        assert!(message.contains("database password rejected"), "{message}");
    } else {
        assert!(!message.contains("database password"), "{message}");
    }
}

/// Read until the connection ends: the text frames, then the close code.
async fn until_closed<S>(ws: &mut S) -> (Vec<Value>, Option<u16>)
where
    S: futures_util::Stream<Item = Result<Frame, tungstenite::Error>> + Unpin,
{
    let mut texts = Vec::new();
    let read = async {
        while let Some(Ok(frame)) = ws.next().await {
            match frame {
                Frame::Text(text) => texts.push(serde_json::from_str(text.as_str()).unwrap()),
                Frame::Close(close) => return close.map(|close| close.code.into()),
                _ => {}
            }
        }
        None
    };
    let code = tokio::time::timeout(Duration::from_secs(10), read)
        .await
        .expect("the connection stayed open");
    (texts, code)
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_panics",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, socket| Box::pin(async move {
            socket.send(&1).await;
            panic!("no such seat");
        }),
    }
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_panics_in_a_room",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, socket| Box::pin(async move {
            static ROOM: std::sync::Mutex<Vec<TypedSocketSender<i32>>> =
                std::sync::Mutex::new(Vec::new());
            ROOM.lock().unwrap().push(socket.typed_sender::<i32>());
            socket.send(&1).await;
            panic!("no such seat");
        }),
    }
}

/// How often a counted value was written as JSON.
static WRITTEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Counted {
    from: String,
    said: String,
}

impl Serialize for Counted {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        WRITTEN.fetch_add(1, Ordering::SeqCst);
        json!({ "from": self.from, "said": self.said }).serialize(to)
    }
}

fn heard() -> &'static tokio::sync::broadcast::Sender<Encoded<Counted>> {
    static HEARD: std::sync::OnceLock<tokio::sync::broadcast::Sender<Encoded<Counted>>> =
        std::sync::OnceLock::new();
    HEARD.get_or_init(|| tokio::sync::broadcast::channel(8).0)
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_audience",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |args, socket| Box::pin(async move {
            let me: String = arg(&args, "test_ws_audience", "me").unwrap();
            let mut frames = heard().subscribe();
            // The room is joined.
            socket.send(&"in").await;
            let out = socket.typed_sender::<Encoded<Counted>>();
            while let Ok(frame) = frames.recv().await {
                if frame.from != me {
                    out.send(&frame).await;
                }
                if frame.said == "bye" {
                    break;
                }
            }
        }),
    }
}

/// One frame for many browsers is written once, arrives as the value itself,
/// and can still be read by the handler that passes it on.
#[tokio::test]
async fn an_encoded_frame_is_written_once_for_every_browser() {
    let addr = serve().await;
    let mut audience = Vec::new();
    for me in 0..5 {
        let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_audience"))
            .await
            .expect("handshake");
        ws.send(Frame::text(json!({ "me": me.to_string() }).to_string()))
            .await
            .unwrap();
        assert_eq!(
            ws.next().await.unwrap().unwrap().into_text().unwrap(),
            "\"in\""
        );
        audience.push(ws);
    }
    for said in ["hello", "bye"] {
        let frame = Encoded::new(Counted {
            from: "0".to_string(),
            said: said.to_string(),
        });
        assert_eq!(
            Encoded::size(&frame),
            json!({ "from": "0", "said": said }).to_string().len()
        );
        assert!(heard().send(frame).is_ok());
    }
    for (me, ws) in audience.iter_mut().enumerate() {
        let (texts, code) = until_closed(ws).await;
        let expected = match me {
            0 => vec![],
            _ => vec![
                json!({ "from": "0", "said": "hello" }),
                json!({ "from": "0", "said": "bye" }),
            ],
        };
        assert_eq!((texts, code), (expected, Some(1000)), "{me}");
    }
    assert_eq!(WRITTEN.load(Ordering::SeqCst), 2);
}

/// A value that has no JSON is one `send` answers `false` for, made once or
/// sent directly.
#[test]
fn a_frame_without_json_is_not_sent() {
    let broken = || std::collections::HashMap::from([((1, 2), 3)]);
    assert!(Encoded::new(broken()).json().is_none());
    assert!(broken().json().is_none());
}

/// A handler that panics ends in the frame an `Err` ends in. A bare close
/// would read as a conversation that was over.
#[tokio::test]
async fn a_handler_that_panics_sends_the_error_frame() {
    let expected = if crate::dev::enabled() {
        "no such seat"
    } else {
        "An unexpected error occurred."
    };
    let addr = serve().await;
    for name in ["test_ws_panics", "test_ws_panics_in_a_room"] {
        let (mut ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name={name}"))
            .await
            .expect("handshake");
        ws.send(Frame::text("{}")).await.unwrap();
        let (texts, code) = until_closed(&mut ws).await;
        assert_eq!(texts, [json!(1), json!({ "error": expected })], "{name}");
        assert_eq!(code, Some(1000), "{name}");
    }
}

/// A message over the limit is refused in words, with the close code a
/// `pp.socket` does not reconnect after. Whole, in pieces as Chrome sends it,
/// and as the arguments.
#[tokio::test]
async fn a_message_over_the_limit_is_refused_with_its_own_close_code() {
    use tungstenite::protocol::frame::Frame as Piece;
    use tungstenite::protocol::frame::coding::{Data, OpCode};

    let addr = serve().await;
    let piece = "x".repeat(max_socket() / 2);
    let whole = Frame::text("x".repeat(max_socket() + 1));
    let pieces: Vec<Frame> = (0..4)
        .map(|n| {
            let kind = if n == 0 { Data::Text } else { Data::Continue };
            Frame::Frame(Piece::message(piece.clone(), OpCode::Data(kind), n == 3))
        })
        .collect();
    let arguments = Frame::text(r#"{"label":"me"}"#);
    for sent in [
        vec![arguments.clone(), whole.clone()],
        [vec![arguments], pieces].concat(),
        vec![whole],
    ] {
        let (ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_echo"))
            .await
            .expect("handshake");
        let (mut out, mut back) = ws.split();
        // The rest of the message may still be on its way when the answer
        // comes, so it is sent beside the reading.
        let sending = tokio::spawn(async move {
            for frame in sent {
                if out.send(frame).await.is_err() {
                    break;
                }
            }
            out
        });
        let (texts, code) = until_closed(&mut back).await;
        assert_eq!(code, Some(1009));
        let message = texts[0]["error"].as_str().expect("the error frame");
        assert!(
            message.contains("over its limit of 1048576 bytes"),
            "{message}"
        );
        assert!(message.contains(MAX_SOCKET_ENV), "{message}");
        sending.abort();
    }
}

inventory::submit! {
    SocketEntry {
        name: "test_ws_slow",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, mut socket| Box::pin(async move {
            // Long enough for the pump to read everything it is going to.
            let mut held = 0;
            for _ in 0..20 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                held = held.max(socket.incoming.len());
            }
            socket.send(&held).await;
            let mut read = 0;
            while let Ok(Some(_)) = socket.recv::<String>().await {
                read += 1;
                if read == 8 {
                    socket.send(&read).await;
                }
            }
        }),
    }
}

/// What a slow handler has not read is bounded by weight, not by count, and
/// nothing is lost: the rest waits in the network.
#[tokio::test]
async fn a_slow_handler_holds_less_than_two_messages_of_the_limit() {
    let addr = serve().await;
    let (ws, _) = connect_async(format!("ws://{addr}{WS_PATH}?name=test_ws_slow"))
        .await
        .expect("handshake");
    let (mut out, mut back) = ws.split();
    let large = Frame::text(format!("\"{}\"", "x".repeat(max_socket() * 3 / 4)));
    let sending = tokio::spawn(async move {
        out.send(Frame::text("{}")).await.unwrap();
        for _ in 0..8 {
            out.send(large.clone()).await.unwrap();
        }
        out
    });
    let held = back.next().await.unwrap().unwrap();
    assert_eq!(held.to_text().unwrap(), "2");
    let read = back.next().await.unwrap().unwrap();
    assert_eq!(read.to_text().unwrap(), "8");
    drop(sending.await.unwrap());
}

static QUICK_ENDED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

inventory::submit! {
    SocketEntry {
        name: "test_ws_quick_listen",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |_, mut socket| Box::pin(async move {
            while let Ok(Some(text)) = socket.recv::<String>().await {
                socket.send(&text).await;
            }
            QUICK_ENDED.fetch_add(1, Ordering::SeqCst);
        }),
    }
}

/// A browser that left without a close answers no ping, and its handler ends.
/// One that is only quiet answers by itself and stays.
#[tokio::test]
async fn a_client_that_answers_no_ping_is_dropped_and_a_quiet_one_stays() {
    let addr = serve().await;
    let url = format!("ws://{addr}{WS_PATH}?name=test_ws_quick_listen");
    let (mut quiet, _) = connect_async(&url).await.unwrap();
    quiet.send(Frame::text("{}")).await.unwrap();
    // Nothing reads this one, so nothing answers for it.
    let (mut gone, _) = connect_async(&url).await.unwrap();
    gone.send(Frame::text("{}")).await.unwrap();

    // Reading is what answers a ping. Six periods, all of them silent.
    let silence = async { while let Some(Ok(Frame::Ping(_))) = quiet.next().await {} };
    tokio::time::timeout(Duration::from_secs(3), silence)
        .await
        .expect_err("the quiet client was dropped");
    assert_eq!(QUICK_ENDED.load(Ordering::SeqCst), 1);

    quiet.send(Frame::text(r#""still here""#)).await.unwrap();
    let said = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Frame::Text(text) = quiet.next().await.unwrap().unwrap() {
                return text.to_string();
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(said, r#""still here""#);
    drop(gone);
}

static FLOODS_ENDED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

inventory::submit! {
    SocketEntry {
        name: "test_ws_quick_flood",
        source: "src/tests/ws.rs",
        auth: false,
        handler: |args, socket| Box::pin(async move {
            let label = args["label"].as_str().unwrap().to_string();
            let text = "x".repeat(8 * 1024);
            while socket.send(&text).await {}
            FLOODS_ENDED.lock().unwrap().push(label);
        }),
    }
}

/// A browser that stays connected and reads nothing is let go, and one that
/// reads slowly is not.
#[tokio::test]
async fn a_client_that_stops_reading_is_dropped_and_a_slow_one_stays() {
    let addr = serve().await;
    let url = format!("ws://{addr}{WS_PATH}?name=test_ws_quick_flood");
    let (mut stalled, _) = connect_async(&url).await.unwrap();
    stalled
        .send(Frame::text(r#"{"label":"stalled"}"#))
        .await
        .unwrap();
    let (mut slow, _) = connect_async(&url).await.unwrap();
    slow.send(Frame::text(r#"{"label":"slow"}"#)).await.unwrap();

    // Far less than the handler has to send, so its writes always wait.
    for _ in 0..50 {
        for _ in 0..8 {
            let frame = slow.next().await.expect("the slow client was dropped");
            assert!(!matches!(frame.unwrap(), Frame::Close(_)));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(*FLOODS_ENDED.lock().unwrap(), ["stalled"]);
    drop(stalled);
}
