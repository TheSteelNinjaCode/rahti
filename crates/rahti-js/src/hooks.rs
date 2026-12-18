//! The names client code reads off `pp`.
//!
//! A script's `pp` holds thirteen hooks and four utilities, and nothing else: a
//! name off that list is `undefined` in the browser, and is refused where it
//! is written with what `pp` offers for the same work.

use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, StaticMemberExpression};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::Code;

/// The hooks a script calls off `pp`.
pub const HOOKS: [&str; 13] = [
    "state",
    "memo",
    "effect",
    "layoutEffect",
    "ref",
    "imperativeHandle",
    "context",
    "errorBoundary",
    "pathname",
    "searchParams",
    "params",
    "id",
    "props",
];

/// The utilities beside them.
pub const UTILITIES: [&str; 4] = ["createContext", "redirect", "rpc", "socket"];

/// What `pp` offers for the work of a React hook, by that hook's name.
const OFFERS: [(&str, &str); 8] = [
    (
        "callback",
        "a plain function: a callback prop is already one stable function",
    ),
    (
        "event",
        "pp.effect with dependencies, which subscribes again when what it reads changes",
    ),
    ("reducer", "pp.state with a function"),
    ("transition", "pp.state for a pending flag"),
    ("deferredValue", "the value itself"),
    ("optimistic", "pp.state"),
    (
        "syncExternalStore",
        "pp.effect to subscribe and pp.state to keep the snapshot",
    ),
    (
        "portal",
        "a native <dialog> (showModal) or popover, which the top layer shows with no node moved",
    ),
];

/// Is `name` one a script reads off `pp`?
pub fn is_known(name: &str) -> bool {
    HOOKS.contains(&name) || UTILITIES.contains(&name)
}

/// The refusal for `pp.name`, which is not on the list. `line` is
/// `" (line 12)"` where a span cannot point inside the code, else empty.
pub fn refusal(name: &str, line: &str) -> String {
    let mut known: Vec<&str> = HOOKS.iter().chain(&UTILITIES).copied().collect();
    known.sort_unstable();
    let known = known
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let write = match OFFERS.iter().find(|(known, _)| *known == name) {
        Some((_, offer)) => format!("Write {offer}."),
        None => "A web API is used directly: `fetch`, `setTimeout`, `document`.".to_string(),
    };
    format!(
        "rahti[RAHTI_UNKNOWN_HOOK]: `pp` holds {known}; `pp.{name}`{line} is none of them.\n  {write} \
         See docs/conventions/pulsepoint-hooks.md."
    )
}

/// Each `pp.name` in `source` whose name is not on the list, with where the
/// name is written. Nothing, for code that does not parse: compiling it
/// reports that.
pub fn unknown_hooks(code: Code, source: &str) -> Vec<(String, Range<usize>)> {
    if !source.contains("pp") {
        return Vec::new();
    }
    let (prefix, suffix) = match code {
        Code::Script => ("async function __pp_script(pp, __pp_server) {\n", "\n}"),
        Code::Expression => ("(", "\n);"),
        Code::Handler if crate::is_expression(source) => ("(", "\n);"),
        Code::Handler => ("async function __pp_handler() {\n", "\n}"),
    };
    let wrapped = format!("{prefix}{source}{suffix}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let mut finder = Finder {
        offset: prefix.len(),
        limit: source.len(),
        found: Vec::new(),
    };
    finder.visit_program(&parsed.program);
    finder.found
}

struct Finder {
    offset: usize,
    limit: usize,
    found: Vec<(String, Range<usize>)>,
}

impl<'a> Visit<'a> for Finder {
    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if let Expression::Identifier(object) = &member.object
            && object.name == "pp"
            && !is_known(&member.property.name)
        {
            let at = |position: u32| {
                (position as usize)
                    .saturating_sub(self.offset)
                    .min(self.limit)
            };
            self.found.push((
                member.property.name.to_string(),
                at(member.property.span.start)..at(member.property.span.end),
            ));
        }
        walk::walk_static_member_expression(self, member);
    }
}
