//! Compiles the client code a Rahti template carries, ahead of time.
//!
//! The browser runtime never turns page text into code: it runs only what the
//! page's client registry holds, which is why a Rahti page needs no
//! `'unsafe-eval'` and why markup injected into a page stays text. `html!`
//! calls this crate for every piece of client code it sees — a `{binding}`, an
//! inline handler, a component `<script>` — and registers the function this
//! crate returns under the exact source text the runtime will read back off
//! the page.
//!
//! Every function here parses its input with a real JavaScript parser, so a
//! binding that is not JavaScript is a compile error on the template rather
//! than a broken page.
//!
//! The functions follow the runtime's registry contract:
//!
//! - an expression is `(scope) => value`;
//! - a handler is `function (scope, event)`, called with the element as
//!   `this`; an expression's function value is then called with the event;
//! - a component script is `function (pp, __pp_server)`, returning `pp` and
//!   the script's top-level bindings, where `__pp_server[i]` is the value of
//!   the script's `i`-th `@{…}`.
//!
//! [`rpc_calls`] reads the `pp.rpc` calls a piece of code makes, which `html!`
//! checks against the `#[rpc]` each one names.
//!
//! An identifier the code does not declare is read from the scope when the
//! scope has it and from the global object otherwise, as a `with` statement
//! would — `__pp_read`, defined once by the registry module, does that.

use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, Program, Statement};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;

pub mod authoring;
mod derive;
mod duplicates;
pub mod explain;
mod helpers;
pub mod hooks;
mod identifier;
mod infer;
mod names;
mod props;
mod reads;
mod rpc;
pub mod scope;
mod state;
pub mod template;

pub use derive::{Binding, Derived, derive};
pub use duplicates::{Declared, declared_functions};
pub use identifier::is_valid_js_identifier;

/// Where byte `at` of code written as one string literal sits in its file,
/// for a refusal to name: ` (at src/app/page.rs:31:30)`, its line and
/// column counted from one. A span cannot point inside a literal on stable
/// Rust, so the words do. `literal` is the literal's span, `source` the code
/// between its quotes. With no file, ` (line 31)`; with no text for the
/// literal, the line alone.
pub fn place_in_literal(
    file: Option<&str>,
    literal: proc_macro2::Span,
    source: &str,
    at: usize,
) -> String {
    let before = source.get(..at).unwrap_or_default();
    let start = literal.start();
    let line = start.line + before.matches('\n').count();
    let column = match before.rfind('\n') {
        Some(newline) => Some(before[newline + 1..].chars().count() + 1),
        // On the literal's first line, after `r##"`.
        None => literal.source_text().and_then(|text| {
            let quote = text.find('"')?;
            Some(start.column + text[..=quote].chars().count() + before.chars().count() + 1)
        }),
    };
    match (file, column) {
        (Some(file), Some(column)) => format!(" (at {file}:{line}:{column})"),
        (Some(file), None) => format!(" (at {file}:{line})"),
        (None, _) => format!(" (line {line})"),
    }
}
pub use infer::{Caught, Param, Shape, event_calls, script_shape};
pub use names::{free_names, is_global};
pub use props::{
    BindingParam, PropReads, binding_param, called_name, functions_returning_nothing,
    observes_only_props, prop_reads, props_typedef_at, typescript_props,
};
pub use reads::{Read, Step, rpc_reads};
pub use rpc::{Code, Key, Literal, Payload, RpcCall, RpcName, rpc_calls};
pub use state::{NameUse, Origin, State, StateUses, Use, state_uses};

/// Why a piece of client code could not be compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    /// The byte in the code the parser points at, when it points at one.
    pub at: Option<usize>,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// Names a handler reads as its event, unless the scope defines them.
const EVENT_ALIASES: [(&str, &str); 5] = [
    ("e", "event"),
    ("$event", "event"),
    ("target", "event?.target"),
    ("currentTarget", "event?.currentTarget"),
    ("el", "event?.currentTarget"),
];

/// Names strict code cannot declare, or that are never a scope's to supply.
const UNDECLARABLE: [&str; 4] = ["arguments", "eval", "undefined", "globalThis"];

/// The registry function for a `{binding}` whose text is `source`.
pub fn expression(source: &str) -> Result<String, Error> {
    let free = expression_free_names(source)?;
    Ok(format!(
        "(__pp_scope) => {{{} return (\n{source}\n); }}",
        declare_from_scope(&free)
    ))
}

/// The registry function for an inline handler whose text is `source`: an
/// expression, or a statement body.
pub fn handler(source: &str) -> Result<String, Error> {
    let (free, is_expression) = match expression_free_names(source) {
        Ok(free) => (free, true),
        Err(expression_error) => match statements_free_names(source) {
            Ok(free) => (free, false),
            // Report the expression's error: a handler is usually one.
            Err(_) => return Err(expression_error),
        },
    };

    let mut prelude = String::from(" const event = __pp_event;");
    let mut rest = Vec::new();
    for name in free {
        if name == "event" {
            continue;
        }
        match EVENT_ALIASES.iter().find(|(alias, _)| *alias == name) {
            Some((alias, value)) => prelude.push_str(&format!(
                " let {alias} = {key} in __pp_scope ? __pp_scope[{key}] : {value};",
                key = js_string(alias),
            )),
            None => rest.push(name),
        }
    }
    prelude.push_str(&declare_from_scope(&rest));

    let body = if is_expression {
        format!("return (\n{source}\n);")
    } else {
        format!("{{\n{source}\n}}")
    };
    Ok(format!(
        "function (__pp_scope, __pp_event) {{{prelude} {body} }}"
    ))
}

/// A compiled component script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// The registry function.
    pub js: String,
    /// The script's top-level bindings, in source order, without `pp`.
    pub bindings: Vec<String>,
}

/// The registry function for a component script whose body is `source`, in
/// which each server value is already written as `__pp_server[i]`.
pub fn component_script(source: &str) -> Result<Script, Error> {
    if awaits_at_top_level(source) {
        return Err(Error {
            message: TOP_LEVEL_AWAIT.into(),
            at: None,
        });
    }
    const OPENING: &str = "function __pp_script(pp, __pp_server) {\n";
    let wrapped = format!("{OPENING}{source}\n}}");
    let mut bindings = Vec::new();
    analyze(&wrapped, |program| {
        let [Statement::FunctionDeclaration(function)] = program.body.as_slice() else {
            return Err(not_one("a component script", "a script body"));
        };
        if function.span.end as usize != wrapped.len() {
            return Err(not_one("a component script", "a script body"));
        }

        let statements = function
            .body
            .as_ref()
            .map(|body| body.statements.as_slice());
        for statement in statements.unwrap_or_default() {
            match statement {
                Statement::VariableDeclaration(declaration) => {
                    for declarator in &declaration.declarations {
                        for identifier in declarator.id.get_binding_identifiers() {
                            bindings.push(identifier.name.to_string());
                        }
                    }
                }
                Statement::FunctionDeclaration(function) => {
                    if let Some(id) = &function.id {
                        bindings.push(id.name.to_string());
                    }
                }
                Statement::ClassDeclaration(class) => {
                    if let Some(id) = &class.id {
                        bindings.push(id.name.to_string());
                    }
                }
                _ => {}
            }
        }
        Ok(())
    })
    // The parser points into the wrapped text: back into the script's own.
    .map_err(|error| Error {
        at: error
            .at
            .and_then(|at| at.checked_sub(OPENING.len()))
            .filter(|at| *at <= source.len()),
        ..error
    })?;
    bindings.retain(|name| name != "pp");
    bindings.dedup();

    let mut returned = vec!["pp".to_string()];
    returned.extend(bindings.iter().cloned());
    Ok(Script {
        js: format!(
            "function (pp, __pp_server) {{\n{source}\nreturn {{ {} }};\n}}",
            returned.join(", ")
        ),
        bindings,
    })
}

/// What [`component_script`] refuses a script with when it awaits at its top
/// level.
pub const TOP_LEVEL_AWAIT: &str = "a component script runs from top to bottom on every render \
     and cannot wait, so `await` at its top level is not allowed.\n  Put the call in an async \
     function and call that from an effect: `async function load() { setRows(await \
     pp.rpc(\"rows\", {})); }` and `pp.effect(() => { load(); }, []);`";

/// Does this script body `await` outside every function of its own?
///
/// The runtime calls a script as an ordinary function and reads the bindings
/// it returns, so nothing at its top level can wait. The body is such a
/// script when it only parses inside an async function.
pub fn awaits_at_top_level(source: &str) -> bool {
    let parses = |prefix: &str| {
        let wrapped = format!("{prefix} __pp_script(pp, __pp_server) {{\n{source}\n}}");
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
        parsed.diagnostics.errors().next().is_none()
            && matches!(
                parsed.program.body.as_slice(),
                [Statement::FunctionDeclaration(function)]
                    if function.span.end as usize == wrapped.len()
            )
    };
    source.contains("await") && !parses("function") && parses("async function")
}

/// Whether `source` is one JavaScript expression.
pub fn is_expression(source: &str) -> bool {
    expression_free_names(source).is_ok()
}

fn expression_free_names(source: &str) -> Result<Vec<String>, Error> {
    if source.trim().is_empty() {
        return Err(Error {
            message: "an empty binding is not an expression".into(),
            at: None,
        });
    }
    // Wrap inside a non-async function so top-level `await` is rejected at
    // compile time instead of passing `SourceType::mjs()` and breaking the
    // non-async registry function at runtime. The newline keeps a trailing
    // `// comment` from swallowing the paren.
    let prefix = "function __pp_expr() {\nreturn (";
    let wrapped = format!("{prefix}{source}\n);\n}}");
    let open = prefix.len() - 1;
    let close = prefix.len() + source.len() + 2;
    analyze_code(&wrapped, |program| {
        // One statement, whose expression is the parenthesized source itself:
        // `a) + (b` parses too, as a sum, and must not pass as one expression.
        let [Statement::FunctionDeclaration(function)] = program.body.as_slice() else {
            return Err(not_one("a binding", "one JavaScript expression"));
        };
        if function.span.end as usize != wrapped.len() {
            return Err(not_one("a binding", "one JavaScript expression"));
        }
        let Some(body) = &function.body else {
            return Err(not_one("a binding", "one JavaScript expression"));
        };
        let [Statement::ReturnStatement(statement)] = body.statements.as_slice() else {
            return Err(not_one("a binding", "one JavaScript expression"));
        };
        let Some(Expression::ParenthesizedExpression(parenthesized)) = &statement.argument else {
            return Err(not_one("a binding", "one JavaScript expression"));
        };
        if parenthesized.span.start as usize != open || parenthesized.span.end as usize != close {
            return Err(not_one("a binding", "one JavaScript expression"));
        }
        Ok(())
    })
}

fn statements_free_names(source: &str) -> Result<Vec<String>, Error> {
    let wrapped = format!("function __pp_handler() {{\n{source}\n}}");
    analyze_code(&wrapped, |program| match program.body.as_slice() {
        [Statement::FunctionDeclaration(function)]
            if function.span.end as usize == wrapped.len() =>
        {
            Ok(())
        }
        _ => Err(not_one("a handler", "an expression or a statement body")),
    })
}

/// [`analyze`] for a binding or a handler, whose tokens already place every
/// error: the offset into the wrapped text is dropped.
fn analyze_code(
    text: &str,
    check: impl FnOnce(&Program<'_>) -> Result<(), Error>,
) -> Result<Vec<String>, Error> {
    analyze(text, check).map_err(|error| Error { at: None, ..error })
}

/// Parses `text` as strict code, hands the program to `check`, and returns
/// the identifiers it reads without declaring, sorted.
fn analyze(
    text: &str,
    check: impl FnOnce(&Program<'_>) -> Result<(), Error>,
) -> Result<Vec<String>, Error> {
    let allocator = Allocator::default();
    // Registry functions live in a module, so they are strict code.
    let parsed = Parser::new(&allocator, text, SourceType::mjs()).parse();
    if let Some(error) = parsed.diagnostics.errors().next() {
        return Err(Error {
            message: error.message.to_string(),
            at: error.labels.first().map(|label| label.offset() as usize),
        });
    }
    let program = parsed.program;
    check(&program)?;
    let built = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&program);
    if let Some(error) = built.diagnostics.errors().next() {
        return Err(Error {
            message: error.message.to_string(),
            at: error.labels.first().map(|label| label.offset() as usize),
        });
    }
    let mut names: Vec<String> = built
        .semantic
        .scoping()
        .root_unresolved_references()
        .keys()
        .map(|name| name.to_string())
        .filter(|name| !UNDECLARABLE.contains(&name.as_str()))
        .collect();
    names.sort();
    Ok(names)
}

fn declare_from_scope(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!(" let {name} = __pp_read(__pp_scope, {});", js_string(name)))
        .collect()
}

fn not_one(what: &str, expected: &str) -> Error {
    Error {
        message: format!("{what} must be {expected}"),
        at: None,
    }
}

/// `value` as a JavaScript string literal.
pub fn js_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '<' => out.push_str("\\u003c"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests;
