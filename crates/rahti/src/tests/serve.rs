use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::body::{Body, Bytes};
use axum::extract::Path;
use axum::http::StatusCode;
use axum::routing::{any, get, post};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;

use super::*;

const MIB: usize = 1024 * 1024;

/// More than any machine's network buffers hold.
const FILE: usize = 32 * MIB;

struct Server {
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    ended: JoinHandle<()>,
    /// Whether the producer of `/pour` has been told that nobody reads.
    let_go: Arc<AtomicBool>,
    /// What `/save` saved, by its path.
    saved: Arc<Mutex<Vec<String>>>,
}

async fn server(running: Duration, stopping: Duration) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let let_go = Arc::new(AtomicBool::new(false));
    let flag = let_go.clone();
    let saved = Arc::new(Mutex::new(Vec::new()));
    let store = saved.clone();
    let router = Router::new()
        .route("/file", get(|| async { vec![b'x'; FILE] }))
        .route(
            "/pour",
            get(|| async move {
                let (tx, rx) = mpsc::channel::<Bytes>(1);
                tokio::spawn(async move {
                    while tx.send(vec![b'x'; 65536].into()).await.is_ok() {}
                    flag.store(true, Ordering::SeqCst);
                });
                Body::from_stream(ReceiverStream::new(rx).map(Ok::<_, Infallible>))
            }),
        )
        .route(
            "/think",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(1200)).await;
                "thought"
            }),
        )
        .route(
            "/count",
            post(|body: Bytes| async move {
                tokio::time::sleep(Duration::from_millis(2500)).await;
                format!("counted {}", body.len())
            }),
        )
        .route(
            "/save/{millis}",
            any(
                move |Path(millis): Path<u64>, method: Method, body: Bytes| async move {
                    tokio::time::sleep(Duration::from_millis(millis)).await;
                    let text = String::from_utf8_lossy(&body);
                    store.lock().unwrap().push(format!("{method} {text}"));
                },
            ),
        )
        .route("/refuse", post(|| async { (StatusCode::CONFLICT, "no") }))
        .route(
            "/begin",
            post(|body: Body| async move {
                let first = body.into_data_stream().next().await.unwrap().unwrap();
                assert!(!first.is_empty());
                (StatusCode::CONFLICT, "no more")
            }),
        )
        .route(
            "/peer",
            get(|ConnectInfo(peer): ConnectInfo<SocketAddr>| async move { peer.to_string() }),
        );
    let (stop, stopped) = oneshot::channel();
    let limits = Limits {
        running,
        stopping,
        unwanted: Duration::from_secs(3),
    };
    let ended = tokio::spawn(serve_until(
        listener,
        router,
        async { drop(stopped.await) },
        limits,
    ));
    Server {
        address,
        stop,
        ended,
        let_go,
        saved,
    }
}

/// Send a request and leave before it is answered.
async fn leave(address: SocketAddr, method: &str, path: &str, length: usize, body: &str) {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let head =
        format!("{method} {path} HTTP/1.1\r\nHost: test\r\nContent-Length: {length}\r\n\r\n");
    stream.write_all((head + body).as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

async fn ask(server: &Server, path: &str) -> TcpStream {
    let mut stream = TcpStream::connect(server.address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: test\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

const LONG: Duration = Duration::from_secs(60);

/// A client that paused its download does not keep the server from stopping,
/// and one that is still taking its own gets all of it.
#[tokio::test]
async fn stopping_waits_for_a_reader_and_not_for_a_paused_one() {
    let server = server(LONG, Duration::from_millis(1500)).await;
    let paused = ask(&server, "/file").await;
    let mut slow = ask(&server, "/file").await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    let Server { stop, ended, .. } = server;
    stop.send(()).unwrap();
    let started = Instant::now();
    let mut read = 0;
    let mut piece = vec![0; MIB];
    loop {
        let size = slow.read(&mut piece).await.unwrap();
        if size == 0 {
            break;
        }
        read += size;
        // Slower than the limit in all, and never still for that long.
        tokio::time::sleep(Duration::from_millis(80) * size as u32 / MIB as u32).await;
    }
    assert!(read > FILE, "only {read} bytes arrived");
    assert!(started.elapsed() > Duration::from_millis(1500));

    tokio::time::timeout(Duration::from_secs(10), ended)
        .await
        .expect("the paused client held the server")
        .unwrap();
    drop(paused);
}

/// Half a request holds nothing up either: not its head, and not its body. One
/// that is still arriving is read to its end, and then answered.
#[tokio::test]
async fn stopping_waits_for_a_sender_and_not_for_a_paused_one() {
    let server = server(LONG, Duration::from_millis(2000)).await;
    let post = |sent: &str| {
        format!("POST /count HTTP/1.1\r\nHost: test\r\nContent-Length: 12\r\n\r\n{sent}")
    };
    let mut paused = Vec::new();
    for half in ["GET /peer HTTP/1.1\r\nHo".to_string(), post("abc")] {
        let mut stream = TcpStream::connect(server.address).await.unwrap();
        stream.write_all(half.as_bytes()).await.unwrap();
        paused.push(stream);
    }
    // The second request of a connection is no different from its first.
    let mut again = TcpStream::connect(server.address).await.unwrap();
    again
        .write_all(b"GET /peer HTTP/1.1\r\nHost: test\r\n\r\n")
        .await
        .unwrap();
    assert!(again.read(&mut [0; 1024]).await.unwrap() > 0);
    again.write_all(post("abc").as_bytes()).await.unwrap();
    paused.push(again);

    let mut slow = TcpStream::connect(server.address).await.unwrap();
    slow.write_all(post("a").as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let Server { stop, ended, .. } = server;
    stop.send(()).unwrap();
    // Longer than the limit in all, and never still for that long.
    for letter in "bcdefghijkl".chars() {
        tokio::time::sleep(Duration::from_millis(250)).await;
        slow.write_all(&[letter as u8]).await.unwrap();
    }
    let mut answer = String::new();
    slow.read_to_string(&mut answer).await.unwrap();
    assert!(answer.ends_with("counted 12"), "{answer}");

    tokio::time::timeout(Duration::from_secs(10), ended)
        .await
        .expect("half a request held the server")
        .unwrap();
    drop(paused);
}

/// While the server runs, the paused client is closed and its response freed.
#[tokio::test]
async fn a_connection_nobody_reads_is_closed() {
    let server = server(Duration::from_millis(500), LONG).await;
    let mut paused = ask(&server, "/pour").await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while !server.let_go.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the producer still waits for a client that does not read");

    // What had been written arrives, and then no end that looks like one.
    let mut rest = Vec::new();
    let _ = paused.read_to_end(&mut rest).await;
    assert!(!rest.ends_with(b"0\r\n\r\n"));
}

/// Only writing is measured: an answer may take as long as it takes.
#[tokio::test]
async fn an_answer_that_takes_long_is_waited_for() {
    let server = server(Duration::from_millis(200), Duration::from_millis(200)).await;
    let mut asked = ask(&server, "/think").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let Server { stop, ended, .. } = server;
    stop.send(()).unwrap();
    let mut answer = String::new();
    asked.read_to_string(&mut answer).await.unwrap();
    assert!(answer.ends_with("thought"), "{answer}");
    ended.await.unwrap();
}

/// The rate limiter counts by this address.
#[tokio::test]
async fn a_request_carries_the_address_it_came_from() {
    let server = server(LONG, LONG).await;
    let mut asked = ask(&server, "/peer").await;
    let from = asked.local_addr().unwrap().to_string();
    let mut answer = String::new();
    asked.read_to_string(&mut answer).await.unwrap();
    assert!(answer.ends_with(&from), "{answer}");
}

/// How long until the server closes `stream`, or `None` when it has not
/// within three seconds.
async fn closed_after(mut stream: TcpStream) -> Option<Duration> {
    let started = Instant::now();
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut rest))
        .await
        .ok()
        .map(|_| started.elapsed())
}

const HALF_BODY: &str = "POST /count HTTP/1.1\r\nHost: test\r\nContent-Length: 12\r\n\r\nabc";

/// A request that stopped arriving is let go while the server runs, wherever
/// it stopped, and a head that arrives a byte at a time has no longer.
#[tokio::test]
async fn a_request_left_half_sent_is_closed() {
    let server = server(Duration::from_millis(800), LONG).await;
    let sent = |bytes: &'static str| async move {
        let mut stream = TcpStream::connect(server.address).await.unwrap();
        stream.write_all(bytes.as_bytes()).await.unwrap();
        stream
    };
    let dripped = async {
        let mut stream = sent("GET /peer HTTP/1.1\r\nX: ").await;
        let started = Instant::now();
        while stream.write_all(b"x").await.is_ok() && started.elapsed() < LONG {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        started.elapsed()
    };
    let (nothing, head, body, dripped) = tokio::join!(
        async { closed_after(sent("").await).await },
        async { closed_after(sent("GET /peer HTTP/1.1\r\nHo").await).await },
        async { closed_after(sent(HALF_BODY).await).await },
        dripped,
    );
    assert!(nothing.is_some(), "a connection that asked nothing");
    assert!(head.is_some(), "half a head");
    assert!(body.is_some(), "half a body");
    assert!(dripped < Duration::from_secs(10), "{dripped:?}");
}

/// What is quiet for a reason stays: a connection between two requests, a
/// body that is slow to arrive, and an answer that is slow to come.
#[tokio::test]
async fn a_connection_that_owes_nothing_is_left_open() {
    let server = server(Duration::from_millis(1000), LONG).await;
    let mut stream = TcpStream::connect(server.address).await.unwrap();
    let mut page = [0; 1024];
    for _ in 0..2 {
        stream
            .write_all(b"GET /peer HTTP/1.1\r\nHost: test\r\n\r\n")
            .await
            .unwrap();
        assert!(stream.read(&mut page).await.unwrap() > 0);
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    stream.write_all(HALF_BODY.as_bytes()).await.unwrap();
    for _ in 0..9 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        stream.write_all(b"x").await.unwrap();
    }
    // `/count` works for longer than the limit before it answers.
    let size = stream.read(&mut page).await.unwrap();
    let answer = String::from_utf8_lossy(&page[..size]);
    assert!(answer.ends_with("counted 12"), "{answer}");
}

/// A WebSocket may say nothing for as long as it likes. Its own pings are
/// what notices a browser that has gone.
#[cfg(feature = "ws")]
#[tokio::test]
async fn a_quiet_socket_is_left_open() {
    use axum::extract::ws::{Message, WebSocketUpgrade};
    use futures_util::SinkExt;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let echo = |upgrade: WebSocketUpgrade| async {
        upgrade.on_upgrade(|mut socket| async move {
            while let Some(Ok(Message::Text(text))) = socket.recv().await {
                let _ = socket.send(Message::Text(text)).await;
            }
        })
    };
    let router = Router::new().route("/echo", get(echo));
    let limit = Duration::from_millis(500);
    let limits = Limits {
        running: limit,
        stopping: limit,
        unwanted: Duration::from_secs(60),
    };
    tokio::spawn(serve_until(
        listener,
        router,
        std::future::pending(),
        limits,
    ));
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}/echo"))
        .await
        .unwrap();
    for _ in 0..2 {
        socket.send("hi".into()).await.unwrap();
        let answer = socket.next().await.unwrap().unwrap();
        assert_eq!(answer.to_text().unwrap(), "hi");
        tokio::time::sleep(limit * 3).await;
    }
    socket.send("hi".into()).await.unwrap();
    assert!(socket.next().await.unwrap().is_ok());
}

/// A browser sends its whole request before it reads the answer. One refused
/// at once, or part way, still says so, and the connection serves the next.
#[tokio::test]
async fn a_refused_upload_is_answered_to_a_client_that_sends_it_all() {
    let server = server(LONG, LONG).await;
    for (path, says) in [("/refuse", "no"), ("/begin", "no more")] {
        let mut stream = TcpStream::connect(server.address).await.unwrap();
        for _ in 0..2 {
            let head =
                format!("POST {path} HTTP/1.1\r\nHost: test\r\nContent-Length: {FILE}\r\n\r\n");
            stream.write_all(head.as_bytes()).await.unwrap();
            stream
                .write_all(&vec![b'x'; FILE])
                .await
                .expect("the connection was closed on the upload");
            let mut answer = vec![0; 1024];
            let size = stream.read(&mut answer).await.unwrap();
            let answer = String::from_utf8_lossy(&answer[..size]).to_string();
            assert!(answer.starts_with("HTTP/1.1 409"), "{answer}");
            assert!(answer.ends_with(&format!("\r\n\r\n{says}")), "{answer}");
        }
    }
}

/// Nobody has to send the rest for good: it is read for so long, and less
/// while the server is stopping.
#[tokio::test]
async fn the_rest_of_a_refused_request_is_read_for_a_while() {
    let pour = |address| async move {
        let stream = TcpStream::connect(address).await.unwrap();
        let (mut read, mut write) = stream.into_split();
        write
            .write_all(b"POST /refuse HTTP/1.1\r\nHost: test\r\nTransfer-Encoding: chunked\r\n\r\n")
            .await
            .unwrap();
        // The answer does not wait for the rest.
        let mut answer = [0; 12];
        read.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"HTTP/1.1 409");
        let started = Instant::now();
        while write.write_all(b"1\r\nx\r\n").await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(started.elapsed() < Duration::from_secs(20), "read for good");
        }
        started.elapsed()
    };
    let one = server(LONG, LONG).await;
    let two = server(LONG, Duration::from_millis(500)).await;
    let stopped = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        two.stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), two.ended)
            .await
            .expect("a refused upload held the server")
            .unwrap();
    };
    let (ran, hurried, ()) = tokio::join!(pour(one.address), pour(two.address), stopped);
    assert!(ran >= Duration::from_millis(2900), "only {ran:?}");
    assert!(hurried < Duration::from_millis(2500), "{hurried:?}");
}

/// A client that asked whether to send is not told to by an answer that
/// needs nothing from it.
#[tokio::test]
async fn an_unread_body_is_not_asked_for() {
    let server = server(LONG, LONG).await;
    let mut stream = TcpStream::connect(server.address).await.unwrap();
    stream
        .write_all(b"POST /refuse HTTP/1.1\r\nHost: test\r\nExpect: 100-continue\r\nContent-Length: 9\r\n\r\n")
        .await
        .unwrap();
    let mut answer = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut answer))
        .await
        .expect("the connection waits for a body nobody asked for")
        .unwrap();
    assert!(answer.starts_with("HTTP/1.1 409"), "{answer}");
    assert!(!answer.contains("100 Continue"), "{answer}");
}

/// A page left right after a click still has its change made, and one that is
/// only read is let go. Half a request is not one.
#[tokio::test]
async fn a_change_is_finished_for_a_client_that_left() {
    let server = server(LONG, LONG).await;
    for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
        leave(server.address, method, "/save/1200", 3, "all").await;
    }
    leave(server.address, "POST", "/save/0", 9, "half").await;
    assert!(server.saved.lock().unwrap().is_empty(), "they left first");

    tokio::time::sleep(Duration::from_millis(1500)).await;
    let mut saved = server.saved.lock().unwrap().clone();
    saved.sort();
    assert_eq!(saved, ["DELETE all", "PATCH all", "POST all", "PUT all"]);
}

/// Work nobody waits for ends: after a while, and sooner when the server
/// stops, which waits for it that long.
#[tokio::test]
async fn work_for_a_client_that_left_has_an_end() {
    let server = server(LONG, Duration::from_millis(1500)).await;
    leave(server.address, "POST", "/save/3500", 1, "a").await;
    tokio::time::sleep(Duration::from_millis(3700)).await;
    assert!(server.saved.lock().unwrap().is_empty(), "3 seconds passed");

    leave(server.address, "POST", "/save/800", 1, "b").await;
    leave(server.address, "POST", "/save/30000", 1, "c").await;
    server.stop.send(()).unwrap();
    let started = Instant::now();
    tokio::time::timeout(Duration::from_secs(10), server.ended)
        .await
        .expect("abandoned work held the server")
        .unwrap();
    assert!(started.elapsed() < Duration::from_millis(2500));
    assert_eq!(*server.saved.lock().unwrap(), ["POST b"]);
}
