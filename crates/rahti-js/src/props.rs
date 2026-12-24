//! The props a piece of client code reads.
//!
//! A component reads what its caller passed as `pp.props.name`, and every
//! name it reads is one of its parameters. This module finds the reads, for
//! `#[component]` to hold them to the parameters, says which parameters a
//! `{…}` binding fills, and writes the `Props` type a client component's
//! parameters give its script.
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

/// The first read of `pp.props` in `sources`, the code of a route file's
/// template: which source holds it, the prop it names (`None` where
/// `pp.props` is used whole) and where that name is written.
///
/// A page and a layout are placed by the router, not by a tag, so nothing
/// gives them props and every such read is `undefined`.
pub fn route_props(
    sources: &[crate::template::ClientSource],
) -> Option<(usize, Option<String>, Range<usize>)> {
    use crate::template::ClientKind;
    sources.iter().enumerate().find_map(|(index, source)| {
        let code = match source.kind {
            ClientKind::Expression => Code::Expression,
            ClientKind::Handler => Code::Handler,
            ClientKind::Script => Code::Script,
        };
        let reads = prop_reads(code, &source.source);
        match reads.names.into_iter().next() {
            Some((name, at)) => Some((index, Some(name), at)),
            None if reads.whole => {
                let at = source.source.find("props").unwrap_or(0);
                Some((index, None, at..at + "props".len()))
            }
            None => None,
        }
    })
}

/// Does a component script read nothing of `pp` but `pp.props`? Such a
/// component needs no hooks, and its key is listed in the registry's
/// `propsOnly`.
///
/// Decided exactly as the runtime decides it for a script it compiles, so
/// the two never disagree: a script that names `this`, `arguments` or
/// `eval`, or writes a `\u` escape (which can spell any name), may reach
/// anything; otherwise every `pp` it names, as a whole word, is the object
/// of a `pp.props`.
pub fn observes_only_props(script: &str) -> bool {
    if script.contains("\\u")
        || ["this", "arguments", "eval"]
            .iter()
            .any(|word| contains_word(script, word))
    {
        return false;
    }
    !contains_word(&strip_pp_props(script), "pp")
}

/// `source` with each `pp.props` (spaces around the dot allowed) removed.
fn strip_pp_props(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    while at < source.len() {
        if source[at..].starts_with("pp")
            && (at == 0 || !is_word_byte(bytes[at - 1]))
            && let Some(end) = pp_props_end(source, at + 2)
        {
            at = end;
            continue;
        }
        let c = source[at..].chars().next().expect("in bounds");
        out.push(c);
        at += c.len_utf8();
    }
    out
}

/// Where `.props` written after `pp` at `from` ends, as a whole word.
/// Spacing is JavaScript's `\s`, which `trim_start` reads the same.
fn pp_props_end(source: &str, from: usize) -> Option<usize> {
    let rest = &source[from..];
    let dot = rest.len() - rest.trim_start().len();
    let rest = rest.trim_start().strip_prefix('.')?;
    let space = rest.len() - rest.trim_start().len();
    let rest = rest.trim_start().strip_prefix("props")?;
    if rest.bytes().next().is_some_and(is_word_byte) {
        return None;
    }
    Some(from + dot + 1 + space + "props".len())
}

/// A word character as a JavaScript `\b` reads one: `$` is not.
fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Does `word` appear in `source` as a whole word?
fn contains_word(source: &str, word: &str) -> bool {
    let bytes = source.as_bytes();
    source.match_indices(word).any(|(at, _)| {
        let before = at == 0 || !is_word_byte(bytes[at - 1]);
        let after = bytes.get(at + word.len()).is_none_or(|b| !is_word_byte(*b));
        before && after
    })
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

/// Each JSDoc comment of a script that declares a type, with the name it
/// declares: `/** @typedef {{ id: number }} Row */` is `Row`.
fn type_comments(body: &str) -> Vec<(String, &str)> {
    let mut found = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("/**") {
        let Some(length) = rest[start..].find("*/") else {
            break;
        };
        let comment = &rest[start..start + length + 2];
        rest = &rest[start + length + 2..];
        for tag in ["@typedef", "@callback"] {
            let Some(at) = comment.find(tag) else {
                continue;
            };
            let mut after = comment[at + tag.len()..].trim_start();
            // `@typedef {type} Name`: the type is in braces, which nest.
            if after.starts_with('{') {
                let mut depth = 0;
                let end = after.char_indices().find_map(|(index, c)| {
                    match c {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    (depth == 0).then_some(index + 1)
                });
                after = after[end.unwrap_or(after.len())..].trim_start();
            }
            let name: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
                .collect();
            if !name.is_empty() {
                found.push((name, comment));
                break;
            }
        }
    }
    found
}

/// Where a script declares a type named `Props`, the byte its `@typedef`
/// starts at: the JSDoc a component's props were once typed with, which its
/// signature now types. `#[component]` refuses it.
pub fn props_typedef_at(body: &str) -> Option<usize> {
    let (_, comment) = type_comments(body)
        .into_iter()
        .find(|(name, _)| name == "Props")?;
    // The comment is a slice of `body`.
    let start = comment.as_ptr() as usize - body.as_ptr() as usize;
    Some(start + comment.find("@typedef").unwrap_or(0))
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

/// The TypeScript `Props` type of a client component, from its parameters
/// as written in Rust: each name, and its type's source.
///
/// A prop is named as the script reads it (`user_name` is `userName`). The
/// types are the JSON Serde writes: a string, a number, a boolean, an array
/// for a list or a set, a record for a map, and a tuple for a tuple; an
/// `Option` is a prop that may be missing. A type this cannot follow, a
/// struct of the application's, is `unknown`.
///
/// ```text
/// (start: i64, tags: Vec<String>, note: Option<String>)
/// { start: number; tags: string[]; note?: string | null }
/// ```
pub fn typescript_props(params: &[(&str, &str)]) -> String {
    let fields: Vec<String> = params
        .iter()
        .map(|(name, ty)| {
            let name = crate::template::prop_name(&name.trim_start_matches("r#").replace('_', "-"));
            let ty: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
            match generic(&ty, "Option").as_deref() {
                Some([inner]) => format!("{name}?: {} | null", typescript_type(inner)),
                _ => format!("{name}: {}", typescript_type(&ty)),
            }
        })
        .collect();
    if fields.is_empty() {
        "{}".into()
    } else {
        format!("{{ {} }}", fields.join("; "))
    }
}

/// The TypeScript type of the JSON a Rust type serializes to, written with
/// no whitespace.
fn typescript_type(ty: &str) -> String {
    if let Some(inner) = ty.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
        let element = split_top(inner, ';')[0];
        return format!("{}[]", wrap(typescript_type(element)));
    }
    if let Some(inner) = ty.strip_prefix('(').and_then(|rest| rest.strip_suffix(')')) {
        let parts: Vec<String> = split_top(inner, ',')
            .into_iter()
            .filter(|part| !part.is_empty())
            .map(typescript_type)
            .collect();
        return if parts.is_empty() {
            "null".into()
        } else {
            format!("[{}]", parts.join(", "))
        };
    }
    // `std::vec::Vec<T>` is `Vec<T>`: the path before the arguments goes.
    let (path, arguments) = ty.split_at(ty.find('<').unwrap_or(ty.len()));
    let base = path.rsplit("::").next().unwrap_or(path);
    let ty = format!("{base}{arguments}");
    match (base, generic(&ty, base).as_deref()) {
        ("String" | "str" | "char", None) => "string".into(),
        ("bool", None) => "boolean".into(),
        (
            "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
            | "usize" | "f32" | "f64",
            None,
        ) => "number".into(),
        ("Box" | "Arc" | "Rc", Some([inner])) => typescript_type(inner),
        ("Vec" | "VecDeque" | "HashSet" | "BTreeSet", Some([inner])) => {
            format!("{}[]", wrap(typescript_type(inner)))
        }
        ("Option", Some([inner])) => format!("{} | null", typescript_type(inner)),
        ("HashMap" | "BTreeMap", Some([_, value])) => {
            format!("Record<string, {}>", typescript_type(value))
        }
        _ => "unknown".into(),
    }
}

/// A parameter a tag fills with a `{…}` binding: a `Prop<T>` or a
/// `Callback<T>`, perhaps in an `Option`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingParam {
    /// A `Callback`, which the component calls; else a `Prop`, a value.
    pub callback: bool,
    /// In an `Option`: a tag may leave it out.
    pub optional: bool,
    /// `T`, written with no whitespace; empty for a bare `Callback`.
    pub inner: String,
}

/// What a parameter's type makes it, when it is one a binding fills, read by
/// its path's last segment: `Prop<String>`, `::rahti::client::Callback`,
/// `Option<Prop<bool>>`. Any other type is a value the server knows.
///
/// ```text
/// Prop<String>              -> a required value of `String`
/// Option<Callback<u32>>     -> a callback a tag may leave out
/// &str, Option<String>      -> None
/// ```
pub fn binding_param(ty: &str) -> Option<BindingParam> {
    let ty: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    let segment = |ty: &str| -> (String, Option<String>) {
        let (path, arguments) = ty.split_at(ty.find('<').unwrap_or(ty.len()));
        let base = path.rsplit("::").next().unwrap_or(path).to_string();
        let inner = arguments
            .strip_prefix('<')
            .and_then(|rest| rest.strip_suffix('>'))
            .map(str::to_string);
        (base, inner)
    };
    let (base, inner) = segment(&ty);
    let (optional, base, inner) = match (base.as_str(), inner) {
        ("Option", Some(inner)) => {
            let (base, inner) = segment(&inner);
            (true, base, inner)
        }
        (_, inner) => (false, base, inner),
    };
    match (base.as_str(), inner) {
        ("Prop", Some(inner)) => Some(BindingParam {
            callback: false,
            optional,
            inner,
        }),
        ("Callback", inner) => Some(BindingParam {
            callback: true,
            optional,
            inner: inner.unwrap_or_default(),
        }),
        _ => None,
    }
}

/// `T` and `U` of `Name<T, U>`, when `ty` is that.
fn generic<'a>(ty: &'a str, name: &str) -> Option<Vec<&'a str>> {
    let inner = ty
        .strip_prefix(name)?
        .strip_prefix('<')?
        .strip_suffix('>')?;
    Some(split_top(inner, ','))
}

/// `text` split at each `separator` outside brackets.
fn split_top(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut from) = (0i32, 0);
    for (at, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            c if c == separator && depth == 0 => {
                parts.push(&text[from..at]);
                from = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[from..]);
    parts
}

/// A union in parentheses, so `[]` applies to all of it.
fn wrap(ty: String) -> String {
    if ty.contains(" | ") {
        format!("({ty})")
    } else {
        ty
    }
}

#[cfg(test)]
mod type_comment_tests {
    use super::{props_typedef_at, type_comments};

    #[test]
    fn a_scripts_type_comments_are_read_with_the_names_they_declare() {
        let found = type_comments(
            "/** @typedef {{ id: number, tags: { name: string }[] }} Row */\n\
             /** A plain comment. */\n\
             /**\n * @typedef {object} Draft\n * @property {string} name\n */\n\
             /** @callback Pick @param {Row} row */\n\
             /** @type {Row | null} */",
        );
        let names: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["Row", "Draft", "Pick"]);
    }

    #[test]
    fn a_script_that_names_a_type_props_declares_its_props_type() {
        assert_eq!(
            props_typedef_at("const a = 1;\n/** @typedef {{ value: string }} Props */"),
            Some(17)
        );
        assert_eq!(
            props_typedef_at("/**\n * @typedef {object} Props\n * @property {string} value\n */"),
            Some(7)
        );
        // What it must not catch: another type, a reference to one, a string.
        for other in [
            "/** @typedef {{ value: string }} PropsOfAnother */",
            "/** @type {Props} */ const p = pp.props;",
            "const note = \"@typedef {{}} Props\";",
        ] {
            assert_eq!(props_typedef_at(other), None, "{other}");
        }
    }
}

#[cfg(test)]
mod binding_param_tests {
    use super::{BindingParam, binding_param};

    fn param(callback: bool, optional: bool, inner: &str) -> Option<BindingParam> {
        Some(BindingParam {
            callback,
            optional,
            inner: inner.to_string(),
        })
    }

    #[test]
    fn a_prop_or_a_callback_is_filled_by_a_binding_in_an_option_or_not() {
        assert_eq!(binding_param("Prop<String>"), param(false, false, "String"));
        assert_eq!(
            binding_param(":: rahti :: client :: Prop < Vec < u32 > >"),
            param(false, false, "Vec<u32>")
        );
        assert_eq!(
            binding_param("Option<Prop<bool>>"),
            param(false, true, "bool")
        );
        assert_eq!(binding_param("Callback"), param(true, false, ""));
        assert_eq!(
            binding_param("Callback<(u32, String)>"),
            param(true, false, "(u32,String)")
        );
        assert_eq!(
            binding_param("std::option::Option<rahti::client::Callback<String>>"),
            param(true, true, "String")
        );
    }

    #[test]
    fn any_other_type_is_a_value_the_server_knows() {
        for ty in [
            "&str",
            "String",
            "Option<String>",
            "Option<Option<Prop<u32>>>",
            "Vec<Prop<u32>>",
            "Prop",
            "Props<u32>",
            "Html",
        ] {
            assert_eq!(binding_param(ty), None, "{ty}");
        }
    }
}
