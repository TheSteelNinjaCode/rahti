//! Stopping.
//!
//! `axum::serve` shuts down gracefully by waiting for every open connection
//! to finish, which is right for a request that is still being answered and
//! wrong for one that is never going to finish on its own. The dev SSE stream
//! is the second kind: it stays open for as long as a browser sits on the
//! page, so Ctrl+C would print its message and then hang until the terminal
//! killed the process.
//!
//! So stopping is broadcast, not just awaited. [`signal`] resolves on Ctrl+C,
//! or on what a service manager sends in its place, and tells the rest of the
//! process; anything holding a response open ends it when its [`Shutdown`]
//! fires.

use std::sync::OnceLock;

use tokio::sync::broadcast;

#[cfg(test)]
#[path = "tests/shutdown.rs"]
mod tests;

fn channel() -> &'static broadcast::Sender<()> {
    static CHANNEL: OnceLock<broadcast::Sender<()>> = OnceLock::new();
    // Capacity 1: the message carries no information beyond having been
    // sent, so a receiver that lags has still learned the only thing there
    // was to learn.
    CHANNEL.get_or_init(|| broadcast::channel(1).0)
}

/// Resolves once the process should stop, having told every subscriber:
/// on Ctrl+C; on `SIGTERM`, which is what `docker stop`, systemd and
/// Kubernetes send; on Windows' Ctrl+Break, console close and system
/// shutdown; or when something in the process calls [`begin`], which is how
/// `cargo rahti stop` reaches a server with no terminal to press Ctrl+C in.
///
/// Hand this to `axum::serve(..).with_graceful_shutdown(..)`.
pub async fn signal() {
    let requested = watch();
    tokio::select! {
        result = tokio::signal::ctrl_c() => result.expect("failed to install Ctrl+C handler"),
        _ = service_manager() => {}
        _ = requested.fired() => {}
    }

    begin();
}

/// Resolves when whatever runs this process asks it to end.
#[cfg(unix)]
async fn service_manager() {
    use tokio::signal::unix::{SignalKind, signal};

    signal(SignalKind::terminate())
        .expect("failed to install the SIGTERM handler")
        .recv()
        .await;
}

/// Resolves when whatever runs this process asks it to end.
#[cfg(windows)]
async fn service_manager() {
    use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};

    let mut broken = ctrl_break().expect("failed to install Ctrl+Break handler");
    let mut closed = ctrl_close().expect("failed to install the console close handler");
    let mut ending = ctrl_shutdown().expect("failed to install the system shutdown handler");
    tokio::select! {
        _ = broken.recv() => {}
        _ = closed.recv() => {}
        _ = ending.recv() => {}
    }
}

/// Start shutting down, without waiting for a signal.
///
/// [`signal`] is the operating system's answer to "when do we stop", and it is
/// the one a web deployment has. A packaged native application has a
/// different one: the user closed the window, or Android is destroying the
/// activity. Neither delivers `SIGINT`, and on Android nothing ever will — so
/// the host says when instead of waiting to be told.
///
/// What it does is the second half of [`signal`]: every [`Shutdown`] fires, so
/// the dev event stream and every open WebSocket end rather than holding a
/// graceful shutdown open until something kills the process.
///
/// Idempotent. A second call sends a second message to receivers that have
/// already stopped listening, which is nothing.
pub fn begin() {
    // Fails only when nothing is subscribed, which is the common case and
    // not an error.
    let _ = channel().send(());
}

/// A promise that shutdown has begun.
///
/// Take one with [`watch`] *before* awaiting it. A broadcast receiver only
/// sees what is sent after it subscribes, so subscribing at the moment of the
/// wait would race [`signal`] and could miss it outright.
pub struct Shutdown(broadcast::Receiver<()>);

impl Shutdown {
    /// Resolves when shutdown starts — or immediately if it already has.
    pub async fn fired(mut self) {
        // `Err` is a closed or lagged channel. Neither can mean "keep
        // waiting": the sender is static and never dropped, so the only way
        // here is a signal that was sent.
        let _ = self.0.recv().await;
    }
}

/// Subscribe to shutdown. Cheap, and safe to call per request.
pub fn watch() -> Shutdown {
    Shutdown(channel().subscribe())
}
