//! Typed document metadata, inherited from layouts into pages.

use std::borrow::Cow;
use std::collections::BTreeMap;

use axum::response::{IntoResponse, Response};

use crate::document::{Insertion, find, open_tag_end};
use crate::html::PageBody;

/// Metadata managed by Rahti in a root document's `<head>`.
///
/// Scalar values set closer to the page replace values inherited from a
/// layout. Open Graph, Twitter, and extra named metadata merge by key, so a
/// page can replace `og:title` without repeating a layout's `og:site_name`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    title: Option<String>,
    default_title: Option<String>,
    absolute_title: bool,
    title_template: Option<String>,
    description: Option<String>,
    keywords: Option<Vec<String>>,
    canonical: Option<String>,
    alternates: BTreeMap<String, String>,
    robots: Option<Robots>,
    open_graph: BTreeMap<String, String>,
    twitter: BTreeMap<String, String>,
    extra: BTreeMap<String, String>,
}

impl Metadata {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self.absolute_title = false;
        self
    }

    /// Set the title used when no descendant supplies one.
    ///
    /// Unlike [`Self::title`], a default is not formatted by the title
    /// template declared beside it.
    pub fn default_title(mut self, title: impl Into<String>) -> Self {
        self.default_title = Some(title.into());
        self
    }

    /// Set a title that does not use an inherited title template.
    pub fn absolute_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self.absolute_title = true;
        self
    }

    /// Set the template inherited by descendant metadata.
    ///
    /// `{title}` is replaced with the final non-absolute title. A template
    /// without that placeholder is ignored rather than erasing the title.
    pub fn title_template(mut self, template: impl Into<String>) -> Self {
        self.title_template = Some(template.into());
        self
    }

    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn keywords<I, S>(mut self, keywords: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.keywords = Some(keywords.into_iter().map(Into::into).collect());
        self
    }

    pub fn canonical(mut self, url: impl Into<String>) -> Self {
        self.canonical = Some(url.into());
        self
    }

    /// Name this page in another language: `hreflang` is a language tag, or
    /// `x-default` for a reader none of the others fits. Merges by tag.
    pub fn alternate(mut self, hreflang: impl Into<String>, url: impl Into<String>) -> Self {
        self.alternates.insert(hreflang.into(), url.into());
        self
    }

    /// Several [`Self::alternate`] entries, as `rahti::i18n::alternates`
    /// returns them.
    pub fn alternates<I, H, U>(mut self, alternates: I) -> Self
    where
        I: IntoIterator<Item = (H, U)>,
        H: Into<String>,
        U: Into<String>,
    {
        self.alternates.extend(
            alternates
                .into_iter()
                .map(|(hreflang, url)| (hreflang.into(), url.into())),
        );
        self
    }

    pub fn robots(mut self, robots: Robots) -> Self {
        self.robots = Some(robots);
        self
    }

    /// Add an Open Graph field without the `og:` prefix.
    pub fn open_graph(mut self, name: impl Into<String>, content: impl Into<String>) -> Self {
        self.open_graph.insert(name.into(), content.into());
        self
    }

    /// Add a Twitter card field without the `twitter:` prefix.
    pub fn twitter(mut self, name: impl Into<String>, content: impl Into<String>) -> Self {
        self.twitter.insert(name.into(), content.into());
        self
    }

    /// Add another `<meta name="…">` value.
    pub fn meta(mut self, name: impl Into<String>, content: impl Into<String>) -> Self {
        self.extra.insert(name.into(), content.into());
        self
    }

    /// Merge a more specific source into this one.
    pub fn merge(&mut self, child: Metadata) {
        if child.title.is_some() {
            self.title = child.title;
            self.absolute_title = child.absolute_title;
        }
        replace(&mut self.default_title, child.default_title);
        replace(&mut self.title_template, child.title_template);
        replace(&mut self.description, child.description);
        replace(&mut self.keywords, child.keywords);
        replace(&mut self.canonical, child.canonical);
        replace(&mut self.robots, child.robots);
        self.alternates.extend(child.alternates);
        self.open_graph.extend(child.open_graph);
        self.twitter.extend(child.twitter);
        self.extra.extend(child.extra);
    }

    fn rendered_title(&self) -> Option<Cow<'_, str>> {
        let Some(title) = self.title.as_ref() else {
            return self.default_title.as_deref().map(Cow::Borrowed);
        };
        if self.absolute_title {
            return Some(Cow::Borrowed(title));
        }
        match self.title_template.as_deref() {
            Some(template) if template.contains("{title}") => {
                Some(Cow::Owned(template.replace("{title}", title)))
            }
            _ => Some(Cow::Borrowed(title)),
        }
    }

    fn tags(&self) -> String {
        let title = self.rendered_title();
        // Room for a title and a description with their tags, which is what
        // most pages have; a page with more grows it.
        let text = |value: Option<&str>| value.map_or(0, |value| value.len() + 48);
        let mut out =
            String::with_capacity(text(title.as_deref()) + text(self.description.as_deref()));
        if let Some(title) = title {
            out.push_str("<title>");
            escape_text(&title, &mut out);
            out.push_str("</title>");
        }
        if let Some(value) = &self.description {
            meta_name("description", value, &mut out);
        }
        if let Some(values) = &self.keywords {
            meta_name("keywords", &values.join(", "), &mut out);
        }
        if let Some(url) = &self.canonical {
            out.push_str("<link rel=\"canonical\" href=\"");
            escape_attr(url, &mut out);
            out.push_str("\" />");
        }
        for (hreflang, url) in &self.alternates {
            out.push_str("<link rel=\"alternate\" hreflang=\"");
            escape_attr(hreflang, &mut out);
            out.push_str("\" href=\"");
            escape_attr(url, &mut out);
            out.push_str("\" />");
        }
        if let Some(robots) = self.robots {
            meta_name("robots", &robots.content(), &mut out);
        }
        for (name, value) in &self.open_graph {
            out.push_str("<meta property=\"og:");
            escape_attr(name, &mut out);
            out.push_str("\" content=\"");
            escape_attr(value, &mut out);
            out.push_str("\" />");
        }
        for (name, value) in &self.twitter {
            meta_name(&format!("twitter:{name}"), value, &mut out);
        }
        for (name, value) in &self.extra {
            meta_name(name, value, &mut out);
        }
        out
    }
}

fn replace<T>(target: &mut Option<T>, value: Option<T>) {
    if value.is_some() {
        *target = value;
    }
}

/// The two universal robots directives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Robots {
    index: bool,
    follow: bool,
}

impl Robots {
    pub const fn new() -> Self {
        Self {
            index: true,
            follow: true,
        }
    }

    /// Shorthand for `noindex, nofollow` (sign-in, verification, and private utility pages).
    pub const fn noindex() -> Self {
        Self {
            index: false,
            follow: false,
        }
    }

    pub const fn index(mut self, index: bool) -> Self {
        self.index = index;
        self
    }

    pub const fn follow(mut self, follow: bool) -> Self {
        self.follow = follow;
        self
    }

    fn content(self) -> String {
        format!(
            "{}, {}",
            if self.index { "index" } else { "noindex" },
            if self.follow { "follow" } else { "nofollow" }
        )
    }
}

impl Default for Robots {
    fn default() -> Self {
        Self::new()
    }
}

/// A dynamically rendered page together with its request-specific metadata.
pub struct Page<T> {
    content: T,
    metadata: Metadata,
}

impl<T> Page<T> {
    pub fn new(content: T, metadata: Metadata) -> Self {
        Self { content, metadata }
    }
}

impl<T: IntoResponse> IntoResponse for Page<T> {
    fn into_response(self) -> Response {
        let mut response = self.content.into_response();
        response
            .extensions_mut()
            .insert(ResolvedMetadata(self.metadata));
        response
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedMetadata(pub Metadata);

/// Add a static page's metadata below its inherited layouts.
pub async fn apply_metadata(metadata: Metadata, mut response: Response) -> Response {
    if response.extensions().get::<PageBody>().is_none() {
        return response;
    }
    let mut merged = metadata;
    if let Some(dynamic) = response.extensions_mut().remove::<ResolvedMetadata>() {
        merged.merge(dynamic.0);
    }
    response.extensions_mut().insert(ResolvedMetadata(merged));
    response
}

/// Merge two metadata sources from parent to child.
///
/// Public because the generated fallback handler has no middleware stack in
/// which to accumulate its root-layout and not-found metadata.
pub fn merge_metadata(mut parent: Metadata, child: Metadata) -> Metadata {
    parent.merge(child);
    parent
}

pub(crate) fn merge_into_response(metadata: Metadata, response: &mut Response) {
    let existing = response.extensions_mut().remove::<ResolvedMetadata>();
    let mut merged = metadata;
    if let Some(existing) = existing {
        merged.merge(existing.0);
    }
    response.extensions_mut().insert(ResolvedMetadata(merged));
}

/// The resolved tags, in the document's head. The runtime syncs them on a
/// navigation from the head of the document it fetched.
pub(crate) fn insertions(html: &str, metadata: Metadata, out: &mut Vec<Insertion>) {
    let tags = metadata.tags();
    if tags.is_empty() {
        return;
    }
    // In the head the document has; in one written for it when it has none.
    out.push(if let Some(at) = find(html, "</head>") {
        Insertion::before(at, tags)
    } else {
        let at = open_tag_end(html, "<html").unwrap_or(0);
        Insertion::after(at, format!("<head>{tags}</head>"))
    });
}

/// The tags written into a document, the way a root layout does it.
#[cfg(test)]
fn inject(html: String, metadata: Metadata) -> String {
    let mut plan = Vec::new();
    insertions(&html, metadata, &mut plan);
    crate::document::assemble(html, plan)
}

fn meta_name(name: &str, value: &str, out: &mut String) {
    out.push_str("<meta name=\"");
    escape_attr(name, out);
    out.push_str("\" content=\"");
    escape_attr(value, out);
    out.push_str("\" />");
}

fn escape_text(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

fn escape_attr(value: &str, out: &mut String) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

#[cfg(test)]
#[path = "tests/metadata.rs"]
mod tests;
