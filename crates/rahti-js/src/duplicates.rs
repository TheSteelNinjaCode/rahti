//! The functions a script declares, in a form two scripts can be compared by.
//!
//! A function copied from one page's script into another's is the same text
//! once comments and spacing are set aside. This reads a script's top-level
//! functions — `function name(…) { … }`, and a `const name =` given an arrow
//! or a function expression — and hands back each one's parameters and body
//! in that form, so the build can say when two scripts hold the same one.

use oxc_allocator::Allocator;
use oxc_ast::ast::{ArrowFunctionBody, Expression, Statement};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};

/// One function a script declares at its top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    pub name: String,
    /// Where the declaration starts in the script, in bytes.
    pub offset: usize,
    /// Its parameters and body without comments or whitespace. Two functions
    /// with the same shape do the same thing, whatever they are called.
    pub shape: String,
    /// How long the body is in that form, braces included.
    pub size: usize,
    /// How many statements the body holds; an arrow's expression is one.
    pub statements: usize,
    /// The body only passes values on: every statement is one call of a
    /// named function with names and literals for arguments, as in
    /// `setSelected(next); announce(next);`. Such a function is wiring
    /// between a block's own state and its own functions. Two components
    /// arrive at the same one without either having copied the other, and
    /// there is nothing in it to move anywhere.
    pub relay: bool,
}

/// Whether a body, without comments or whitespace, is a relay; see
/// [`Declared::relay`].
fn is_relay(body: &str) -> bool {
    let inner = body
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .unwrap_or(body);
    let name = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut calls = 0;
    for statement in inner.split(';').filter(|statement| !statement.is_empty()) {
        let Some((callee, rest)) = statement.split_once('(') else {
            return false;
        };
        let Some(arguments) = rest.strip_suffix(')') else {
            return false;
        };
        let plain = |c: char| name(c) || matches!(c, ',' | '.' | '"' | '\'' | '-');
        if callee.is_empty() || !callee.chars().all(name) || !arguments.chars().all(plain) {
            return false;
        }
        calls += 1;
    }
    calls > 0
}

/// The top-level functions of a script body. A body that does not parse has
/// none: `html!` reports it.
pub fn declared_functions(source: &str) -> Vec<Declared> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let comments: Vec<Span> = parsed
        .program
        .comments
        .iter()
        .map(|comment| comment.span)
        .collect();
    let bare = |span: Span| -> String {
        let mut out = String::new();
        let mut at = span.start;
        for comment in comments
            .iter()
            .filter(|comment| comment.start >= span.start && comment.end <= span.end)
        {
            out.push_str(&source[at as usize..comment.start as usize]);
            at = comment.end;
        }
        out.push_str(&source[at as usize..span.end as usize]);
        out.retain(|c| !c.is_whitespace());
        out
    };
    let mut found = Vec::new();
    let mut declare = |name: &str, at: Span, params: Span, body: Span, statements: usize| {
        found.push(Declared {
            name: name.to_string(),
            offset: at.start as usize,
            shape: bare(Span::new(params.start, body.end)),
            size: bare(body).len(),
            statements,
            relay: is_relay(&bare(body)),
        });
    };
    for statement in &parsed.program.body {
        match statement {
            Statement::FunctionDeclaration(function) => {
                if let (Some(id), Some(body)) = (&function.id, &function.body) {
                    declare(
                        &id.name,
                        function.span,
                        function.params.span,
                        body.span,
                        body.statements.len(),
                    );
                }
            }
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    let names = declarator.id.get_binding_identifiers();
                    let [name] = names.as_slice() else {
                        continue;
                    };
                    match &declarator.init {
                        Some(Expression::ArrowFunctionExpression(arrow)) => {
                            let (body, statements) = match &arrow.body {
                                ArrowFunctionBody::FunctionBody(body) => {
                                    (body.span, body.statements.len())
                                }
                                value => (value.span(), 1),
                            };
                            declare(
                                &name.name,
                                declaration.span,
                                arrow.params.span,
                                body,
                                statements,
                            );
                        }
                        Some(Expression::FunctionExpression(function)) => {
                            if let Some(body) = &function.body {
                                declare(
                                    &name.name,
                                    declaration.span,
                                    function.params.span,
                                    body.span,
                                    body.statements.len(),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
#[path = "tests/duplicates.rs"]
mod tests;
