//! Wrapping a page in its layouts.
//!
//! `src/routes.rs` groups routes by the layout chain they inherit and hangs
//! one [`apply_layout`] layer per layout on the group, deepest layout first.
//! A response therefore climbs out through `(marketing)/layout.rs` and then
//! `app/layout.rs`, which is the nesting order Next.js uses.
//!
//! The outermost layout of a chain is the *root layout*: the one that owns
//! the document. It is applied by [`apply_root_layout`] instead, which is the
//! same wrap plus the identity the client runtime navigates by — see
//! [`ROOT_LAYOUT_HEADER`].
//!
//! Composition happens on the response rather than at the call site because
//! the build script only text-scans `app/` — it cannot know that
//! `customers/[id]/page.rs` takes a `Path<String>` and so cannot generate a
//! wrapper with the right signature.

use axum::body::{Body, to_bytes};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

use super::document::{Insertion, assemble, contains, open_tag_end};
use super::html::{Html, PageBody};
use super::metadata::{Metadata, ResolvedMetadata};

#[cfg(test)]
#[path = "tests/layout.rs"]
mod tests;

/// Bodies are built in memory by `html!`, so the whole response is already
/// resident. The cap only guards against a handler streaming something huge
/// into a route that a layout covers.
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// Which root layout rendered this response.
///
/// PulsePoint reads it off the navigation `fetch` and compares it with the
/// `<meta name="pp-root-layout">` of the document already on screen. Equal
/// means the two pages share a document shell and the body can be swapped in
/// place; different means they do not, and the runtime falls back to a full
/// browser load so the new shell's stylesheets, scripts and `<head>` actually
/// take effect.
///
/// Lowercase because `HeaderValue`/`HeaderName` want it that way; HTTP header
/// names are case-insensitive and the client reads `X-PP-Root-Layout`.
pub const ROOT_LAYOUT_HEADER: HeaderName = HeaderName::from_static("x-pp-root-layout");

/// The same identity, in the document itself.
const ROOT_LAYOUT_META: &str = "name=\"pp-root-layout\"";

/// Feed a response body through one layout.
///
/// Responses without a [`PageBody`] marker are returned untouched, which is
/// what keeps `route.rs` handlers and files served out of `public/` from
/// being wrapped in a page shell.
pub async fn apply_layout(layout: fn(Html) -> Html, res: Response) -> Response {
    wrap(layout, None, res, None).await
}

/// Apply a layout and merge the metadata it supplies below its parent.
pub async fn apply_layout_metadata(
    layout: fn(Html) -> Html,
    metadata: Metadata,
    res: Response,
) -> Response {
    wrap(layout, Some(metadata), res, None).await
}

/// The same, for the layout that owns the document.
///
/// `id` names the root layout — a value the build derives from the layout
/// file, so two root layouts never share one. It is written into the response
/// header and into the document's `<head>`, which is the pair the client
/// navigation compares.
pub async fn apply_root_layout(
    layout: fn(Html) -> Html,
    id: &'static str,
    res: Response,
) -> Response {
    wrap(layout, None, res, Some(id)).await
}

/// Apply a document-owning layout together with its metadata defaults.
pub async fn apply_root_layout_metadata(
    layout: fn(Html) -> Html,
    id: &'static str,
    metadata: Metadata,
    res: Response,
) -> Response {
    wrap(layout, Some(metadata), res, Some(id)).await
}

/// A page the router assembled by calling its layouts directly, marked as the
/// document of `id`.
///
/// The generated 404 handler is the one caller: it has no layer to hang
/// [`apply_root_layout`] on, because it renders below the static-file
/// fallback rather than inside a route group.
pub fn root_document(id: &'static str, html: Html) -> Response {
    root_document_metadata(id, html, Metadata::new())
}

/// Assemble a generated fallback document with its inherited metadata.
pub fn root_document_metadata(id: &'static str, html: Html, metadata: Metadata) -> Response {
    let html = html.into_string();
    let mut plan = Vec::with_capacity(5);
    plan.extend(head_insertion(&html, id));
    super::metadata::insertions(&html, metadata, &mut plan);
    plan.extend(super::loading::insertion(&html));
    plan.extend(super::dev::insertion(&html));
    let mut res = Html::from_raw(assemble(html, plan)).into_response();
    set_root_header(&mut res, id);
    res
}

async fn wrap(
    layout: fn(Html) -> Html,
    metadata: Option<Metadata>,
    mut res: Response,
    root: Option<&'static str>,
) -> Response {
    if res.extensions().get::<PageBody>().is_none() {
        return res;
    }

    if let Some(metadata) = metadata {
        super::metadata::merge_into_response(metadata, &mut res);
    }

    let (mut parts, body) = res.into_parts();

    let bytes = match to_bytes(body, MAX_PAGE_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "rahti: page body too large to wrap in its layout",
            )
                .into_response();
        }
    };

    let inner = match String::from_utf8(bytes.into()) {
        Ok(inner) => inner,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "rahti: page body was not valid UTF-8",
            )
                .into_response();
        }
    };

    let wrapped = layout(Html::from_raw(inner)).into_string();

    // What the framework adds is decided against the document as the layout
    // rendered it and written in one pass, rather than one copy of the
    // document per piece.
    let mut plan = Vec::with_capacity(5);

    // The root layout owns the document, so it is the one wrap that can carry
    // the app-wide furniture: the dev client (nothing outside dev mode), the
    // identity the client navigates by, and the loading regions it reads at
    // the start of a navigation. A nested layout's output is children of the
    // root's deferred `<template>`: a script added there would never run, and
    // would make a page with no client code of its own look like one.
    if let Some(id) = root {
        plan.extend(head_insertion(&wrapped, id));
        let metadata = parts
            .extensions
            .remove::<ResolvedMetadata>()
            .map(|resolved| resolved.0)
            .unwrap_or_default();
        super::metadata::insertions(&wrapped, metadata, &mut plan);
        plan.extend(super::loading::insertion(&wrapped));
        // Last before `</body>`, after anything else placed there.
        plan.extend(super::dev::insertion(&wrapped));
    }
    let body = assemble(wrapped, plan);

    // The length changed, and the marker stays so any outer layout in the
    // chain still recognises this as a page.
    parts.headers.remove(header::CONTENT_LENGTH);
    let mut res = Response::from_parts(parts, Body::from(body));
    if let Some(id) = root {
        set_root_header(&mut res, id);
    }
    res
}

fn set_root_header(res: &mut Response, id: &str) {
    if let Ok(value) = HeaderValue::from_str(id) {
        res.headers_mut().insert(ROOT_LAYOUT_HEADER, value);
    }
}

/// Lifts the hydration cloak when scripting is off. A root layout hides its
/// `<body>` until the runtime has mounted it — `opacity: 0`, no pointer
/// events, no selection, as inline style — and nothing would ever lift it
/// in a browser that runs no script, so a page served live would still show
/// nothing. An `!important` declaration outranks the inline one.
const NO_SCRIPT_REVEAL: &str = "<noscript><style>body{opacity:1!important;\
     pointer-events:auto!important;user-select:auto!important}</style></noscript>";

/// The document's head furniture: its `<meta name="pp-root-layout">`
/// identity, the [`NO_SCRIPT_REVEAL`] style, and a module preload for each
/// import of the application entry it loads.
///
/// A layout that already carries the meta wrote it by hand; leave it, so an
/// author who wants to pin the identity themselves can.
fn head_insertion(html: &str, id: &str) -> Option<Insertion> {
    let mut tags = String::new();
    if !contains(html, ROOT_LAYOUT_META) {
        tags.push_str("<meta ");
        tags.push_str(ROOT_LAYOUT_META);
        tags.push_str(" content=\"");
        tags.push_str(&escape(id));
        tags.push_str("\" />");
    }
    tags.push_str(NO_SCRIPT_REVEAL);
    if let Some(links) = super::preload::links_for(html) {
        tags.push_str(links);
    }
    Some(head_placement(html, tags))
}

/// Where `tags` go at the top of the document's head.
fn head_placement(html: &str, tags: String) -> Insertion {
    // Straight after the opening `<head>`, ahead of the stylesheet and the
    // runtime entry: the client only ever queries for the identity, but a
    // document reads better with it at the top, and a preload is worth most
    // when the browser meets it first.
    //
    // A layout is free to render a document without a head. The parser keeps
    // a `<meta>` in the body where it finds it, and `querySelector` finds it
    // there, so the pair still matches. With neither, the tags lead.
    let at = open_tag_end(html, "<head")
        .or_else(|| open_tag_end(html, "<body"))
        .unwrap_or(0);
    Insertion::after(at, tags)
}

/// Attribute-safe. Ids are build-derived identifiers, so this only matters
/// for a `pp-component` name an author wrote by hand.
fn escape(id: &str) -> String {
    id.replace('&', "&amp;").replace('"', "&quot;")
}
