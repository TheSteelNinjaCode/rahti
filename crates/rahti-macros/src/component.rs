//! Naming what a template's client code belongs to.
//!
//! Every route file under `app/` gets an identifier of the form
//! `<kind>_<hash>`, which names its script's function in the client registry
//! so a stack frame says which file threw. The hash covers the file's path
//! below the app directory:
//!
//! ```text
//! src/app/page.rs                  page_9f2b41c7
//! src/app/users/page.rs            page_a004a681
//! src/app/customers/[id]/page.rs   page_1c8d5e30
//! src/app/(marketing)/layout.rs    layout_6b0f2a94
//! src/app/not-found.rs             not_found_44e1c8b2
//! ```
//!
//! The value is used verbatim as a JavaScript variable name, so it has to be
//! a valid identifier: `[A-Za-z_$][A-Za-z0-9_$]*` and not a reserved word.
//! Deriving it from a hash rather than from the path segments is what
//! guarantees that — directory names like `[[...slug]]` and `(marketing)`
//! carry characters no identifier may contain.
//!
//! It is a name for a stack frame only: a route's description and a runtime
//! message name the file by its path, [`route_file`].
//!
//! A client component's definition is keyed by its file and function
//! instead, since one file may hold several: see [`definition_key`].

/// Set by `rahti-build` via `cargo:rustc-env`, so a project that moves
/// its app directory keeps working. rustc passes its own environment to
/// proc macros, which run in-process during expansion.
const APP_DIR_ENV: &str = "RAHTI_APP_DIR";

const DEFAULT_APP_DIR: &str = "src/app";

#[cfg(test)]
#[path = "tests/component.rs"]
mod tests;

/// The identifier for the file an `html!` block was written in.
///
/// `None` for anything that is not a convention file under the app directory
/// or its sibling `native/` tree — a helper module has no route to be
/// identified by.
pub fn identifier(file: &str) -> Option<String> {
    let path = file.replace('\\', "/");
    let app_dir = std::env::var(APP_DIR_ENV)
        .unwrap_or_else(|_| DEFAULT_APP_DIR.to_string())
        .replace('\\', "/");
    let app_trimmed = app_dir.trim_end_matches('/');
    let app_marker = format!("{app_trimmed}/");
    let native_dir = match app_trimmed.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => format!("{parent}/native"),
        _ => "native".to_string(),
    };
    let native_marker = format!("{native_dir}/");

    // Spans report the path rustc was given, which may be absolute.
    let (relative, key_source) = if let Some((_, rel)) = path.rsplit_once(&app_marker) {
        (rel, rel.to_string())
    } else if let Some((_, rel)) = path.rsplit_once(&native_marker) {
        // Prefixed so `src/native/android/page.rs` never hashes the same as
        // a website page at `src/app/android/page.rs`.
        (rel, format!("_native/{rel}"))
    } else {
        return None;
    };
    let name = relative.rsplit_once('/').map_or(relative, |(_, name)| name);

    let kind = match name {
        "page.rs" => "page",
        "layout.rs" => "layout",
        "error.rs" => "error",
        // Underscored: `not-found` is not a legal identifier.
        "not-found.rs" => "not_found",
        _ => return None,
    };

    Some(format!("{kind}_{:08x}", fnv1a32(&key_source)))
}

/// The key a client component's definition is sent under:
/// `src/components/ui/dialog.rs#DialogContent`, the file below the crate's
/// root and the function, so a runtime message names the file to open.
pub fn definition_key(file: &str, function: &str) -> String {
    format!("{}#{function}", route_file(file))
}

/// A file as the build names it, `src/app/page.rs`: what a route's
/// description and a runtime message name a route file by.
pub fn route_file(file: &str) -> String {
    crate::rpc_shapes::current_file().unwrap_or_else(|| file.replace('\\', "/"))
}

/// FNV-1a, 32-bit.
///
/// Chosen over `DefaultHasher`, whose output std explicitly does not promise
/// to keep stable: these names end up in checked-in markup and in client
/// code, so the same path must hash the same on every machine and release.
pub fn fnv1a32(input: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in input.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

pub use rahti_js::is_valid_js_identifier;
