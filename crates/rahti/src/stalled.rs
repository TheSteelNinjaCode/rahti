//! A browser that stays connected and stops reading.
//!
//! A tab paused in a debugger, a suspended phone, or a client that never
//! meant to read. Its connection is open, so nothing says that it is gone,
//! and whatever feeds it waits: a socket's handler, an rpc's stream.
//!
//! [`patience`] is how long each of them waits. A socket writes its own
//! frames and closes the connection (`ws.rs`). The connection of a streamed
//! rpc is the HTTP server's, which asks the body for its next piece once it
//! has written the last, and never asks again while nobody reads. So
//! [`watched`] measures the time between a piece and the next question, and
//! lets go of the stream when it is too long.

use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::body::{Body, BodyDataStream, Bytes};
use tokio::time::Instant;
use tokio_stream::Stream;

#[cfg(test)]
#[path = "tests/stalled.rs"]
mod tests;

/// How long a browser may leave one piece unread, before the size counts.
pub(crate) const PATIENCE: Duration = Duration::from_secs(40);

/// The slowest reading that still counts as reading, in bytes a second. A
/// large piece on a poor connection is given the time this comes to.
const SLOWEST_READER: usize = 16 * 1024;

/// How long a browser may take over `size` bytes.
pub(crate) fn patience(base: Duration, size: usize) -> Duration {
    base + Duration::from_secs((size / SLOWEST_READER) as u64)
}

/// `body`, dropped once nobody has read it for longer than [`patience`].
///
/// Dropping it is what tells the producer: its `send` returns `false`. A
/// browser that reads again then finds an error, never an end that looks
/// complete.
pub(crate) fn watched(body: Body) -> Body {
    let shared = Arc::new(Mutex::new(Shared {
        body: Some(body.into_data_stream()),
        due: None,
    }));
    let watch = shared.clone();
    let watcher = tokio::spawn(async move {
        loop {
            let due = lock(&watch).due;
            match due {
                Some(due) if due <= Instant::now() => {
                    // Dropped after the lock is given back: what it holds is
                    // the application's.
                    let left = lock(&watch).body.take();
                    drop(left);
                    return;
                }
                Some(due) => tokio::time::sleep_until(due).await,
                None => tokio::time::sleep(PATIENCE / 8).await,
            }
        }
    });
    Body::from_stream(Watched {
        shared,
        watcher: watcher.abort_handle(),
    })
}

struct Shared {
    body: Option<BodyDataStream>,
    /// When the next question is overdue. `None` while the stream has nothing
    /// to say: the server has asked and is waiting, however long that takes.
    due: Option<Instant>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Watched {
    shared: Arc<Mutex<Shared>>,
    watcher: tokio::task::AbortHandle,
}

impl Stream for Watched {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut shared = lock(&self.shared);
        let Some(body) = shared.body.as_mut() else {
            return Poll::Ready(Some(Err(axum::Error::new(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the browser stopped reading this stream",
            )))));
        };
        let next = Pin::new(body).poll_next(cx);
        shared.due = match &next {
            Poll::Ready(Some(Ok(piece))) => Some(Instant::now() + patience(PATIENCE, piece.len())),
            _ => None,
        };
        next
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.watcher.abort();
    }
}
