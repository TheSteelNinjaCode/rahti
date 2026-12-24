//! Rahti's runtime.
//!
//! `rahti-build` runs at build time and produces the app's `src/routes.rs`;
//! this crate is what that generated code, and every `page.rs`, actually
//! calls.
//!
//! The `html!` macro expands to `::rahti::` paths — absolute, naming this
//! crate itself rather than a path inside whoever is compiling — so the
//! expansion compiles the same wherever it is written.

mod app_url;
mod assets;
mod attachment;
mod attrs;
pub mod auth;
pub mod authorization;
#[cfg(feature = "browser-test")]
pub mod browser;
pub mod cache;
pub mod client;
mod compression;
pub mod convention;
mod definition;
mod dev;
mod document;
mod env;
mod error;
mod exact;
pub mod hot;
mod html;
pub mod i18n;
pub mod jobs;
mod layout;
mod listen;
mod loading;
pub mod memory;
mod metadata;
mod middleware;
pub mod observability;
mod open_streams;
mod preload;
pub mod rate_limit;
mod registry;
pub mod request_pipeline;
mod rpc;
/// What `html!` checks a `pp.rpc` call against; written by `#[rpc]`.
#[doc(hidden)]
pub mod rpc_check;
pub mod schedule;
pub mod security;
mod serve;
#[doc(hidden)]
pub mod shape;
mod shutdown;
mod ssr;
mod stalled;
mod static_export;
mod statics;
pub mod testing;
pub mod time;
mod upload;
pub mod validation;
#[cfg(feature = "ws")]
pub mod ws;
#[cfg(feature = "mcp")]
pub use rahti_mcp as mcp;

#[cfg(feature = "a2a")]
pub mod a2a;

/// The application's one public origin, `APP_URL`.
pub use app_url::{APP_URL_ENV, app_url};
/// Versioned asset URLs: `asset("/css/styles.css")` is a URL the browser
/// keeps without revalidating until a deploy changes a public file. The
/// generated router installs the version and the route that answers it.
pub use assets::{asset, install as install_assets, routes as asset_routes};
/// The header that makes a response a download with a name of its own.
pub use attachment::attachment;
/// Attributes decided at runtime: whether one is written, and what an
/// `@{..attrs}` spread brings. `AttrList` and `attribute` are what `html!` expands
/// into; `Attrs` and `Attributes` are what an application writes.
pub use attrs::{AttrList, Attributes, Attrs, Presence, attribute};
/// The auth layer, under the name generated code calls it by — beside `csrf`
/// and `revalidate`, which is where it sits in the router.
pub use auth::layer as auth_guard;
/// Brotli or gzip over every response the generated router sends.
pub use compression::layer as compression;
pub use dev::database as database_metrics;
pub use dev::{DEV_ENV, revalidate, routes as dev_routes};
/// `.env` into the process environment, once. Called by `AuthSettings::from_env`
/// and by the application's `db::connect_if_configured`, so a project reaches its variables
/// whether or not it has a database.
pub use env::load_env;
pub use error::{
    Error, ErrorInfo, ErrorSource, Result, apply_error, method_not_allowed, panic_response,
};
pub use html::{Html, PageBody, Render, RenderJs, guard_binding_dollar};
pub use layout::{
    apply_layout, apply_layout_metadata, apply_root_layout, apply_root_layout_metadata,
    root_document, root_document_metadata, slot,
};
/// The listener `main` serves on. Binds the configured address; in dev mode a
/// busy port falls forward to the next free one, in release it is an error.
/// `local_url` is where to open a browser for it — a wildcard bind address is
/// not somewhere a browser can go, so it is named as the loopback of its own
/// family, `127.0.0.1` or `[::1]`.
pub use listen::{listen, local_url};
/// The app's `loading.rs` files, installed once by the generated router.
pub use loading::install as install_loading;
pub use metadata::{Metadata, Page, Robots, apply_metadata, merge_metadata};
/// The `#[socket]` attribute, behind the same feature as the module it
/// expands against: without `ws` the attribute would write code that names
/// `rahti::ws`, and the error should say the feature is off rather than
/// point into generated tokens.
#[cfg(feature = "ws")]
pub use rahti_macros::socket;
pub use rahti_macros::{component, html, job, rpc, shapes};
pub use rate_limit::{layer as rate_limit, state as rate_limit_state};
pub use registry::{RpcEntry, RpcHandler, check_rpc_names, dispatch as dispatch_registered};
pub use rpc::{
    __rpc_extensions, __rpc_scope, RpcArgument, RpcBody, RpcCall, RpcResponse, RpcReturn,
    TypedRpcSender, TypedRpcStream, csrf, rpc_extension, rpc_failed, rpc_name, rpc_ok,
    rpc_panic_response, rpc_stream, rpc_unknown,
};
pub use security::layer as security_headers;
pub use serve::serve;
pub use shutdown::{
    Shutdown, begin as begin_shutdown, signal as shutdown_signal, watch as watch_shutdown,
};
pub use static_export::{
    StaticExportError, StaticExportRedirect, StaticExportReport, StaticExportSkip, StaticRoute,
    export_static, static_output,
};
pub use statics::{PUBLIC_DIR_ENV, public_dir, public_files};
pub use upload::{
    DEFAULT_MAX_FILE, DEFAULT_MAX_FILE_COUNT, DEFAULT_MAX_JSON, DEFAULT_MAX_UPLOAD,
    DEFAULT_SPILL_THRESHOLD, MAX_FILE_COUNT_ENV, MAX_FILE_ENV, MAX_JSON_ENV, MAX_UPLOAD_ENV,
    RpcFile, RpcFileReader, RpcUpload, SPILL_DIR_ENV, SPILL_THRESHOLD_ENV, max_file,
    max_file_count, max_json, max_upload, spill_dir, spill_threshold,
};
pub use validation::{VALIDATION_STATUS, Validate, ValidationErrors, ValidationResult, Validator};

/// Serialization, for the values an `#[rpc]` sends back.
///
/// Re-exported so a page can name the JSON types it answers with without the
/// app having to depend on serde directly — and so generated code has one
/// path to reach it by.
pub use serde_json;

/// Re-exported so `#[rpc]` can submit a registry entry from any crate that
/// depends on `rahti`, without that crate having to depend on `inventory`
/// itself — the same reason the macros are re-exported here.
pub use inventory;

/// Re-exported for the same reason as the macros: `#[rpc]` writes a shim
/// whose parameter is an axum request, and an application that only depends
/// on `rahti` must not have to add axum to its own manifest to use an
/// attribute this crate provides.
pub use axum;
