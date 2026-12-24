//! Versioned asset URLs: public files a browser may keep for a year.
//!
//! A file under `public/` is served at its own path with no freshness, so a
//! browser either asks again on every load or trusts a copy that a deploy has
//! replaced. [`asset`] gives the same file a second URL that carries a
//! version of the whole public directory:
//!
//! ```text
//! /css/styles.css  ->  /_rahti/v/3f9c2a41d07b/css/styles.css
//! ```
//!
//! The version is a hash of every public file and of the client registry, so
//! it changes exactly when a deploy changes one of them, and two replicas of
//! the same build agree on it. A response under the current version is
//! `immutable` for a year: a returning reader makes no request for it at all.
//! A request under any other version — a document rendered by the previous
//! deploy, or by a replica that has not been replaced yet — is still answered
//! with the file this process has, but as `no-cache`, so a mismatched copy is
//! never kept under a name that promises it will not change.
//!
//! Everything a versioned file loads by a relative URL stays under the
//! version: a stylesheet's fonts, and the modules `public/js/main.js`
//! imports. `../_rahti/client.js` from the entry reaches the client registry
//! the same way, which is why this module serves it too.
//!
//! In development the files change under a running server and are reloaded
//! by path, and a static export has no server to answer the prefix, so in
//! both [`asset`] returns the path it was given.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tower::ServiceExt;
use tower_http::services::ServeDir;

#[cfg(test)]
#[path = "tests/assets.rs"]
mod tests;

/// The URL prefix every versioned asset is served under.
pub const PREFIX: &str = "/_rahti/v/";

/// A year, and a promise that the bytes at this URL never change.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// A file is hashed by content up to this size and by length beyond it, so a
/// directory holding video does not hold up startup.
const MAX_HASHED_BYTES: u64 = 8 * 1024 * 1024;

/// Content hashed across the whole directory before the rest is hashed by
/// length alone, for the same reason.
const HASH_BUDGET_BYTES: u64 = 64 * 1024 * 1024;

/// The version of this process's public files, once the router installs it.
static VERSION: OnceLock<String> = OnceLock::new();

/// `PREFIX` and the version, as [`asset`] writes it in front of a path.
static ACTIVE_PREFIX: OnceLock<String> = OnceLock::new();

/// Set while a static export renders: its pages are served by a file host.
static EXPORTING: AtomicBool = AtomicBool::new(false);

/// Called once by the generated `router()`, before any page renders.
///
/// Hashes the public directory and the client registry into the version, and
/// reads the entry script's imports for the root layout to preload. In
/// development no version is installed and [`asset`] returns plain paths.
pub fn install(public_dir: &Path) {
    let prefix = if crate::dev::enabled() {
        None
    } else {
        let version = VERSION
            .get_or_init(|| version_of(public_dir, &crate::client::module().etag))
            .as_str();
        Some(
            ACTIVE_PREFIX
                .get_or_init(|| format!("{PREFIX}{version}"))
                .as_str(),
        )
    };
    crate::preload::install(public_dir, prefix);
}

/// The URL to load a public file by.
///
/// Give it the file's path from the URL root, as it would be written without
/// this call — `asset("/css/styles.css")`. In production the result carries
/// the version of the public directory and is cached by the browser without
/// revalidation; in development and during a static export it is `path`
/// unchanged.
///
/// Use it for files that ship with the application. A file the application
/// writes or replaces while it runs is not part of the version: link it by
/// its plain path.
pub fn asset(path: &str) -> String {
    versioned(active_prefix(), path)
}

/// Whether the current render must write plain paths. Held by the static
/// exporter for as long as it drives the router.
pub(crate) fn exporting(on: bool) {
    EXPORTING.store(on, Ordering::Relaxed);
}

/// Whether a static export is driving the router.
pub(crate) fn is_exporting() -> bool {
    EXPORTING.load(Ordering::Relaxed)
}

pub(crate) fn active_prefix() -> Option<&'static str> {
    if is_exporting() {
        return None;
    }
    ACTIVE_PREFIX.get().map(String::as_str)
}

fn versioned(prefix: Option<&str>, path: &str) -> String {
    match prefix {
        // Only a path from the URL root can be moved under the prefix: a
        // relative one already follows the document, and `//host/…` or a full
        // URL names another origin.
        Some(prefix) if path.starts_with('/') && !path.starts_with("//") => {
            let mut url = String::with_capacity(prefix.len() + path.len());
            url.push_str(prefix);
            url.push_str(path);
            url
        }
        _ => path.to_string(),
    }
}

/// The path a versioned URL stands for: `/_rahti/v/<version>/js/main.js` is
/// `/js/main.js`. `None` for a path outside the prefix.
pub(crate) fn unversioned(path: &str) -> Option<&str> {
    let rest = path.strip_prefix(PREFIX)?;
    let slash = rest.find('/')?;
    Some(&rest[slash..])
}

/// Whether `path` is a versioned URL of the client registry, which is served
/// from memory rather than from the public directory.
pub(crate) fn is_client_registry(path: &str) -> bool {
    unversioned(path) == Some(crate::client::PATH)
}

#[derive(Clone)]
struct Served {
    public_dir: PathBuf,
    /// Fixed for a test; a router reads the installed version per request,
    /// because routes are built before `install` in no particular order.
    version: Option<String>,
}

/// The route answering every versioned URL.
pub fn routes(public_dir: PathBuf) -> Router {
    routes_with(Served {
        public_dir,
        version: None,
    })
}

fn routes_with(served: Served) -> Router {
    Router::new()
        .route(&format!("{PREFIX}{{*rest}}"), get(serve))
        .with_state(served)
}

async fn serve(State(served): State<Served>, mut request: Request) -> Response {
    let path = request.uri().path();
    let Some(inner) = unversioned(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let requested = &path[PREFIX.len()..path.len() - inner.len()];
    let current = served
        .version
        .as_deref()
        .or_else(|| VERSION.get().map(String::as_str))
        .is_some_and(|version| version == requested);

    let mut response = if inner == crate::client::PATH {
        crate::client::serve(request.headers().clone()).await
    } else {
        // The file's own path, encoded as it arrived, so `ServeDir` applies
        // the same decoding and traversal rules as it does at the URL root.
        let Ok(uri) = inner.parse() else {
            return StatusCode::NOT_FOUND.into_response();
        };
        *request.uri_mut() = uri;
        match ServeDir::new(&served.public_dir).oneshot(request).await {
            Ok(response) => response.map(Body::new),
            Err(never) => match never {},
        }
    };

    let found = response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED;
    if found {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(if current { IMMUTABLE } else { "no-cache" }),
        );
    }
    response
}

/// One hash over the public directory and the client registry.
fn version_of(public_dir: &Path, registry: &str) -> String {
    let mut files = Vec::new();
    collect(public_dir, public_dir, &mut files);
    // Directory order is the file system's; the version must not be.
    files.sort();

    let mut hash = Fnv::new();
    let mut budget = HASH_BUDGET_BYTES;
    hash.write(registry.as_bytes());
    for (relative, path) in files {
        hash.write(relative.as_bytes());
        let len = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
        hash.write(&len.to_le_bytes());
        if len <= MAX_HASHED_BYTES
            && len <= budget
            && let Ok(bytes) = std::fs::read(&path)
        {
            budget -= len;
            hash.write(&bytes);
        }
    }
    format!("{:012x}", hash.finish() & 0xffff_ffff_ffff)
}

/// Every file under `dir`, as its `/`-separated path from `root`.
fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            collect(root, &path, out);
        } else if kind.is_file()
            && let Ok(relative) = path.strip_prefix(root)
        {
            let relative = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push((relative, path));
        }
    }
}

/// FNV-1a, 64 bits: a version is a cache key, not a signature.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
        // A separator, so `ab` + `c` and `a` + `bc` hash apart.
        self.0 ^= 0xff;
        self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}
