//! The application's public origin, stated once.
//!
//! A deployment answers on one origin — `https://app.example.com` — and more
//! than one part of the framework has to name it: the Agent2Agent card
//! advertises it, and the MCP endpoint admits requests addressed to it.
//! `APP_URL` is where it is written, and [`app_url`] is how it is read.
//!
//! It is not the listener's address. `HOST` and `PORT` say where this process
//! binds; `APP_URL` says how a client reaches it, which behind a proxy or a
//! platform's router is a different host, port and scheme.
//!
//! The value is an origin: a scheme and a host, with an optional port, and no
//! path, query or credentials. It is HTTPS; development mode also accepts
//! HTTP on the loopback. In development an unset `APP_URL` is the address
//! [`crate::listen`] bound, so a project runs with nothing configured and a
//! port that moved off a busy one is still the port that is advertised.

use std::net::IpAddr;

use axum::http::Uri;

#[cfg(test)]
#[path = "tests/app_url.rs"]
mod tests;

/// The public origin of the application.
pub const APP_URL_ENV: &str = "APP_URL";

/// What `APP_URL` holds.
pub(crate) enum Configured {
    /// Absent, or exported empty.
    Unset,
    /// Present and not an origin this process may advertise.
    Invalid,
    /// The origin, without a trailing slash.
    Valid(String),
}

/// `APP_URL` as the environment states it, without the development fallback.
pub(crate) fn configured() -> Configured {
    crate::load_env();
    read(
        std::env::var(APP_URL_ENV).ok().as_deref(),
        crate::dev::enabled(),
    )
}

fn read(value: Option<&str>, development: bool) -> Configured {
    match value.map(str::trim).filter(|value| !value.is_empty()) {
        None => Configured::Unset,
        Some(url) if valid(url, development) => {
            Configured::Valid(url.trim_end_matches('/').to_owned())
        }
        Some(_) => Configured::Invalid,
    }
}

/// The application's public origin, without a trailing slash.
///
/// `APP_URL` when it is set and valid. In development mode an unset `APP_URL`
/// is the address [`crate::listen`] bound, once it has. `None` otherwise: an
/// invalid value is never repaired, and a release build never guesses.
pub fn app_url() -> Option<String> {
    match configured() {
        Configured::Valid(url) => Some(url),
        Configured::Invalid => None,
        Configured::Unset => development_url(),
    }
}

/// The bound listener's address, when development mode may stand it in.
pub(crate) fn development_url() -> Option<String> {
    if !crate::dev::enabled() {
        return None;
    }
    crate::listen::bound_url().filter(|url| valid(url, true))
}

/// Whether `origin` is one this process may advertise.
pub(crate) fn valid(origin: &str, development: bool) -> bool {
    let Ok(uri) = origin.parse::<Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    let host = authority.host();
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    !authority.as_str().contains('@')
        && uri.path() == "/"
        && uri.query().is_none()
        && (uri.scheme_str() == Some("https")
            || (development && loopback && uri.scheme_str() == Some("http")))
}
