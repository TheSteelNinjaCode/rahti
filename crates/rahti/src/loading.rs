//! Loading regions: what the reader sees while the next page is fetched.
//!
//! A page arrives as one description the runtime renders at once, so there
//! is nothing to suspend on. The wait a `loading.rs` covers is the *navigation* — the
//! moment between a link being clicked and the response coming back. That
//! wait belongs to the browser, so this module's whole job is to hand the
//! runtime the markup.
//!
//! Every route's description lists the app's loading markup with the folder
//! path it sits at (`loading` in the description). At the start of a
//! navigation the runtime shows the markup of the deepest folder that covers
//! the URL it is going to, where the page is, until the new page arrives. It
//! is shown as written: HTML with nothing to run.
//!
//! [`install`] is called once from the generated `router()`.

use std::sync::OnceLock;

use super::definition::json_string;
use super::html::Html;

#[cfg(test)]
#[path = "tests/loading.rs"]
mod tests;

/// Built once, from the generated router, and written into every
/// description.
static LOADING: OnceLock<String> = OnceLock::new();

/// One `loading.rs`: the folder path it sits at (`/customers/[id]`), and its
/// `loading` function.
pub type Region<'a> = (&'a str, fn() -> Html);

/// Record the app's loading markup.
///
/// Called by generated code with one pair per `loading.rs`: the folder path
/// the file sits at, and its `loading` function. The markup is rendered here
/// rather than per request because a loading region takes no arguments and
/// so cannot differ between two requests.
///
/// An app with no `loading.rs` never calls this, and descriptions list none.
pub fn install(regions: &[Region<'_>]) {
    if regions.is_empty() {
        return;
    }
    // A second call is the same router being built twice — in a test, or by a
    // process that assembles more than one. The markup is identical, so the
    // first one standing is correct.
    let _ = LOADING.set(list(regions));
}

/// The loading markup as the description lists it:
/// `[{"path":"/dashboard","markup":"…"}]`.
///
/// Split out from [`install`] so it can be tested without touching the
/// process-wide slot.
fn list(regions: &[Region<'_>]) -> String {
    let mut out = vec![b'['];
    for (index, (path, render)) in regions.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"path\":");
        json_string(path, &mut out);
        out.extend_from_slice(b",\"markup\":");
        json_string(render().as_str(), &mut out);
        out.push(b'}');
    }
    out.push(b']');
    String::from_utf8(out).expect("loading list contains only UTF-8 and ASCII")
}

/// The installed list, if this app has a `loading.rs`.
pub(crate) fn description() -> Option<&'static str> {
    LOADING.get().map(String::as_str)
}
