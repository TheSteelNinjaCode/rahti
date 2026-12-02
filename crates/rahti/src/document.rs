//! Writing the framework's own markup into a finished document.
//!
//! A root document gains several pieces after its layout has rendered: the
//! root-layout identity and module preloads at the top of the head, the
//! managed metadata tags, the metadata template, the loading regions, and in
//! development the diagnostics client. Each piece knows where it goes; none
//! of them copies the document to get there. They are collected as
//! [`Insertion`]s against the document as the layout rendered it, and
//! [`assemble`] writes them into the document's own buffer.

use std::borrow::Cow;

#[cfg(test)]
#[path = "tests/document.rs"]
mod tests;

/// One piece of markup and the place it is written.
#[derive(Debug)]
pub(crate) struct Insertion {
    /// Byte offset into the document as the layout rendered it.
    at: usize,
    /// Which side of its anchor the text belongs on, which decides the order
    /// of two insertions at one offset.
    side: Side,
    text: Cow<'static, str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    /// Directly after an opening tag, or at the very start of the document.
    After,
    /// Directly before a closing tag, or at the very end of the document.
    Before,
}

impl Insertion {
    /// Text that follows its anchor: the opening tag ending at `at`, or the
    /// start of the document.
    pub(crate) fn after(at: usize, text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            at,
            side: Side::After,
            text: text.into(),
        }
    }

    /// Text that precedes its anchor: the closing tag starting at `at`, or
    /// the end of the document.
    pub(crate) fn before(at: usize, text: impl Into<Cow<'static, str>>) -> Self {
        Self {
            at,
            side: Side::Before,
            text: text.into(),
        }
    }
}

/// Write `insertions` into `html`.
///
/// The insertions are given in the order the pieces are decided, and that
/// order settles ties. Two pieces before the same closing tag appear in the
/// order given, the later one nearer the tag. Two pieces after the same
/// opening tag appear in reverse, the later one nearer the tag. A piece that
/// follows an anchor is written ahead of one that precedes the next anchor at
/// the same offset — an empty `<head></head>` holds both, in that order.
pub(crate) fn assemble(mut html: String, insertions: Vec<Insertion>) -> String {
    if insertions.is_empty() {
        return html;
    }

    let mut order: Vec<(usize, &Insertion)> = insertions.iter().enumerate().collect();
    order.sort_by_key(|(index, insertion)| {
        let index = *index as isize;
        match insertion.side {
            Side::After => (insertion.at, 0, -index),
            Side::Before => (insertion.at, 1, index),
        }
    });

    // Written into the document's own buffer, last place first, so an offset
    // decided against the original text is still right when its turn comes.
    // The buffer grows at most once. Building the result in a second buffer
    // the size of the document measured slower than moving its tail.
    let added: usize = insertions
        .iter()
        .map(|insertion| insertion.text.len())
        .sum();
    let end = html.len();
    html.reserve(added);
    for (_, insertion) in order.into_iter().rev() {
        html.insert_str(insertion.at.min(end), &insertion.text);
    }
    html
}

/// Where `needle` first starts in `html`.
///
/// Every piece asks the whole document a question or two — is the identity
/// there already, where does the body end — and most of the answers are "no"
/// or "at the very end", so each is a pass over all of it. This search reads
/// the document a vector at a time, which `str::find` does not for a needle
/// longer than a byte, and that made these questions most of the cost of
/// wrapping a page.
pub(crate) fn find(html: &str, needle: &str) -> Option<usize> {
    memchr::memmem::find(html.as_bytes(), needle.as_bytes())
}

/// Where `needle` last starts in `html`.
pub(crate) fn rfind(html: &str, needle: &str) -> Option<usize> {
    memchr::memmem::rfind(html.as_bytes(), needle.as_bytes())
}

/// Whether `html` holds `needle` anywhere.
pub(crate) fn contains(html: &str, needle: &str) -> bool {
    find(html, needle).is_some()
}

/// The index just past the `>` of the first `name` tag, if the document has
/// one.
pub(crate) fn open_tag_end(html: &str, name: &str) -> Option<usize> {
    // `<header>` starts with `<head`, so the character after the name has to
    // be one an open tag may continue with: whitespace, `>` or `/`.
    memchr::memmem::find_iter(html.as_bytes(), name.as_bytes()).find_map(|at| {
        let rest = &html[at + name.len()..];
        let next = rest.chars().next()?;
        if !(next.is_whitespace() || next == '>' || next == '/') {
            return None;
        }
        rest.find('>').map(|end| at + name.len() + end + 1)
    })
}
