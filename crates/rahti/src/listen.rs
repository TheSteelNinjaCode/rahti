//! The server's listener.
//!
//! ## Where the address comes from
//!
//! `rahti.config.json` records the address a project develops on, and the
//! generated `routes.rs` hands that pair to [`listen`] as `HOST` and `PORT`.
//! A managed platform does not read that file: it starts the built binary and
//! names the address through the environment, usually assigning a different
//! port on every deploy. So the environment wins — `PORT` overrides the
//! configured port and `HOST` overrides the configured host, both read through
//! [`crate::load_env`], so a `.env` sets them locally too.
//!
//! That is the whole deployment story for the address: a project develops on
//! the address it was scaffolded with and deploys with no edit to `main.rs`,
//! no second copy of the port in `rahti.config.json`, and no platform-specific
//! branch. A variable exported empty counts as unset — a platform that writes
//! `PORT=` has not chosen a port.
//!
//! `HOST` is an override rather than a requirement, because the scaffolded
//! host is already the wildcard: `cargo rahti new` writes `0.0.0.0`, the one
//! address that answers both on this machine and to whatever routes traffic
//! into a container. A project that narrowed it to the loopback is the one
//! that needs `HOST` set in a deployment.
//!
//! ## Development stays on this machine
//!
//! In dev mode a configured wildcard binds the loopback instead: `0.0.0.0`
//! becomes `127.0.0.1`. A development server carries diagnostics and tooling
//! endpoints nobody else on the network should reach, and an operating
//! system's firewall asks before an unknown program may accept connections
//! from other machines — Windows asks again for every new executable path,
//! which is every restart. A loopback listener is asked about by nothing.
//! `HOST` is never rewritten, so `HOST=0.0.0.0` is how a development server
//! answers a phone on the same network or a container's port mapping.
//!
//! A loopback bind has one hazard a wildcard does not. Windows lets
//! `127.0.0.1` be bound over another process's `0.0.0.0` on the same port,
//! and then gives the loopback's traffic to the newcomer: a second
//! application would start on the first one's port and take `localhost` from
//! it without either saying so. So a loopback port something already answers
//! on counts as busy, exactly as a refused bind does.
//!
//! ## When the port is taken
//!
//! Binding's overwhelmingly common failure — `AddrInUse` — has two correct
//! answers depending on who is running:
//!
//! - In development the culprit is a server from an earlier run still holding
//!   the port, and the developer's goal is a running server, not that exact
//!   port. So dev mode walks forward to the next free port and says so; the
//!   `Server running on` line that follows names the address that actually
//!   bound. This holds however the port was chosen: a developer who sets
//!   `PORT` in a `.env` still gets a server.
//! - In production the port is a contract — a platform's router or a reverse
//!   proxy points at it — so moving off it silently would break the deployment
//!   in a way nothing reports. A release build states the conflict, names
//!   where the port came from, and exits.
//!
//! Dev mode is [`crate::dev::enabled`]: the build profile, overridden either
//! way by `RAHTI_DEV`.
//!
//! A port can also be half taken. `0.0.0.0` binds IPv4 only, and an operating
//! system lets a different process hold the same port on IPv6. The bind then
//! succeeds, but the `http://localhost:…` line points a browser at the other
//! server, because `localhost` resolves to `::1` first. So a wildcard IPv4
//! bind counts as busy when another server answers `[::1]` on its port: dev
//! mode moves on as it would for any busy port, and a release build keeps the
//! port it was given and says that `localhost` reaches someone else.
//!
//! A moved port does not disturb CSRF: the token cookie's name is derived per
//! request from the browser's own `Host` header, not from the configured port.

use std::io::ErrorKind;
use std::net::SocketAddr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::net::TcpListener;

#[cfg(test)]
#[path = "tests/listen.rs"]
mod tests;

/// Overrides the configured port. The name every managed platform sets.
pub const PORT_ENV: &str = "PORT";

/// Overrides the configured host. A platform that expects a specific bind
/// address says so here; most only need the default `0.0.0.0` a container
/// image already uses.
pub const HOST_ENV: &str = "HOST";

/// Whether this process narrowed a configured wildcard to the loopback. Such
/// a listener is still named `localhost`, as the wildcard it stands for is.
static NARROWED: AtomicBool = AtomicBool::new(false);

/// Where [`listen`] bound, as [`local_url`] names it.
static BOUND_URL: OnceLock<String> = OnceLock::new();

/// The address [`listen`] bound, once it has: what development mode
/// advertises when `APP_URL` is unset.
pub(crate) fn bound_url() -> Option<String> {
    BOUND_URL.get().cloned()
}

/// The loopback a configured wildcard binds in development, or `None` when
/// the host is bound as configured: outside dev mode, and for any address
/// that names an interface.
fn development_host(host: &str, dev: bool) -> Option<&'static str> {
    match host {
        "0.0.0.0" if dev => Some("127.0.0.1"),
        "[::]" if dev => Some("[::1]"),
        _ => None,
    }
}

/// Bind the address the environment names, or the one `routes.rs` configures.
///
/// Returns the listener, or exits the process with an explanation — the same
/// contract the rest of startup (`db::connect`, the auth policy) holds to: a
/// server that cannot start says why once, without a backtrace.
pub async fn listen(host: &str, port: u16) -> TcpListener {
    let listener = bind(host, port).await;
    let _ = BOUND_URL.set(local_url(&listener));
    crate::dev::announce(&listener);
    listener
}

async fn bind(host: &str, port: u16) -> TcpListener {
    // Both variables may come from a `.env`, so the file has to be in the
    // environment before either is read. Idempotent, and startup calls it
    // from `db::connect` and the auth policy too.
    crate::load_env();

    let host = match from_env(HOST_ENV) {
        Some(host) => host,
        None => match development_host(host, crate::dev::enabled()) {
            Some(loopback) => {
                NARROWED.store(true, Ordering::Release);
                println!(
                    "rahti dev: answering on this machine only. Set {HOST_ENV}={host} to \
                     answer on the network."
                );
                loopback.to_string()
            }
            None => host.to_string(),
        },
    };
    let (port, source) = match from_env(PORT_ENV) {
        Some(raw) => (parse_port(&raw), PortSource::Environment),
        None => (port, PortSource::Config),
    };

    let addr = format!("{host}:{port}");
    match bind_unclaimed(&addr).await {
        Ok(listener) if shadowed(&listener).await => {
            if crate::dev::enabled() {
                drop(listener);
                if let Some(listener) = next_free(&host, port).await {
                    let moved = listener.local_addr().map(|a| a.port()).unwrap_or(0);
                    println!(
                        "rahti dev: localhost:{port} is answered by another server on IPv6 \
                         ([::1]:{port}) — using port {moved} instead."
                    );
                    return listener;
                }
                eprintln!("rahti: no free port after {port}.");
                std::process::exit(1);
            }
            eprintln!(
                "rahti: warning: another server answers [::1]:{port}, so \
                 http://localhost:{port} reaches it, not this one. Use \
                 http://127.0.0.1:{port}, or stop the other server."
            );
            listener
        }
        Ok(listener) => listener,
        Err(e) if e.kind() == ErrorKind::AddrInUse => {
            if crate::dev::enabled()
                && let Some(listener) = next_free(&host, port).await
            {
                let moved = listener.local_addr().map(|a| a.port()).unwrap_or(0);
                println!("rahti dev: {addr} is in use — using port {moved} instead.");
                return listener;
            }
            eprintln!(
                "rahti: {addr} is already in use.\n  \
                 Another server is still running — stop it, or change {}.",
                source.describe()
            );
            std::process::exit(1);
        }
        Err(e) => {
            eprintln!("rahti: cannot listen on {addr}: {e}");
            std::process::exit(1);
        }
    }
}

/// Which of the two answers to "change the port" applies, so a conflict tells
/// the reader where the value it is complaining about actually lives.
enum PortSource {
    Config,
    Environment,
}

impl PortSource {
    fn describe(&self) -> String {
        match self {
            Self::Config => "`server.port` in rahti.config.json".to_string(),
            Self::Environment => format!("the {PORT_ENV} environment variable"),
        }
    }
}

/// A variable's value, with a blank one counted as unset.
fn from_env(name: &str) -> Option<String> {
    present(std::env::var(name).ok())
}

/// The value a variable carries, or `None` for absent, blank, or whitespace.
///
/// Separate from the reading so it can be tested without touching the
/// process's own environment, which every other test shares.
fn present(raw: Option<String>) -> Option<String> {
    let value = raw?.trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// `PORT` as a port number, or an exit — a platform handing us something that
/// is not a port is a misconfiguration to report, not a value to guess at.
///
/// `0` is honored rather than rejected: it asks the OS for a free port, which
/// is what a test harness wants.
fn parse_port(raw: &str) -> u16 {
    raw.parse::<u16>().unwrap_or_else(|_| {
        eprintln!(
            "rahti: {PORT_ENV}={raw} is not a TCP port.\n  \
             Expected a number from 0 to 65535."
        );
        std::process::exit(1);
    })
}

/// Where to open a browser, for a listener bound anywhere.
///
/// A bind address and a destination are not the same thing, and `0.0.0.0` is
/// only the first: it means "every interface on this machine", which is a
/// sentence about listening, not somewhere to send a request. A browser handed
/// it says so — Chrome refuses `http://0.0.0.0:3000` with
/// `ERR_ADDRESS_INVALID` — so a startup line that printed the bind address
/// verbatim gave the developer a URL that cannot be clicked, on exactly the
/// configuration a deployment needs.
///
/// Which is the configuration people end up developing on, because a platform
/// reaches the process from outside the container and `127.0.0.1` refuses it.
/// So the wildcard is printed as `localhost`: the same server, named the way
/// this machine can reach it. Any other address is already a destination and
/// is printed as it is.
pub fn local_url(listener: &TcpListener) -> String {
    url_of(
        listener
            .local_addr()
            .expect("a bound listener has an address"),
        NARROWED.load(Ordering::Acquire),
    )
}

/// Where this machine reaches a listener, for tooling: a wildcard bind answers
/// on the loopback of its own family.
pub(crate) fn local_address(addr: SocketAddr) -> String {
    match addr.ip() {
        ip if !ip.is_unspecified() => addr.to_string(),
        std::net::IpAddr::V4(_) => format!("127.0.0.1:{}", addr.port()),
        std::net::IpAddr::V6(_) => format!("[::1]:{}", addr.port()),
    }
}

/// The printing half, separated from the socket so it can be tested over the
/// addresses that matter rather than over whatever this machine will bind.
fn url_of(addr: SocketAddr, narrowed: bool) -> String {
    // Both wildcards — `0.0.0.0` and `[::]` — answer on the loopback the
    // browser is about to use, and so does the loopback development binds in
    // a wildcard's place.
    if named_localhost(addr, narrowed) {
        return format!("http://localhost:{}", addr.port());
    }
    // `SocketAddr`'s own formatting brackets IPv6, which is what a URL wants.
    format!("http://{addr}")
}

/// Whether a listener on `addr` is printed as `localhost`: a wildcard, or the
/// loopback that development bound instead of one.
fn named_localhost(addr: SocketAddr, narrowed: bool) -> bool {
    addr.ip().is_unspecified() || (narrowed && addr.ip().is_loopback())
}

/// The first port after `port` that accepts a bind.
///
/// Increments until something is free, so a run of stranded servers is walked
/// straight past — each busy port costs one refused bind, nothing more. The
/// scan ends where ports do, at 65535; it never wraps back below the
/// configured port, because ports below it belong to other deliberate
/// configurations.
async fn next_free(host: &str, port: u16) -> Option<TcpListener> {
    for candidate in port.checked_add(1)?..=u16::MAX {
        if let Ok(listener) = bind_unclaimed(&format!("{host}:{candidate}")).await
            && !shadowed(&listener).await
        {
            return Some(listener);
        }
    }
    None
}

/// Bind `addr`, refusing a loopback port another server already answers on.
///
/// An operating system refuses most such binds itself. Windows does not: it
/// lets a loopback address be bound over another process's wildcard and
/// routes the loopback's connections to the newer socket, which would hand
/// this server a port that belongs to a running application.
async fn bind_unclaimed(addr: &str) -> std::io::Result<TcpListener> {
    if let Ok(target) = addr.parse::<SocketAddr>()
        && target.ip().is_loopback()
        && target.port() != 0
    {
        // Asked together with the question `shadowed` asks next, because on
        // Windows each costs its whole timeout when the answer is no.
        let (claimed, _) = tokio::join!(answered(target), shadow_probe(target));
        if claimed {
            return Err(ErrorKind::AddrInUse.into());
        }
    }
    TcpListener::bind(addr).await
}

/// What [`shadowed`] is about to ask about a listener on `addr`, asked early
/// and remembered, so that a start pays for the two probes once.
async fn shadow_probe(addr: SocketAddr) -> bool {
    let narrowed = NARROWED.load(Ordering::Acquire);
    if !(addr.is_ipv4() && named_localhost(addr, narrowed)) {
        return false;
    }
    let taken = answered(SocketAddr::from((
        std::net::Ipv6Addr::LOCALHOST,
        addr.port(),
    )))
    .await;
    *SHADOW
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((addr.port(), taken));
    taken
}

/// The last answer [`shadow_probe`] got, with the port it asked about.
static SHADOW: std::sync::Mutex<Option<(u16, bool)>> = std::sync::Mutex::new(None);

/// Whether something accepts a connection on `addr`.
///
/// Asked by connecting, not by binding: Windows lets a loopback address be
/// bound over another process's wildcard, so a bind probe misses exactly the
/// server in the way. A live listener accepts at once; a closed port is
/// refused at once on Linux and macOS, and Windows retries it until the
/// timeout, which is all this check can cost.
async fn answered(addr: SocketAddr) -> bool {
    matches!(
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            tokio::net::TcpStream::connect(addr),
        )
        .await,
        Ok(Ok(_))
    )
}

/// Whether `localhost` on this listener's port reaches another process: an
/// IPv4 bind printed as `localhost`, with something else accepting
/// connections on `[::1]`.
async fn shadowed(listener: &TcpListener) -> bool {
    let Ok(addr) = listener.local_addr() else {
        return false;
    };
    if !(addr.is_ipv4() && named_localhost(addr, NARROWED.load(Ordering::Acquire))) {
        return false;
    }
    let remembered = SHADOW
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    match remembered {
        Some((port, taken)) if port == addr.port() => taken,
        _ => {
            answered(SocketAddr::from((
                std::net::Ipv6Addr::LOCALHOST,
                addr.port(),
            )))
            .await
        }
    }
}
