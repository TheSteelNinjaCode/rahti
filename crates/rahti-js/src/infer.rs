//! What the script type-check can type without being told.
//!
//! Two places in a script have a type the template already states, and an
//! author who has to repeat it writes a cast:
//!
//! ```text
//! <form onsubmit={add(event)}>          // the event of a form's submit
//!
//! async function add(event) {           // … so this `event` is that event
//!     try {
//!         await pp.rpc("save", { … });
//!     } catch (failure) {               // … and this is what `pp.rpc` throws
//!         setError(failure.message);
//!     }
//! }
//! ```
//!
//! This module finds those places: the parameters of a script's own
//! functions that carry no type, the calls a handler makes with its event,
//! and the `catch` of a `try` that calls `pp.rpc`. The build writes the
//! types; nothing here changes what the browser runs.

use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, Expression, FormalParameters, Statement, TryStatement,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

/// A parameter of a function the script declares at its top level, written
/// with no type: no `@param` for it in a JSDoc above the function, no
/// `@type` on the function, and no inline `/** @type {…} */` before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// The function, as a handler calls it.
    pub function: String,
    /// Its place in the parameter list, from 0.
    pub index: usize,
    pub name: String,
    /// Where the parameter's name starts in the source, in bytes.
    pub at: usize,
}

/// The `catch (name) {` of a `try` whose block calls `pp.rpc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caught {
    pub name: String,
    /// The name, in bytes of the source.
    pub param: Range<usize>,
    /// Just past the `{` that opens the catch block.
    pub body: usize,
}

/// The untyped places of one script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shape {
    pub params: Vec<Param>,
    pub caught: Vec<Caught>,
}

const PREFIX: &str = "async function __pp_script(pp, __pp_server) {\n";

/// The untyped places of a script. `source` is its JavaScript, with each
/// server value already replaced by an expression. Nothing, for a script
/// that does not parse: compiling it reports that.
pub fn script_shape(source: &str) -> Shape {
    let wrapped = format!("{PREFIX}{source}\n}}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Shape::default();
    }
    let [Statement::FunctionDeclaration(script)] = parsed.program.body.as_slice() else {
        return Shape::default();
    };
    let Some(body) = &script.body else {
        return Shape::default();
    };

    let mut shape = Shape::default();
    let mut take = |name: &str, start: u32, params: &FormalParameters<'_>| {
        let start = start as usize;
        // The whole function is typed: `/** @type {(e: Event) => void} */`.
        // A `@typedef` above it declares a type and types nothing.
        let above = comment_before(&wrapped, start);
        let typed = |comment: &str| {
            comment
                .split("@type")
                .skip(1)
                .any(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
        };
        if above.is_some_and(typed) {
            return;
        }
        for (index, param) in params.items.iter().enumerate() {
            let BindingPattern::BindingIdentifier(binding) = &param.pattern else {
                continue;
            };
            // A default gives the parameter its type.
            if param.initializer.is_some() {
                continue;
            }
            let at = binding.span.start as usize;
            let named = above.is_some_and(|comment| names_param(comment, &binding.name));
            let inline = wrapped[..at].trim_end().ends_with("*/");
            if !named && !inline {
                shape.params.push(Param {
                    function: name.to_string(),
                    index,
                    name: binding.name.to_string(),
                    at: at - PREFIX.len(),
                });
            }
        }
    };
    for statement in &body.statements {
        match statement {
            Statement::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    take(&id.name, function.span.start, &function.params);
                }
            }
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    let (BindingPattern::BindingIdentifier(binding), Some(init)) =
                        (&declarator.id, &declarator.init)
                    else {
                        continue;
                    };
                    // A JSDoc above `const save = …` is above the statement.
                    let start = declaration.span.start;
                    match init.without_parentheses() {
                        Expression::ArrowFunctionExpression(arrow) => {
                            take(&binding.name, start, &arrow.params);
                        }
                        Expression::FunctionExpression(function) => {
                            take(&binding.name, start, &function.params);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    let mut catches = Catches {
        source: &wrapped,
        found: Vec::new(),
    };
    catches.visit_function_body(body);
    shape.caught = catches.found;
    shape
}

/// The `/** … */` that ends just before `at`, with only whitespace between.
fn comment_before(source: &str, at: usize) -> Option<&str> {
    let before = source[..at].trim_end();
    if !before.ends_with("*/") {
        return None;
    }
    let open = before.rfind("/**")?;
    Some(&before[open..])
}

/// Whether a JSDoc carries an `@param` for `name`.
fn names_param(comment: &str, name: &str) -> bool {
    comment.split("@param").skip(1).any(|rest| {
        // `{Type} name`, `{Type} [name]`, `{Type} [name=1]`, or `name` alone.
        let rest = rest.trim_start();
        let rest = if rest.starts_with('{') {
            let mut depth = 0usize;
            let mut end = rest.len();
            for (index, c) in rest.char_indices() {
                match c {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = index + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            &rest[end..]
        } else {
            rest
        };
        let word: String = rest
            .trim_start()
            .trim_start_matches('[')
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
            .collect();
        word == name
    })
}

struct Catches<'s> {
    source: &'s str,
    found: Vec<Caught>,
}

impl<'a> Visit<'a> for Catches<'_> {
    fn visit_try_statement(&mut self, statement: &TryStatement<'a>) {
        walk::walk_try_statement(self, statement);
        let Some(handler) = &statement.handler else {
            return;
        };
        let Some(param) = &handler.param else {
            return;
        };
        let BindingPattern::BindingIdentifier(binding) = &param.pattern else {
            return;
        };
        let tried =
            &self.source[statement.block.span.start as usize..statement.block.span.end as usize];
        if !tried.contains("pp.rpc(") {
            return;
        }
        // Already typed by its author: `catch (/** @type {any} */ error)`.
        let before = self.source[..binding.span.start as usize].trim_end();
        if before.ends_with("*/") {
            return;
        }
        self.found.push(Caught {
            name: binding.name.to_string(),
            param: binding.span.start as usize - PREFIX.len()
                ..binding.span.end as usize - PREFIX.len(),
            body: handler.body.span.start as usize + 1 - PREFIX.len(),
        });
    }
}

/// The calls a handler makes that hand its event on: for
/// `add(event)`, `("add", 0)`; for `move(id, event)`, `("move", 1)`.
///
/// `event_names` are the names the handler knows its event by. Only a call
/// to a plain name with the bare event as an argument counts.
pub fn event_calls(handler: &str, event_names: &[&str]) -> Vec<(String, usize)> {
    let wrapped = format!("async function __pp_handler() {{\n{handler}\n}}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let mut calls = Calls {
        event_names,
        found: Vec::new(),
    };
    calls.visit_program(&parsed.program);
    calls.found
}

struct Calls<'n> {
    event_names: &'n [&'n str],
    found: Vec<(String, usize)>,
}

impl<'a> Visit<'a> for Calls<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        walk::walk_call_expression(self, call);
        let Expression::Identifier(callee) = call.callee.without_parentheses() else {
            return;
        };
        for (index, argument) in call.arguments.iter().enumerate() {
            if let Argument::Identifier(identifier) = argument
                && self.event_names.contains(&identifier.name.as_str())
            {
                self.found.push((callee.name.to_string(), index));
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/infer.rs"]
mod tests;
