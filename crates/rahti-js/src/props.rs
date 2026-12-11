//! The props a piece of client code reads.
//!
//! A component reads what its caller passed as `pp.props.name`. `html!`
//! checks those names two ways: a component whose root element cannot be
//! given a prop reads one that is never there, and a caller that passes a
//! `{…}` prop to a component whose code never reads it has most likely
//! misspelled it. This module finds the reads; the checking lives with the
//! macro.
//!
//! ```text
//! pp.props.open                 // reads `open`
//! pp.props?.current ?? ""       // reads `current`
//! const { name } = pp.props;    // reads `name`
//! const { ...rest } = pp.props; // reads the whole object: any prop
//! ```

use std::collections::HashSet;
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{BindingPattern, Expression, StaticMemberExpression, VariableDeclarator};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};

use crate::Code;

/// What a piece of client code reads off `pp.props`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropReads {
    /// Each `pp.props.name`, with where the name is written.
    pub names: Vec<(String, Range<usize>)>,
    /// `pp.props` is used whole — destructured, passed on, indexed — so any
    /// prop may be read.
    pub whole: bool,
}

/// What `source` reads off `pp.props`. Nothing, for code that does not
/// parse: compiling it reports that.
pub fn prop_reads(code: Code, source: &str) -> PropReads {
    if !source.contains("props") {
        return PropReads::default();
    }
    let (prefix, suffix) = match code {
        Code::Script => ("function __pp_script(pp, __pp_server) {\n", "\n}"),
        Code::Expression => ("(", "\n);"),
        Code::Handler if crate::is_expression(source) => ("(", "\n);"),
        Code::Handler => ("function __pp_handler() {\n", "\n}"),
    };
    let wrapped = format!("{prefix}{source}{suffix}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return PropReads::default();
    }
    let mut reader = Reader {
        offset: prefix.len(),
        limit: source.len(),
        read_through: HashSet::new(),
        found: PropReads::default(),
    };
    reader.visit_program(&parsed.program);
    reader.found
}

/// Is this written exactly `pp.props`?
fn is_pp_props(expression: &Expression<'_>) -> Option<Span> {
    let Expression::StaticMemberExpression(member) = expression.without_parentheses() else {
        return None;
    };
    (member.property.name == "props"
        && matches!(&member.object, Expression::Identifier(id) if id.name == "pp"))
    .then_some(member.span)
}

struct Reader {
    offset: usize,
    limit: usize,
    /// Each `pp.props` that a `.name` is read off.
    read_through: HashSet<Span>,
    found: PropReads,
}

impl Reader {
    fn at(&self, position: u32) -> usize {
        (position as usize)
            .saturating_sub(self.offset)
            .min(self.limit)
    }
}

impl<'a> Visit<'a> for Reader {
    /// `const { open, label: text = "" } = pp.props` reads `open` and
    /// `label`. A rest element or a computed key may read any prop, and is
    /// left to [`Self::visit_static_member_expression`] to call whole.
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (BindingPattern::ObjectPattern(pattern), Some(init)) =
            (&declarator.id, &declarator.init)
            && let Some(props) = is_pp_props(init)
            && pattern.rest.is_none()
        {
            let names: Option<Vec<_>> = pattern
                .properties
                .iter()
                .map(|property| {
                    let name = (!property.key.is_computed())
                        .then(|| property.key.static_name())
                        .flatten()?;
                    let span = GetSpan::span(&property.key);
                    Some((
                        name.display().to_string(),
                        self.at(span.start)..self.at(span.end),
                    ))
                })
                .collect();
            if let Some(names) = names {
                self.read_through.insert(props);
                self.found.names.extend(names);
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if let Some(props) = is_pp_props(&member.object) {
            self.read_through.insert(props);
            self.found.names.push((
                member.property.name.to_string(),
                self.at(member.property.span.start)..self.at(member.property.span.end),
            ));
        } else if member.property.name == "props"
            && matches!(&member.object, Expression::Identifier(id) if id.name == "pp")
            && !self.read_through.contains(&member.span)
        {
            self.found.whole = true;
        }
        walk::walk_static_member_expression(self, member);
    }
}

/// The members a `Props` type requires: the keys of an object type written
/// without `?`, in the order they are written.
///
/// `type_text` is the type as a JSDoc `@typedef {…} Props` holds it. `None`
/// for anything that is not one object type with plainly named keys — an
/// alias, a union, an intersection, an index signature — because what such a
/// type requires is not written here.
///
/// ```text
/// { value: string, update: (id: string) => void, onlineNow?: boolean }
///     -> value, update
/// ```
pub fn required_props(type_text: &str) -> Option<Vec<String>> {
    use oxc_ast::ast::{Statement, TSSignature, TSType};

    let allocator = Allocator::default();
    let source = format!("type __Props = {type_text};");
    let parsed = Parser::new(&allocator, &source, SourceType::ts()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return None;
    }
    let [Statement::TSTypeAliasDeclaration(alias)] = parsed.program.body.as_slice() else {
        return None;
    };
    let TSType::TSTypeLiteral(literal) = &alias.type_annotation else {
        return None;
    };
    let mut required = Vec::new();
    for member in &literal.members {
        let (key, optional) = match member {
            TSSignature::TSPropertySignature(property) => (&property.key, property.optional),
            TSSignature::TSMethodSignature(method) => (&method.key, method.optional),
            _ => return None,
        };
        let name = key.static_name()?.display().to_string();
        if !optional {
            required.push(name);
        }
    }
    Some(required)
}

/// The function a `{…}` prop calls, when the whole prop is one call of a
/// name: `setOpen(false)` and `(close())` are `setOpen` and `close`;
/// `() => setOpen(false)`, `pp.props.close()` and `a(b) || c` are `None`.
pub fn called_name(source: &str) -> Option<String> {
    let wrapped = format!("({source}\n);");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return None;
    }
    let [oxc_ast::ast::Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice()
    else {
        return None;
    };
    let mut expression = &statement.expression;
    while let Expression::ParenthesizedExpression(inner) = expression {
        expression = &inner.expression;
    }
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    match &call.callee {
        Expression::Identifier(callee) => Some(callee.name.to_string()),
        _ => None,
    }
}

/// The functions a component script declares at its top level that never
/// return a value: a `function` or a `const` bound to a function written
/// with a body, none of whose `return`s, outside the functions nested in
/// it, has a value. A call of one is never a function. A generator, and an
/// arrow written as an expression (`() => make()`), are left out.
pub fn functions_returning_nothing(script: &str) -> Vec<String> {
    use oxc_ast::ast::{
        ArrowFunctionBody, ArrowFunctionExpression, Function, FunctionBody, ReturnStatement,
        Statement,
    };
    use oxc_syntax::scope::ScopeFlags;

    struct Returns(bool);
    impl<'a> Visit<'a> for Returns {
        fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
            self.0 |= statement.argument.is_some();
        }
        fn visit_function(&mut self, _: &Function<'a>, _: ScopeFlags) {}
        fn visit_arrow_function_expression(&mut self, _: &ArrowFunctionExpression<'a>) {}
    }
    fn returns_nothing(body: &FunctionBody<'_>) -> bool {
        let mut returns = Returns(false);
        for statement in &body.statements {
            returns.visit_statement(statement);
        }
        !returns.0
    }

    let wrapped = format!("function __pp_script(pp, __pp_server) {{\n{script}\n}}");
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &wrapped, SourceType::mjs()).parse();
    if parsed.diagnostics.errors().next().is_some() {
        return Vec::new();
    }
    let [Statement::FunctionDeclaration(outer)] = parsed.program.body.as_slice() else {
        return Vec::new();
    };
    let Some(body) = &outer.body else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for statement in &body.statements {
        match statement {
            Statement::FunctionDeclaration(function) => {
                if let (Some(id), Some(body)) = (&function.id, &function.body)
                    && !function.generator
                    && returns_nothing(body)
                {
                    found.push(id.name.to_string());
                }
            }
            Statement::VariableDeclaration(declaration) if declaration.kind.is_const() => {
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                        continue;
                    };
                    let nothing = match &declarator.init {
                        Some(Expression::ArrowFunctionExpression(arrow)) => matches!(
                            &arrow.body,
                            ArrowFunctionBody::FunctionBody(body) if returns_nothing(body)
                        ),
                        Some(Expression::FunctionExpression(function)) => {
                            !function.generator
                                && function
                                    .body
                                    .as_ref()
                                    .is_some_and(|body| returns_nothing(body))
                        }
                        _ => false,
                    };
                    if nothing {
                        found.push(id.name.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod required_props_tests {
    use super::required_props;

    #[test]
    fn the_keys_written_without_a_question_mark_are_required() {
        assert_eq!(
            required_props("{ value: string, update: (id: string) => void, onlineNow?: boolean }"),
            Some(vec!["value".to_string(), "update".to_string()])
        );
        assert_eq!(
            required_props("{ 'data-id': number; pick(id: string): void; label?: string }"),
            Some(vec!["data-id".to_string(), "pick".to_string()])
        );
        assert_eq!(required_props("{}"), Some(Vec::new()));
        assert_eq!(required_props("{ rows?: Row[] }"), Some(Vec::new()));
    }

    #[test]
    fn a_type_that_is_not_one_plain_object_requires_nothing_certain() {
        for open in [
            "Base",
            "Base & { id: number }",
            "{ id: number } | null",
            "{ [key: string]: number }",
            "Record<string, number>",
            "{ id: number",
        ] {
            assert_eq!(required_props(open), None, "{open}");
        }
    }
}
