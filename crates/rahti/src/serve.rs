//! Answering requests until the process is told to stop.
//!
//! [`serve`] is `axum::serve` with the two things a web binary needs around
//! it: the peer's address on every request, which the rate limiter reads, and
//! an end that comes.
//!
//! Graceful shutdown waits for every open connection, and a client that stops
//! reading holds its own open: the rest of the response cannot be written, so
//! it is never finished. A paused download is enough to keep a server from
//! stopping. Nothing above the connection can see that, so the connection
//! itself is watched here. One that takes no byte at all for [`PATIENCE`] is
//! closed, which frees the response with it. While the server is stopping,
//! [`STOPPING`] is enough. A client that takes something, however slowly, is
//! waited for.
//!
//! A client that stops in the middle of a request holds its connection, and
//! the shutdown, the same way, and is given the same time. Whether that is
//! what a connection is waiting for is its [`Phase`]: an application still
//! working on an answer is never hurried, and neither is a browser that keeps
//! a connection for its next request.
//!
//! An answer may come before the request is complete: a refused upload, a
//! session that ended. A browser reads no answer until it has sent the whole
//! request, and a connection closed on it before that is a network failure,
//! with the reason lost. So what nobody wants of a request is read all the
//! same and thrown away, for [`UNWANTED`] at most.
//!
//! A client may also leave before its answer: a page left the moment after a
//! click. An application stopped there has saved half of a change, or has
//! saved it and queued no job for it. So a request that may change something
//! is worked on to its end, for [`UNWANTED`] at most ([`Answer`]).

use std::convert::Infallible;
use std::future::{Future, Ready};
use std::io::{self, IoSlice};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{ConnectInfo, Request};
use axum::http::{Method, header};
use axum::response::Response;
use axum::routing::future::RouteFuture;
use axum::serve::{IncomingStream, Listener};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, Sleep};
use tower::Service;

#[cfg(test)]
#[path = "tests/serve.rs"]
mod tests;

/// How long a connection may take nothing of what is written to it, or send
/// nothing of the request it has begun. The head of a request, which is small,
/// has this long in all.
const PATIENCE: Duration = Duration::from_secs(60);

/// The same, once the server is stopping.
const STOPPING: Duration = Duration::from_secs(5);

/// How long the rest of a request is read after the application let go of it,
/// and how long the application works on one whose client is gone. While the
/// server is stopping, [`STOPPING`].
const UNWANTED: Duration = Duration::from_secs(300);

/// Serve `router` on `listener` until the process is told to stop: Ctrl+C, or
/// `cargo rahti stop`.
///
/// Returns once the requests already accepted have been answered. A client
/// that stopped reading its response, or sending its request, does not hold
/// that up.
///
/// A request whose client leaves early is worked on to its end, for five
/// minutes at most, unless its method is a safe one such as `GET`: what only
/// reads is let go.
///
/// ```no_run
/// # async fn start(router: rahti::axum::Router) {
/// let listener = rahti::listen("0.0.0.0", 3000).await;
/// rahti::serve(listener, router).await;
/// # }
/// ```
pub async fn serve(listener: TcpListener, router: Router) {
    let stop = async {
        super::shutdown::signal().await;
        println!("\nShutting down...");
    };
    let limits = Limits {
        running: PATIENCE,
        stopping: STOPPING,
        unwanted: UNWANTED,
    };
    serve_until(listener, router, stop, limits).await;
}

#[derive(Clone, Copy)]
struct Limits {
    running: Duration,
    stopping: Duration,
    unwanted: Duration,
}

async fn serve_until(
    listener: TcpListener,
    router: Router,
    stop: impl Future<Output = ()> + Send + 'static,
    limits: Limits,
) {
    let (stopped, stopping) = watch::channel(false);
    let listener = Watched {
        listener,
        stopping,
        limits,
    };
    let (working, mut finished) = mpsc::channel(1);
    let peers = Peers {
        router: router.with_state(()),
        working,
    };
    let served = axum::serve(listener, peers)
        .with_graceful_shutdown(async move {
            stop.await;
            stopped.send_replace(true);
        })
        .await;
    // A failed accept is retried, so there is no error to return.
    served.expect("serving does not fail once the listener is bound");
    // Ends when the last request nobody waits for has, each within its limit.
    let _ = finished.recv().await;
}

/// The configured listener, whose connections know when nobody reads them.
struct Watched {
    listener: TcpListener,
    stopping: watch::Receiver<bool>,
    limits: Limits,
}

impl Listener for Watched {
    type Io = Connection;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Connection, SocketAddr) {
        let (stream, peer) = Listener::accept(&mut self.listener).await;
        let connection = Connection {
            stream,
            stopping: self.stopping.clone(),
            limits: self.limits,
            stalled: None,
            phase: Arc::default(),
            owed: None,
            hurried: false,
            timer: None,
        };
        (connection, peer)
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

struct Connection {
    stream: TcpStream,
    stopping: watch::Receiver<bool>,
    limits: Limits,
    /// Resolves when the write now waiting has waited too long. Only a write
    /// the network had no room for makes one.
    stalled: Option<Overdue>,
    phase: Arc<Phase>,
    /// Since when the client owes the rest of a request, and in which phase.
    owed: Option<(u8, Instant)>,
    /// Whether the server is stopping and the client has been given less time.
    hurried: bool,
    /// Wakes the connection to look at `owed`. One for all its requests: every
    /// one of them is waited for, if only for a moment, and setting a timer
    /// for each would cost more than reading it.
    timer: Option<Pin<Box<Sleep>>>,
}

type Overdue = Pin<Box<dyn Future<Output = ()> + Send>>;

/// What a connection is in the middle of. Its reads and its requests both say.
#[derive(Default)]
struct Phase(AtomicU8);

impl Phase {
    /// The head of a request is arriving, or of the first one is awaited.
    const HEAD: u8 = 0;
    /// The body of a request is arriving.
    const BODY: u8 = 1;
    /// The request is complete. The application answers it, and then the
    /// connection rests until the next one.
    const ANSWER: u8 = 2;
    /// The connection is no longer HTTP's, and may be quiet: a WebSocket.
    const UPGRADED: u8 = 3;

    fn get(&self) -> u8 {
        self.0.load(Ordering::Relaxed)
    }

    fn set(&self, phase: u8) {
        self.0.store(phase, Ordering::Relaxed);
    }
}

impl Connection {
    /// What `written` says, or an error once writing has waited too long.
    fn unless_stalled(
        &mut self,
        cx: &mut Context<'_>,
        written: Poll<io::Result<usize>>,
    ) -> Poll<io::Result<usize>> {
        if written.is_ready() {
            self.stalled = None;
            return written;
        }
        let stalled = self.stalled.get_or_insert_with(|| {
            Box::pin(too_long(
                self.stopping.clone(),
                self.limits.running,
                self.limits.stopping,
            ))
        });
        stalled.as_mut().poll(cx).map(|()| {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the client stopped reading",
            ))
        })
    }
}

/// `running`, or `hurried` from the moment the server is stopping.
async fn too_long(mut stopping: watch::Receiver<bool>, running: Duration, hurried: Duration) {
    let last_wait = async {
        // An error is a server that is gone, which is one that stopped.
        let _ = stopping.wait_for(|stopping| *stopping).await;
        tokio::time::sleep(hurried).await;
    };
    tokio::select! {
        () = tokio::time::sleep(running) => {}
        () = last_wait => {}
    }
}

impl AsyncRead for Connection {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let had = buf.filled().len();
        let read = Pin::new(&mut self.stream).poll_read(cx, buf);
        if read.is_ready() {
            if buf.filled().len() > had {
                match self.phase.get() {
                    // The time a head has is for all of it, or a byte now and
                    // then would hold the connection for good.
                    Phase::HEAD | Phase::UPGRADED => {}
                    Phase::BODY => self.owed = None,
                    _ => {
                        self.owed = None;
                        self.phase.set(Phase::HEAD);
                    }
                }
            }
            return read;
        }
        let phase = self.phase.get();
        if phase == Phase::ANSWER || phase == Phase::UPGRADED {
            self.owed = None;
            return read;
        }
        if !self.hurried && self.stopping.has_changed().unwrap_or(true) {
            // Stopping polls every connection once. The time starts again,
            // and is shorter.
            self.hurried = true;
            self.owed = None;
            self.timer = None;
        }
        let since = match self.owed {
            Some((owed, since)) if owed == phase => since,
            _ => Instant::now(),
        };
        self.owed = Some((phase, since));
        let due = if self.hurried {
            since + self.limits.stopping
        } else {
            since + self.limits.running
        };
        let timer = self
            .timer
            .get_or_insert_with(|| Box::pin(tokio::time::sleep_until(due)));
        ready!(timer.as_mut().poll(cx));
        if Instant::now() < due {
            // It was set for an earlier request.
            timer.as_mut().reset(due);
            ready!(timer.as_mut().poll(cx));
        }
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the client stopped sending",
        )))
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.unless_stalled(cx, written)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let written = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.unless_stalled(cx, written)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// The router for each connection, with the address at its other end.
///
/// What `into_make_service_with_connect_info` does. axum gives a `SocketAddr`
/// to its own listeners only.
struct Peers {
    router: Router,
    working: mpsc::Sender<Infallible>,
}

impl Service<IncomingStream<'_, Watched>> for Peers {
    type Response = Peer;
    type Error = Infallible;
    type Future = Ready<Result<Peer, Infallible>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, stream: IncomingStream<'_, Watched>) -> Self::Future {
        std::future::ready(Ok(Peer {
            router: self.router.clone(),
            working: self.working.clone(),
            address: *stream.remote_addr(),
            phase: stream.io().phase.clone(),
            stopping: stream.io().stopping.clone(),
            limits: stream.io().limits,
        }))
    }
}

#[derive(Clone)]
struct Peer {
    router: Router,
    /// Held by what is still worked on. Nothing is ever sent.
    working: mpsc::Sender<Infallible>,
    address: SocketAddr,
    phase: Arc<Phase>,
    stopping: watch::Receiver<bool>,
    limits: Limits,
}

impl Service<Request> for Peer {
    type Response = Response;
    type Error = Infallible;
    type Future = Answer;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, mut request: Request) -> Self::Future {
        request.extensions_mut().insert(ConnectInfo(self.address));
        let mut must_finish = !request.method().is_safe();
        if request.headers().contains_key(header::UPGRADE) || request.method() == Method::CONNECT {
            self.phase.set(Phase::UPGRADED);
            must_finish = false;
        } else if request.body().is_end_stream() {
            self.phase.set(Phase::ANSWER);
        } else {
            self.phase.set(Phase::BODY);
            // A client that asks first sends nothing until the body is read.
            let coming = !request.headers().contains_key(header::EXPECT);
            let phase = self.phase.clone();
            let stopping = self.stopping.clone();
            let limits = self.limits;
            request = request.map(|body| {
                Body::new(Arriving {
                    body,
                    phase,
                    coming,
                    stopping,
                    limits,
                })
            });
        }
        Answer {
            unfinished: must_finish.then(|| Unfinished {
                stopping: self.stopping.clone(),
                limits: self.limits,
                _working: self.working.clone(),
            }),
            answering: Some(self.router.call(request)),
        }
    }
}

/// The application working on a request. Dropped before it is done, which is
/// what happens when the client leaves, it goes on without one.
struct Answer {
    answering: Option<RouteFuture<Infallible>>,
    /// `None` for a request that only reads.
    unfinished: Option<Unfinished>,
}

struct Unfinished {
    stopping: watch::Receiver<bool>,
    limits: Limits,
    _working: mpsc::Sender<Infallible>,
}

impl Future for Answer {
    type Output = Result<Response, Infallible>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let answering = self
            .answering
            .as_mut()
            .expect("an answer is not asked for twice");
        let answer = ready!(Pin::new(answering).poll(cx));
        self.answering = None;
        Poll::Ready(answer)
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let (Some(answering), Some(unfinished)) = (self.answering.take(), self.unfinished.take())
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                let Unfinished {
                    stopping,
                    limits,
                    _working,
                } = unfinished;
                tokio::select! {
                    _ = answering => {}
                    () = too_long(stopping, limits.unwanted, limits.stopping) => {}
                }
            });
        }
    }
}

/// A request body that says when the client has sent all of it, or when
/// nobody wants the rest.
struct Arriving {
    body: Body,
    phase: Arc<Phase>,
    /// Whether the client is sending it, which one that asked with `Expect`
    /// does once it is read.
    coming: bool,
    stopping: watch::Receiver<bool>,
    limits: Limits,
}

impl HttpBody for Arriving {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        self.coming = true;
        let frame = Pin::new(&mut self.body).poll_frame(cx);
        if matches!(&frame, Poll::Ready(Some(Err(_)))) {
            self.coming = false;
        }
        if matches!(frame, Poll::Ready(None)) || self.body.is_end_stream() {
            self.phase.set(Phase::ANSWER);
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.body.size_hint()
    }
}

impl Drop for Arriving {
    fn drop(&mut self) {
        if self.coming
            && !self.body.is_end_stream()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let mut rest = std::mem::take(&mut self.body);
            let phase = self.phase.clone();
            let limit = too_long(
                self.stopping.clone(),
                self.limits.unwanted,
                self.limits.stopping,
            );
            runtime.spawn(async move {
                let all = async {
                    while let Some(Ok(_)) =
                        std::future::poll_fn(|cx| Pin::new(&mut rest).poll_frame(cx)).await
                    {
                    }
                };
                tokio::select! {
                    () = all => {}
                    () = limit => {}
                }
                phase.set(Phase::ANSWER);
            });
            return;
        }
        self.phase.set(Phase::ANSWER);
    }
}
