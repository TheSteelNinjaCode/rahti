//! Server-rendered HTML projection and SPA navigation detection.
//!
//! Rahti routes still carry `<script type="application/json" pp-app>` so
//! PulsePoint can register component classes, instantiate nested component
//! trees, and evaluate client bindings before attaching live DOM. Beside that
//! blueprint, initial document responses also emit browser-safe server-rendered
//! HTML wrapped in [`SSR_START`]..[`SSR_END`] so the browser paints real
//! markup immediately (and crawlers, static exports, and no-JS readers see the
//! page).
//!
//! Raw `{…}` bindings cannot be written straight into HTML: `<input type="date"
//! value="{date}">` logs browser validation warnings, `<img src="{url}">`
//! triggers bogus network requests, and custom elements inside `<table>` or
//! `<svg>` are foster-parented by the HTML parser. [`sanitize`] projects the
//! stitched route templates into clean, warning-free HTML while leaving all
//! static markup, `@{…}` server values, and server components intact.

use std::future::Future;

use super::definition::Uses;
use axum::http::HeaderMap;

#[cfg(test)]
#[path = "tests/ssr.rs"]
mod tests;

/// Comment marker opening the server-rendered HTML range inside `<body>`.
pub(crate) const SSR_START: &str = "<!--pp-ssr-->";
/// Comment marker closing the server-rendered HTML range inside `<body>`.
pub(crate) const SSR_END: &str = "<!--/pp-ssr-->";
/// Request header PulsePoint sends on SPA navigation fetches.
const NAV_HEADER: &str = "x-pp-navigation";

tokio::task_local! {
    static SPA_NAVIGATION: Option<axum::http::HeaderValue>;
}

/// Whether `headers` came from a PulsePoint SPA navigation fetch.
pub(crate) fn is_navigation_request(headers: &HeaderMap) -> bool {
    headers
        .get(NAV_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("true") || value == "1")
}

/// Run `future` marked as an SPA navigation request so root-layout assembly
/// can omit the SSR HTML layer and send only the `pp-app` description.
pub(crate) async fn scope_navigation<F: Future>(
    plans: Option<axum::http::HeaderValue>,
    future: F,
) -> F::Output {
    SPA_NAVIGATION.scope(plans, future).await
}

pub(crate) fn known_plans(headers: &HeaderMap) -> Option<axum::http::HeaderValue> {
    let value = headers.get("x-pp-plans")?;
    if value.len() > 131
        || !value
            .as_bytes()
            .split(|b| *b == b',')
            .all(|id| id.len() == 32 && id.iter().all(u8::is_ascii_hexdigit))
    {
        return None;
    }
    Some(value.clone())
}

pub(crate) fn negotiated(id: Option<&str>) -> bool {
    SPA_NAVIGATION
        .try_with(|plans| {
            plans.as_ref().is_some_and(|plans| {
                id.is_none_or(|id| {
                    plans
                        .as_bytes()
                        .split(|b| *b == b',')
                        .any(|value| value == id.as_bytes())
                })
            })
        })
        .unwrap_or(false)
}

/// Whether the current request is a PulsePoint SPA navigation fetch.
pub(crate) fn is_navigation() -> bool {
    SPA_NAVIGATION.try_with(|_| ()).is_ok()
}

/// Attributes that trigger immediate browser validation warnings, resource
/// fetches, or broken state when their value contains an unevaluated `{…}`
/// binding. Omitted from SSR HTML whenever a `{…}` binding is present.
fn is_omit_when_bound(name: &str) -> bool {
    const OMIT: &[&str] = &[
        "src",
        "srcset",
        "sizes",
        "imagesrcset",
        "imagesizes",
        "poster",
        "href",
        "action",
        "formaction",
        "value",
        "min",
        "max",
        "step",
        "pattern",
        "style",
        "disabled",
        "checked",
        "selected",
        "open",
        "required",
        "readonly",
        "multiple",
        "novalidate",
        "autofocus",
        "inert",
        "controls",
        "autoplay",
        "loop",
        "muted",
        "playsinline",
        "default",
        "reversed",
        "ismap",
        "itemscope",
        "allowfullscreen",
        "download",
        "async",
        "defer",
        "nomodule",
        "formnovalidate",
    ];
    OMIT.iter().any(|k| name.eq_ignore_ascii_case(k))
}

/// Containers where the HTML parser foster-parents or rejects `<x-…>` custom
/// elements.
fn is_parser_restricted_container(tag: &str) -> bool {
    const RESTRICTED: &[&str] = &[
        "table", "thead", "tbody", "tfoot", "tr", "colgroup", "select", "optgroup", "svg",
    ];
    RESTRICTED.iter().any(|k| tag.eq_ignore_ascii_case(k))
}

/// HTML void elements that never push onto the open-element stack.
fn is_void_element(tag: &str) -> bool {
    const VOID: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ];
    VOID.iter().any(|k| tag.eq_ignore_ascii_case(k))
}

fn starts_with_ascii_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// Fast SIMD check: `sanitize_into` only ever transforms `{…}` bindings,
/// `pp-*` attributes, `<x-…>` custom elements, or `<slot>` tags. When none of
/// those appear, the HTML can be copied verbatim in one slice.
pub(crate) fn needs_sanitize(html: &str) -> bool {
    let bytes = html.as_bytes();
    if memchr::memchr(b'{', bytes).is_some() {
        return true;
    }
    // `pp-`, `<x-`, and `</x-` all contain `-`, which is rare in plain markup.
    let mut i = 0;
    while let Some(pos) = memchr::memchr(b'-', &bytes[i..]) {
        let at = i + pos;
        if at >= 2
            && (bytes[at - 2] == b'p' || bytes[at - 2] == b'P')
            && (bytes[at - 1] == b'p' || bytes[at - 1] == b'P')
        {
            return true;
        }
        if at >= 2
            && (bytes[at - 1] == b'x' || bytes[at - 1] == b'X')
            && (bytes[at - 2] == b'<'
                || (at >= 3 && bytes[at - 2] == b'/' && bytes[at - 3] == b'<'))
        {
            return true;
        }
        i = at + 1;
    }
    // Check for `<slot` / `</slot` (lowercase fast-path via memmem, plus rare uppercase `S`).
    if memchr::memmem::find(bytes, b"slot").is_some() {
        return true;
    }
    i = 0;
    while let Some(pos) = memchr::memchr(b'S', &bytes[i..]) {
        let at = i + pos;
        if at + 4 <= bytes.len()
            && bytes[at..at + 4].eq_ignore_ascii_case(b"slot")
            && at > 0
            && (bytes[at - 1] == b'<' || (at > 1 && bytes[at - 1] == b'/' && bytes[at - 2] == b'<'))
        {
            return true;
        }
        i = at + 1;
    }
    false
}

/// Project stitched route markup into browser-safe SSR HTML.
///
/// Leaves static markup, `@{…}` server values (whose literal braces are
/// already escaped as `&#123;`/`&#125;`), and server components intact while
/// stripping PulsePoint-only scripts, `pp-for` templates, `pp-on*` handlers,
/// and unevaluated `{…}` client bindings.
#[cfg(test)]
pub(crate) fn sanitize(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    sanitize_into(html, &Uses::new(), &mut out);
    out
}

/// Same as [`sanitize`], appending directly into `out` to avoid an extra
/// full-page allocation.
pub(crate) fn sanitize_into(html: &str, uses: &Uses, out: &mut String) {
    if !needs_sanitize(html) {
        out.push_str(html);
        return;
    }
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut restricted_depth: usize = 0;
    let mut restricted_stack: Vec<&str> = Vec::new();

    while i < len {
        if bytes[i] == b'<' {
            // HTML comment: pass through unchanged.
            if html[i..].starts_with("<!--") {
                if let Some(end) = html[i + 4..].find("-->") {
                    let next = i + 4 + end + 3;
                    out.push_str(&html[i..next]);
                    i = next;
                } else {
                    out.push_str(&html[i..]);
                    break;
                }
                continue;
            }

            // Declaration / doctype / CDATA: pass through to `>`.
            if i + 1 < len && (bytes[i + 1] == b'!' || bytes[i + 1] == b'?') {
                if let Some(end) = memchr::memchr(b'>', &bytes[i..]) {
                    let next = i + end + 1;
                    out.push_str(&html[i..next]);
                    i = next;
                } else {
                    out.push_str(&html[i..]);
                    break;
                }
                continue;
            }

            // Closing tag `</name>`.
            if i + 1 < len && bytes[i + 1] == b'/' {
                let Some(tag_end) = find_tag_end(html, i) else {
                    out.push_str(&html[i..]);
                    break;
                };
                let name = tag_name(&html[i + 2..tag_end - 1]);
                if name.eq_ignore_ascii_case("slot") {
                    i = tag_end;
                    continue;
                }
                if is_parser_restricted_container(name)
                    && let Some(pos) = restricted_stack
                        .iter()
                        .rposition(|t| t.eq_ignore_ascii_case(name))
                {
                    restricted_stack.truncate(pos);
                    restricted_depth = restricted_stack.len();
                }
                if starts_with_ascii_ci(name, "x-") && restricted_depth > 0 {
                    i = tag_end;
                    continue;
                }
                out.push_str(&html[i..tag_end]);
                i = tag_end;
                continue;
            }

            // Opening tag `<name ...>`.
            if i + 1 < len && bytes[i + 1].is_ascii_alphabetic() {
                let Some(tag_end) = find_tag_end(html, i) else {
                    out.push_str(&html[i..]);
                    break;
                };
                let inner = &html[i + 1..tag_end - 1];
                let name = tag_name(inner);
                let attr_src = &inner[name.len()..];
                let self_closing = attr_src.trim_end().ends_with('/');

                // `<script>` handling: drop PulsePoint component scripts;
                // preserve data scripts (`application/json`, `ld+json`).
                if name.eq_ignore_ascii_case("script") {
                    let close_end = find_raw_close(html, tag_end, "script").unwrap_or(len);
                    let attrs_clean = if self_closing {
                        attr_src.trim_end().strip_suffix('/').unwrap_or(attr_src)
                    } else {
                        attr_src
                    };
                    let is_pp_script = parse_attrs(attrs_clean)
                        .iter()
                        .any(|a| a.name_eq("pp-script"));
                    if !is_pp_script {
                        out.push_str(&html[i..close_end]);
                    }
                    i = close_end;
                    continue;
                }

                // `<style>` handling: preserve CSS verbatim (CSS braces are not bindings).
                if name.eq_ignore_ascii_case("style") {
                    let close_end = find_raw_close(html, tag_end, "style").unwrap_or(len);
                    out.push_str(&html[i..close_end]);
                    i = close_end;
                    continue;
                }

                // `<template pp-for="…">`: omit the whole template block.
                if name.eq_ignore_ascii_case("template") {
                    let attrs_clean = if self_closing {
                        attr_src.trim_end().strip_suffix('/').unwrap_or(attr_src)
                    } else {
                        attr_src
                    };
                    if parse_attrs(attrs_clean).iter().any(|a| a.name_eq("pp-for")) {
                        i = skip_nested_template(html, tag_end);
                        continue;
                    }
                }

                // Stray `<slot>` / `<slot />`: omit.
                if name.eq_ignore_ascii_case("slot") {
                    i = tag_end;
                    continue;
                }

                // `<x-…>` inside parser-restricted containers: omit the wrapper
                // tag so the HTML parser never foster-parents it.
                let is_custom = starts_with_ascii_ci(name, "x-");
                if is_custom && restricted_depth > 0 {
                    i = tag_end;
                    continue;
                }

                if !self_closing && !is_void_element(name) && is_parser_restricted_container(name) {
                    restricted_stack.push(name);
                    restricted_depth = restricted_stack.len();
                }

                // Fast path for ordinary tags with no bindings or `pp-` attrs.
                if !is_custom
                    && memchr::memchr(b'{', attr_src.as_bytes()).is_none()
                    && !has_pp_prefix(attr_src.as_bytes())
                {
                    out.push_str(&html[i..tag_end]);
                    i = tag_end;
                    continue;
                }

                let attrs_clean = if self_closing {
                    attr_src.trim_end().strip_suffix('/').unwrap_or(attr_src)
                } else {
                    attr_src
                };
                let mut attrs = parse_attrs(attrs_clean);
                let mut projection = None;
                if is_custom
                    && !self_closing
                    && let Some((_, definition)) = uses.iter().find(|(tag, _)| *tag == name)
                    && definition.compose.is_none()
                {
                    project_wrapper_class(definition.template, &mut attrs);
                    if html[tag_end..]
                        .strip_prefix("</")
                        .and_then(|s| s.strip_prefix(name))
                        .is_some_and(|s| s.starts_with('>'))
                    {
                        projection = definition.projection();
                    }
                }

                let start = out.len();
                // Emit sanitized opening tag.
                out.push('<');
                out.push_str(name);
                for attr in attrs {
                    write_sanitized_attr(&attr, is_custom, out);
                }
                if self_closing {
                    out.push_str(" /");
                }
                if let Some(view) = projection {
                    out.push_str(" pp-ssr>");
                    out.push_str(view);
                    // Projection requires an exact empty host. Consume its
                    // matching close here. Identical adjacent hosts share
                    // these sanitized bytes, never state or request data.
                    let end = tag_end + name.len() + 3;
                    out.push_str(&html[tag_end..end]);
                    let host = &html[i..end];
                    let projected = start..out.len();
                    i = end;
                    while html[i..].starts_with(host) {
                        out.extend_from_within(projected.clone());
                        i += host.len();
                    }
                    continue;
                } else {
                    out.push('>');
                }
                i = tag_end;
                continue;
            }
        }

        // Text node: copy until next `<` or `{`, stripping `{…}` client bindings.
        if bytes[i] == b'{'
            && let Some(end) = find_binding_end(html, i)
        {
            i = end;
            continue;
        }

        let start = i;
        let next = memchr::memchr2(b'<', b'{', &bytes[i + 1..]).map_or(len, |off| i + 1 + off);
        out.push_str(&html[start..next]);
        i = next;
    }
}

// A text cut must be outside every tag. Reject markup whose interpretation
// can depend on parser state carried across cuts.
pub(crate) fn independent_run(mut text: &str) -> bool {
    let mut hosts = 0usize;
    while let Some(start) = text.find('<') {
        if text[..start].contains(['{', '}']) {
            return false;
        }
        let Some(end) = find_tag_end(text, start) else {
            return false;
        };
        let tag = tag_name(text[start + 1..end - 1].trim_start_matches('/'));
        if tag.starts_with(['!', '?'])
            || is_parser_restricted_container(tag)
            || ["script", "style", "template", "slot"]
                .iter()
                .any(|s| tag.eq_ignore_ascii_case(s))
        {
            return false;
        }
        if starts_with_ascii_ci(tag, "x-") {
            if text[start..].starts_with("</") {
                let Some(depth) = hosts.checked_sub(1) else {
                    return false;
                };
                hosts = depth;
            } else {
                hosts += 1;
            }
        }
        text = &text[end..];
    }
    hosts == 0 && !text.contains(['{', '}'])
}

/// Only project ordinary leaf markup. A slot needs its writer, a nested
/// component needs its own definition, and resources and form controls
/// must not be activated before the browser evaluates their bindings.
pub(crate) fn leaf_projection(template: &str) -> Option<String> {
    let mut markup = String::with_capacity(template.len());
    sanitize_into(template, &Uses::new(), &mut markup);
    if markup.is_empty() {
        return None;
    }
    let mut cursor = 0;
    while let Some(offset) = markup[cursor..].find('<') {
        let start = cursor + offset;
        cursor = find_tag_end(&markup, start)?;
        let inner = &markup[start + 1..cursor - 1];
        let inner = inner.strip_prefix('/').unwrap_or(inner);
        let name = tag_name(inner);
        if !matches!(
            name,
            "div"
                | "span"
                | "strong"
                | "em"
                | "p"
                | "b"
                | "i"
                | "small"
                | "section"
                | "article"
                | "header"
                | "footer"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "button"
                | "ul"
                | "ol"
                | "li"
                | "br"
                | "code"
                | "pre"
        ) {
            return None;
        }
        if name == "button"
            && !markup[start..].starts_with("</")
            && !parse_attrs(&inner[name.len()..]).iter().any(|attr| {
                attr.name_eq("type")
                    && attr
                        .value
                        .is_some_and(|(v, _)| v.eq_ignore_ascii_case("button"))
            })
        {
            return None;
        }
    }
    (!template.contains("<slot") && !template.contains("<template")).then_some(markup)
}

pub(crate) fn has_pp_prefix(bytes: &[u8]) -> bool {
    let mut i = 0;
    while let Some(pos) = memchr::memchr2(b'p', b'P', &bytes[i..]) {
        let at = i + pos;
        if at + 2 < bytes.len()
            && (bytes[at + 1] == b'p' || bytes[at + 1] == b'P')
            && bytes[at + 2] == b'-'
        {
            return true;
        }
        i = at + 1;
    }
    false
}

/// Until mount the custom element itself wraps the children. Give it the
/// same server-computed class as a div directly wrapping the default slot.
/// Only forward a compiler-generated string prop, retaining its original
/// quoting and escaping. Never evaluate expressions or forward arbitrary
/// attributes (in particular styles or handlers).
fn project_wrapper_class(template: &str, attrs: &mut Vec<ParsedAttr<'_>>) {
    if !template.starts_with("<div ") {
        return;
    }
    let Some(end) = find_tag_end(template, 0) else {
        return;
    };
    if !template[end..].starts_with("<slot></slot>") {
        return;
    }
    let root = parse_attrs(&template[4..end - 1]);
    let Some((class, _)) = root
        .iter()
        .find(|a| a.name_eq("class"))
        .and_then(|a| a.value)
    else {
        return;
    };
    let Some(index) = class
        .strip_prefix("{pp.props.rahtiValue")
        .and_then(|s| s.strip_suffix('}'))
    else {
        return;
    };
    if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
        return;
    }
    let Some(prop) = attrs.iter().position(|a| {
        a.name.strip_prefix("rahti-value") == Some(index)
            && matches!(a.value, Some((value, Some(_))) if !contains_binding(value))
    }) else {
        return;
    };
    attrs[prop].name = "class";
    if let Some(old) = attrs
        .iter()
        .enumerate()
        .position(|(i, a)| i != prop && a.name_eq("class"))
    {
        attrs.remove(old);
    }
}

struct ParsedAttr<'a> {
    name: &'a str,
    value: Option<(&'a str, Option<char>)>,
}

impl<'a> ParsedAttr<'a> {
    fn name_eq(&self, target: &str) -> bool {
        self.name.eq_ignore_ascii_case(target)
    }
}

fn write_sanitized_attr(attr: &ParsedAttr<'_>, is_custom_component: bool, out: &mut String) {
    // Drop PulsePoint-internal attributes (`pp-on*`, `pp-ref`, `pp-data`, etc.)
    // and element spread markers (`{...rest}`).
    if starts_with_ascii_ci(attr.name, "pp-") || attr.name.starts_with('{') {
        return;
    }

    // On `<x-…>` custom component tags, drop `key` and any `{…}` prop.
    if is_custom_component {
        if attr.name.eq_ignore_ascii_case("key") {
            return;
        }
        if let Some((val, _)) = attr.value
            && contains_binding(val)
        {
            return;
        }
    }

    let Some((val, quote)) = attr.value else {
        out.push(' ');
        out.push_str(attr.name);
        return;
    };

    if !contains_binding(val) {
        out.push(' ');
        out.push_str(attr.name);
        out.push('=');
        let q = quote.unwrap_or('"');
        out.push(q);
        out.push_str(val);
        out.push(q);
        return;
    }

    // Attribute value contains a `{…}` client binding.
    // Keep `hidden` as a bare boolean attribute so conditional panels/modals
    // (`hidden={!open}`) do not flash visible before JS mounts.
    if attr.name.eq_ignore_ascii_case("hidden") {
        out.push_str(" hidden");
        return;
    }

    if is_omit_when_bound(attr.name) {
        return;
    }

    // Preserve static tokens in `class="card {active}"` so SSR stays styled.
    if attr.name.eq_ignore_ascii_case("class") {
        let stripped = strip_bindings(val);
        let collapsed: Vec<&str> = stripped.split_whitespace().collect();
        if !collapsed.is_empty() {
            out.push_str(" class=\"");
            out.push_str(&collapsed.join(" "));
            out.push('"');
        }
        return;
    }

    // For other attributes (e.g. `title="Hi {name}"`), strip bindings; if
    // nothing static remains, omit the attribute.
    let stripped = strip_bindings(val);
    if !stripped.trim().is_empty() {
        out.push(' ');
        out.push_str(attr.name);
        out.push('=');
        let q = quote.unwrap_or('"');
        out.push(q);
        out.push_str(&stripped);
        out.push(q);
    }
}

fn contains_binding(text: &str) -> bool {
    text.as_bytes().contains(&b'{')
}

fn strip_bindings(text: &str) -> String {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        if bytes[i] == b'{'
            && let Some(end) = find_binding_end(text, i)
        {
            i = end;
            continue;
        }
        let start = i;
        i += 1;
        while i < len && bytes[i] != b'{' {
            i += 1;
        }
        out.push_str(&text[start..i]);
    }
    out
}

/// Find the byte index just past the matching `}` of a `{…}` binding starting
/// at `start`, respecting nested braces and JS string literals.
fn find_binding_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if start >= len || bytes[start] != b'{' {
        return None;
    }
    let mut depth: usize = 0;
    let mut i = start;
    let mut quote: Option<u8> = None;
    let mut escaped = false;

    while i < len {
        let b = bytes[i];
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' | b'`' => quote = Some(b),
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Find the byte index just past the `>` closing the tag starting at `start`,
/// respecting quoted attribute values.
fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < len {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn tag_name(inner: &str) -> &str {
    let trimmed = inner.trim_start();
    let end = trimmed
        .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .unwrap_or(trimmed.len());
    &trimmed[..end]
}

fn parse_attrs(src: &str) -> Vec<ParsedAttr<'_>> {
    let mut attrs = Vec::new();
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        // Handle `{...spread}` written directly inside an open tag.
        if bytes[i] == b'{' {
            let end = find_binding_end(src, i).unwrap_or(len);
            attrs.push(ParsedAttr {
                name: &src[i..end],
                value: None,
            });
            i = end;
            continue;
        }

        let name_start = i;
        while i < len
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = &src[name_start..i];

        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }

        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let val_start = i;
                while i < len && bytes[i] != q {
                    i += 1;
                }
                let val = &src[val_start..i];
                if i < len {
                    i += 1;
                }
                attrs.push(ParsedAttr {
                    name,
                    value: Some((val, Some(q as char))),
                });
            } else {
                let val_start = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                attrs.push(ParsedAttr {
                    name,
                    value: Some((&src[val_start..i], None)),
                });
            }
        } else {
            attrs.push(ParsedAttr { name, value: None });
        }
    }

    attrs
}

/// Find the byte index just past `</tag>` (ASCII case-insensitive), starting
/// search at `from`.
fn find_raw_close(html: &str, from: usize, tag: &str) -> Option<usize> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let tag_len = tag.len();
    let mut i = from;
    while i + 2 + tag_len < len {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && html[i + 2..i + 2 + tag_len].eq_ignore_ascii_case(tag)
        {
            let after = i + 2 + tag_len;
            if after < len
                && (bytes[after] == b'>' || bytes[after].is_ascii_whitespace())
                && let Some(gt) = html[after..].find('>')
            {
                return Some(after + gt + 1);
            }
        }
        i += 1;
    }
    None
}

/// Skip a `<template>` body starting right after its opening `>`, balancing
/// nested `<template>` / `</template>` tags.
fn skip_nested_template(html: &str, from: usize) -> usize {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = from;
    let mut depth: usize = 1;

    while i < len && depth > 0 {
        if bytes[i] == b'<' {
            if html[i..].starts_with("<!--") {
                if let Some(end) = html[i + 4..].find("-->") {
                    i += 4 + end + 3;
                    continue;
                }
                return len;
            }
            if i + 10 <= len
                && bytes[i + 1] == b'/'
                && html[i + 2..i + 10].eq_ignore_ascii_case("template")
            {
                let after = i + 10;
                if after < len
                    && (bytes[after] == b'>' || bytes[after].is_ascii_whitespace())
                    && let Some(end) = find_tag_end(html, i)
                {
                    depth -= 1;
                    i = end;
                    continue;
                }
            } else if i + 9 <= len && html[i + 1..i + 9].eq_ignore_ascii_case("template") {
                let after = i + 9;
                if after < len
                    && (bytes[after] == b'>'
                        || bytes[after] == b'/'
                        || bytes[after].is_ascii_whitespace())
                    && let Some(end) = find_tag_end(html, i)
                {
                    depth += 1;
                    i = end;
                    continue;
                }
            }
        }
        i += 1;
    }
    i
}
