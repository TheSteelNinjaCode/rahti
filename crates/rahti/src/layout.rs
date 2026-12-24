//! Wrapping a page in its layouts, and writing the document.
//!
//! `src/routes.rs` groups routes by the layout chain they inherit and hangs
//! one [`apply_layout`] layer per layout on the group, deepest layout first.
//! A response therefore climbs out through `(marketing)/layout.rs` and then
//! `app/layout.rs`, which is the nesting order Next.js uses.
//!
//! A page is not placed inside its layout on the server. Each route file is
//! one entry of the route the runtime mounts: a layout is rendered once with
//! `<slot />` where its page goes, and the template below it travels on as
//! the next entry. The outermost layout of a chain, the *root layout*, owns
//! the document and is applied by [`apply_root_layout`]: its `<head>` is
//! served as written, and its body is the first entry. The document's body
//! is then the route's description, `<script type="application/json"
//! pp-app>`, which the runtime replaces with the route it describes.
//!
//! Composition happens on the response rather than at the call site because
//! the build script only text-scans `app/` — it cannot know that
//! `customers/[id]/page.rs` takes a `Path<String>` and so cannot generate a
//! wrapper with the right signature.

use axum::body::{Body, to_bytes};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use super::definition::{Entry, write_description};
use super::document::{Insertion, assemble_body, open_tag_end, rfind};
use super::html::{Html, PageBody, Template};
use super::metadata::{Metadata, ResolvedMetadata};

#[cfg(test)]
#[path = "tests/layout.rs"]
mod tests;

/// Bodies are built in memory by `html!`, so the whole response is already
/// resident. The cap only guards against a handler streaming something huge
/// into a route that a layout covers.
const MAX_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// Where a layout places its page: the runtime mounts the next route entry
/// there.
const SLOT: &str = "<slot />";

/// The route files a response has passed through so far, page first.
#[derive(Clone, Default)]
pub(crate) struct Route(pub(crate) Vec<Entry>);

/// A development error page: served as a plain body, each route file's
/// template placed in the one above it, with no description. The runtime
/// finds nothing to mount and leaves it as served, so the error shows even
/// when the runtime is what failed.
#[derive(Clone, Copy)]
pub(crate) struct PlainDocument;

/// What a layout is called with for its `children`: the place its page
/// goes.
pub fn slot() -> Html {
    // The same text on every request, so it is made once and each layout
    // call is handed a reference to it.
    static PLACED: std::sync::OnceLock<super::html::PreparedMarkup> = std::sync::OnceLock::new();
    Html::__prepare(&PLACED, || Html::from_raw(SLOT.to_string()))
}

/// Feed a response body through one layout.
///
/// Responses without a [`PageBody`] marker are returned untouched, which is
/// what keeps `route.rs` handlers and files served out of `public/` from
/// being wrapped in a page shell.
pub async fn apply_layout(
    layout: impl crate::convention::LayoutFunction,
    res: Response,
) -> Response {
    wrap(layout, None, res, false).await
}

/// Apply a layout and merge the metadata it supplies below its parent.
pub async fn apply_layout_metadata(
    layout: impl crate::convention::LayoutFunction,
    metadata: Metadata,
    res: Response,
) -> Response {
    wrap(layout, Some(metadata), res, false).await
}

/// The same, for the layout that owns the document.
pub async fn apply_root_layout(
    layout: impl crate::convention::LayoutFunction,
    res: Response,
) -> Response {
    wrap(layout, None, res, true).await
}

/// Apply a document-owning layout together with its metadata defaults.
pub async fn apply_root_layout_metadata(
    layout: impl crate::convention::LayoutFunction,
    metadata: Metadata,
    res: Response,
) -> Response {
    wrap(layout, Some(metadata), res, true).await
}

/// The document of a route the router rendered by calling its files
/// directly: `route` from the root layout, rendered with [`slot`], to the
/// page.
///
/// The generated 404 handler is the one caller: it has no layer to hang
/// [`apply_root_layout`] on, because it renders below the static-file
/// fallback rather than inside a route group.
pub fn root_document(route: Vec<Html>) -> Response {
    root_document_metadata(route, Metadata::new())
}

/// Assemble a generated fallback document with its inherited metadata.
pub fn root_document_metadata(route: Vec<Html>, metadata: Metadata) -> Response {
    let mut route = route.into_iter();
    let Some(root) = route.next() else {
        return Html::empty().into_response();
    };
    let entries: Vec<Entry> = route.map(entry).collect();
    // A page like any other: HTML, and marked so the layers that act on a
    // page (the CSRF token among them) act on this one.
    Html::from_raw(document(root, entries, metadata, false, None)).into_response()
}

fn entry(html: Html) -> Entry {
    Entry {
        key: html.file(),
        html,
    }
}

async fn wrap(
    layout: impl crate::convention::LayoutFunction,
    metadata: Option<Metadata>,
    mut res: Response,
    root: bool,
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

    let html = match Template::restore(parts.extensions.remove::<Template>(), bytes) {
        Ok(html) => html,
        Err(_) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "rahti: page body was not valid UTF-8",
            )
                .into_response();
        }
    };
    let mut route = parts.extensions.remove::<Route>().unwrap_or_default();
    route.0.push(entry(html));

    let rendered = layout(slot());
    parts.headers.remove(header::CONTENT_LENGTH);

    if root {
        let metadata = parts
            .extensions
            .remove::<ResolvedMetadata>()
            .map(|resolved| resolved.0)
            .unwrap_or_default();
        route.0.reverse();
        let plain = parts.extensions.remove::<PlainDocument>().is_some();
        let start = crate::dev::enabled().then(std::time::Instant::now);
        let params = parts.extensions.remove::<crate::convention::RouteParams>();
        if crate::ssr::negotiated(None) {
            parts.headers.append(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("private, no-store"),
            );
            parts.headers.append(
                header::VARY,
                axum::http::HeaderValue::from_static("X-PP-Navigation, X-PP-Plans"),
            );
        }
        let body = document(
            rendered,
            route.0,
            metadata,
            plain,
            params.as_ref().map(|p| p.0.as_str()),
        );
        if let Some(start) = start {
            parts.extensions.insert(crate::dev::performance::Document {
                assembly: start.elapsed(),
                bytes: body.len(),
            });
        }
        return Response::from_parts(parts, Body::from(body));
    }

    // The marker stays so any outer layout in the chain still recognises
    // this as a page.
    let (body, template) = Template::split(rendered);
    parts.extensions.insert(template);
    parts.extensions.insert(route);
    Response::from_parts(parts, body)
}

/// The document a root layout renders, with the route's description for a
/// body: `root` rendered with [`slot`], and `below` from the next layout to
/// the page.
///
/// The root layout's `<head>` and the open and close of its `<body>` are
/// served as written. What its `<body>` holds is the route's first entry.
/// What the framework adds is decided against that shell and written into
/// it in one pass: the module preloads, the metadata tags, the description,
/// and in development the diagnostics client.
fn document(
    root: Html,
    below: Vec<Entry>,
    metadata: Metadata,
    plain: bool,
    params: Option<&str>,
) -> String {
    let (text, uses, file) = root.into_parts();
    let (shell, body, at) = split_body(text);
    // Reuse the route stack the layout layers already populated.
    let mut entries = below;
    entries.insert(
        0,
        Entry {
            key: file,
            html: Html::from_parts(body, uses, file),
        },
    );

    let mut plan = Vec::new();
    if let Some(links) = super::preload::links_for(&shell) {
        plan.push(head_placement(&shell, links));
    }
    super::metadata::insertions(&shell, metadata, &mut plan);
    plan.extend(super::dev::insertion(&shell));

    let ssr = !plain && !super::ssr::is_navigation();
    let total: usize = entries.iter().map(|e| e.html.as_str().len()).sum();
    let estimate = if plain {
        total
    } else {
        total + total / 8 + 512 + if ssr { total } else { 0 }
    };
    assemble_body(&shell, plan, at, estimate, |out| {
        if plain {
            out.push_str(&placed(&entries));
            return;
        }
        if ssr {
            let start = out.len();
            out.push_str(super::ssr::SSR_START);
            let body_start = out.len();
            write_placed_ssr(&entries, out);
            if out.len() == body_start {
                out.truncate(start);
            } else {
                out.push_str(super::ssr::SSR_END);
            }
        }
        write_description(&entries, super::loading::description(), params, out);
    })
}

/// Stitch `entries` (outermost layout first, page last) directly into `out` as
/// sanitized SSR HTML without allocating an intermediate stitched buffer.
fn write_placed_ssr(entries: &[Entry], out: &mut String) {
    let Some((first, rest)) = entries.split_first() else {
        return;
    };
    let html = first.html.as_str();
    let uses = first.html.uses();
    if rest.is_empty() {
        if let Some(value) = first.html.prepared() {
            out.push_str(value.ssr());
        } else if !first
            .html
            .segments()
            .is_some_and(|parts| parts.ssr(html, out))
        {
            super::ssr::sanitize_into(html, uses, out);
        }
        return;
    }
    if let Some(pos) = super::document::find(html, SLOT) {
        let before = &html[..pos];
        let after = &html[pos + SLOT.len()..];
        if !before.is_empty() {
            super::ssr::sanitize_into(before, uses, out);
        }
        write_placed_ssr(rest, out);
        if !after.is_empty() {
            super::ssr::sanitize_into(after, uses, out);
        }
    } else {
        super::ssr::sanitize_into(html, uses, out);
    }
}

/// The route's templates as one body: each placed at the first `<slot />`
/// of the one above it.
fn placed(entries: &[Entry]) -> String {
    let mut placed = String::new();
    for entry in entries.iter().rev() {
        placed = entry.html.as_str().replacen(SLOT, &placed, 1);
    }
    placed
}

/// `html` as its shell and its body: the document without what its
/// `<body>` holds, that content, and where it stood in the shell. A layout
/// with no `<body>` is all body, and its shell is empty.
fn split_body(html: String) -> (String, String, usize) {
    let Some(open) = open_tag_end(&html, "<body") else {
        return (String::new(), html, 0);
    };
    let close = rfind(&html, "</body>")
        .filter(|close| *close >= open)
        .unwrap_or(html.len());
    let body = html[open..close].to_string();
    let mut shell = html;
    shell.replace_range(open..close, "");
    (shell, body, open)
}

/// Where `tags` go at the top of the document's head: straight after the
/// opening `<head>`, ahead of the stylesheet and the runtime entry, since a
/// preload is worth most when the browser meets it first.
fn head_placement(html: &str, tags: &'static str) -> Insertion {
    let at = open_tag_end(html, "<head")
        .or_else(|| open_tag_end(html, "<html"))
        .unwrap_or(0);
    Insertion::after(at, tags)
}
