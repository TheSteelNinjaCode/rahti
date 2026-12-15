//! The names a piece of client code reads without declaring them.
//!
//! A binding, a handler and a script all read names they do not declare: a
//! binding reads the block's state, a handler calls the script's functions,
//! and a script calls `fetch`. The runtime looks each one up when the code
//! runs, so a misspelled one is `undefined` or a `ReferenceError` on the
//! page. This module finds them, with where each is first written; `html!`
//! decides which of them nothing can supply.
//!
//! ```text
//! domains.length > 0            // reads `domains`
//! setOpen(!open)                // reads `setOpen` and `open`
//! typeof Chart !== "undefined"  // reads nothing: `typeof` asks, it does not read
//! window.Chart                  // reads `window`
//! ```

use std::collections::HashSet;
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, IdentifierReference, UnaryExpression};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_semantic::{Scoping, SemanticBuilder};
use oxc_span::{SourceType, Span};
use oxc_syntax::operator::UnaryOperator;

use crate::Code;

/// Each name `source` reads without declaring, once, in source order, with
/// where it is first written. Nothing, for code that does not parse:
/// compiling it reports that.
///
/// A script is read as the runtime runs it, inside a function that is handed
/// `pp`, so `pp` is not among a script's names; it is among a binding's.
pub fn free_names(code: Code, source: &str) -> Vec<(String, Range<usize>)> {
    let (prefix, suffix) = wrapping(code, source);
    let wrapped = format!("{prefix}{source}{suffix}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let built = SemanticBuilder::new().build(&parsed.program);
    let mut reader = Reader {
        scoping: built.semantic.scoping(),
        offset: prefix.len(),
        limit: source.len(),
        asked: HashSet::new(),
        seen: HashSet::new(),
        found: Vec::new(),
        every: false,
    };
    reader.visit_program(&parsed.program);
    reader.found
}

/// One read of a name `source` does not declare: where it is written, and
/// the member path read under it, `project.owner.name` as `["owner", "name"]`.
/// A method called on it is not part of the path (`name.trim()` reads
/// `name`), and the path stops at a computed member (`rows[0]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameRead {
    pub name: String,
    pub span: Range<usize>,
    pub path: Vec<String>,
    /// The name itself is called: `t("x")`.
    pub called: bool,
}

/// Every read of a name `source` does not declare, in source order, each
/// with its member path. Nothing, for code that does not parse.
pub fn name_reads(code: Code, source: &str) -> Vec<NameRead> {
    let (prefix, suffix) = wrapping(code, source);
    let wrapped = format!("{prefix}{source}{suffix}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let built = SemanticBuilder::new().build(&parsed.program);
    let mut reader = Reader {
        scoping: built.semantic.scoping(),
        offset: prefix.len(),
        limit: source.len(),
        asked: HashSet::new(),
        seen: HashSet::new(),
        found: Vec::new(),
        every: true,
    };
    reader.visit_program(&parsed.program);
    reader
        .found
        .into_iter()
        .map(|(name, span)| {
            let path = member_path(source, span.end);
            let after = source[span.end..].trim_start();
            NameRead {
                called: path.is_empty() && (after.starts_with('(') || after.starts_with("?.(")),
                path,
                name,
                span,
            }
        })
        .collect()
}

/// One read of `pp.props` in client code: where `pp.props` itself is
/// written, for the compiler to point it elsewhere, and the member path
/// read under it, `pp.props.user.name` as `["user", "name"]`. An empty path
/// reads the whole bag: `const { rows } = pp.props`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropsRead {
    pub span: Range<usize>,
    pub path: Vec<String>,
}

/// Every read of `pp.props` in `source`, in source order. A script's `pp` is
/// the runtime's own here, so it is read as the bindings read theirs.
/// Nothing, for code that does not parse.
pub fn props_reads(code: Code, source: &str) -> Vec<PropsRead> {
    let (prefix, suffix) = match code {
        Code::Script => ("function __pp_script(__pp_server) {\n", "\n}"),
        _ => wrapping(code, source),
    };
    let wrapped = format!("{prefix}{source}{suffix}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let built = SemanticBuilder::new().build(&parsed.program);
    let mut reader = Reader {
        scoping: built.semantic.scoping(),
        offset: prefix.len(),
        limit: source.len(),
        asked: HashSet::new(),
        seen: HashSet::new(),
        found: Vec::new(),
        every: true,
    };
    reader.visit_program(&parsed.program);
    reader
        .found
        .into_iter()
        .filter(|(name, _)| name == "pp")
        .filter_map(|(_, span)| {
            let end = props_member_end(source, span.end)?;
            let mut path = member_path(source, span.end);
            if path.first().map(String::as_str) == Some("props") {
                path.remove(0);
            } else {
                path.clear();
            }
            Some(PropsRead {
                span: span.start..end,
                path,
            })
        })
        .collect()
}

/// Where `.props` written right after `at` ends, when it is written there.
fn props_member_end(source: &str, at: usize) -> Option<usize> {
    let trimmed = source[at..].trim_start();
    let after_dot = trimmed.strip_prefix("?.").or_else(|| {
        trimmed
            .strip_prefix('.')
            .filter(|rest| !rest.starts_with('.'))
    })?;
    let tail = after_dot.trim_start().strip_prefix("props")?;
    if tail.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
        return None;
    }
    Some(source.len() - tail.len())
}

/// The `.key` and `?.key` members read after `at`, without a method called
/// on the last.
fn member_path(source: &str, at: usize) -> Vec<String> {
    let bytes = source.as_bytes();
    let skip = |mut at: usize| {
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        at
    };
    let mut path = Vec::new();
    let mut at = at;
    loop {
        let mut next = skip(at);
        if source[next..].starts_with("?.") {
            next += 2;
        } else if source[next..].starts_with('.') && !source[next..].starts_with("...") {
            next += 1;
        } else {
            break;
        }
        next = skip(next);
        let start = next;
        while next < bytes.len()
            && (bytes[next].is_ascii_alphanumeric() || bytes[next] == b'_' || bytes[next] == b'$')
        {
            next += 1;
        }
        if next == start || bytes[start].is_ascii_digit() {
            break;
        }
        path.push(source[start..next].to_string());
        at = next;
    }
    let after = &source[skip(at)..];
    if after.starts_with('(') || after.starts_with("?.(") || after.starts_with('`') {
        path.pop();
    }
    path
}

/// What a piece of code is wrapped in to be read the way the runtime runs it.
fn wrapping(code: Code, source: &str) -> (&'static str, &'static str) {
    match code {
        Code::Script => ("function __pp_script(pp, __pp_server) {\n", "\n}"),
        Code::Expression => ("(", "\n);"),
        Code::Handler if crate::is_expression(source) => ("(", "\n);"),
        Code::Handler => ("function __pp_handler() {\n", "\n}"),
    }
}

struct Reader<'s> {
    scoping: &'s Scoping,
    offset: usize,
    limit: usize,
    /// The operand of each `typeof name`.
    asked: HashSet<Span>,
    seen: HashSet<String>,
    found: Vec<(String, Range<usize>)>,
    /// Every read, not only each name's first.
    every: bool,
}

impl<'a> Visit<'a> for Reader<'_> {
    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Typeof
            && let Expression::Identifier(identifier) = unary.argument.without_parentheses()
        {
            self.asked.insert(identifier.span);
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        let declared = identifier
            .reference_id
            .get()
            .and_then(|reference| self.scoping.get_reference(reference).symbol_id())
            .is_some();
        if declared || self.asked.contains(&identifier.span) {
            return;
        }
        if !self.seen.insert(identifier.name.to_string()) && !self.every {
            return;
        }
        let at = |position: u32| {
            (position as usize)
                .saturating_sub(self.offset)
                .min(self.limit)
        };
        self.found.push((
            identifier.name.to_string(),
            at(identifier.span.start)..at(identifier.span.end),
        ));
    }
}

/// Is this a name every browser page can read: part of the language, or of
/// the window a page runs in?
///
/// A name that starts with a capital is taken to be one — browsers keep
/// adding interfaces (`GPUBufferUsage`, `OffscreenCanvas`), a vendored
/// library publishes its own (`Chart`), and state, setters and functions are
/// written in camelCase. The rest of the window is a closed list.
pub fn is_global(name: &str) -> bool {
    name.starts_with(|first: char| first.is_ascii_uppercase()) || WINDOW.contains(&name)
}

/// The window's own lower-case names, and the language's.
const WINDOW: &[&str] = &[
    // The language.
    "arguments",
    "decodeURI",
    "decodeURIComponent",
    "encodeURI",
    "encodeURIComponent",
    "escape",
    "eval",
    "globalThis",
    "isFinite",
    "isNaN",
    "parseFloat",
    "parseInt",
    "undefined",
    "unescape",
    // The window and what hangs off it.
    "addEventListener",
    "alert",
    "atob",
    "btoa",
    "caches",
    "cancelAnimationFrame",
    "cancelIdleCallback",
    "clearInterval",
    "clearTimeout",
    "confirm",
    "console",
    "cookieStore",
    "createImageBitmap",
    "crossOriginIsolated",
    "crypto",
    "customElements",
    "devicePixelRatio",
    "dispatchEvent",
    "document",
    "fetch",
    "getComputedStyle",
    "getSelection",
    "history",
    "indexedDB",
    "innerHeight",
    "innerWidth",
    "isSecureContext",
    "localStorage",
    "location",
    "matchMedia",
    "navigation",
    "navigator",
    "outerHeight",
    "outerWidth",
    "pageXOffset",
    "pageYOffset",
    "performance",
    "postMessage",
    "prompt",
    "queueMicrotask",
    "removeEventListener",
    "reportError",
    "requestAnimationFrame",
    "requestIdleCallback",
    "scheduler",
    "screen",
    "screenLeft",
    "screenTop",
    "screenX",
    "screenY",
    "scrollBy",
    "scrollTo",
    "scrollX",
    "scrollY",
    "sessionStorage",
    "setInterval",
    "setTimeout",
    "speechSynthesis",
    "structuredClone",
    "trustedTypes",
    "visualViewport",
    "window",
];

#[cfg(test)]
#[path = "tests/names.rs"]
mod tests;
