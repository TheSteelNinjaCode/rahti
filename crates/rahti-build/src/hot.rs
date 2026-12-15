//! Whether an edit to a Rust file can be applied to a running development
//! server without compiling, and the patch that applies it.
//!
//! A template compiles to its static markup with values written between the
//! pieces. An edit that leaves every value, every component tag and all the
//! Rust around the templates as it was changes only that markup, and the
//! server can be handed the new text. [`plan`] compares a file as it was
//! last compiled with the file as it is now and answers with that patch, or
//! with the reason the edit needs a build.
//!
//! The comparison is made on the templates as written. What `html!` adds when
//! it compiles one — a block's name on its root, a wrapper around a layout's
//! children — is not in it, so an edit is sent as text to find in the
//! compiled markup and what to put there, with enough of the unchanged text
//! around it to be found once. The server refuses a patch whose text it
//! cannot find exactly once, and the edit is built instead.
//!
//! Client code an edit adds — a binding, a handler, a script — is compiled
//! here, as `html!` compiles it, and sent with the patch. What `html!` checks
//! beyond that (names, props, rpc shapes) is checked by the next build.

use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};
use rahti_js::template::{ClientKind, ClientSource, Op, parse};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;

/// How much unchanged text an edit is sent with on each side, before more is
/// taken to make it findable once.
const CONTEXT: usize = 16;

/// One `html!` of a file: where it is written, and what is between its
/// braces.
struct Invocation {
    line: usize,
    /// From 1, as the compiler counts it.
    column: usize,
    body: TokenStream,
}

/// Whether the three tokens at `at` are `html ! { … }`.
fn invocation_at(tokens: &[TokenTree], at: usize) -> Option<&Group> {
    match (tokens.get(at)?, tokens.get(at + 1)?, tokens.get(at + 2)?) {
        (TokenTree::Ident(name), TokenTree::Punct(bang), TokenTree::Group(group))
            if name == "html" && bang.as_char() == '!' =>
        {
            Some(group)
        }
        _ => None,
    }
}

/// Every `html!` in `tokens`, outermost first, in source order.
fn invocations(tokens: TokenStream, out: &mut Vec<Invocation>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut at = 0;
    while at < tokens.len() {
        if let Some(group) = invocation_at(&tokens, at) {
            let start = tokens[at].span().start();
            out.push(Invocation {
                line: start.line,
                column: start.column + 1,
                body: group.stream(),
            });
            invocations(group.stream(), out);
            at += 3;
        } else {
            if let TokenTree::Group(group) = &tokens[at] {
                invocations(group.stream(), out);
            }
            at += 1;
        }
    }
}

/// `tokens` with the body of every `html!` taken out: the Rust of a file, or
/// of a template's values, without the templates written inside it.
fn without_templates(tokens: TokenStream) -> TokenStream {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if let Some(group) = invocation_at(&tokens, at) {
            let mut empty = Group::new(
                group.delimiter(),
                TokenStream::from_str("<i></i>").expect("a placeholder template"),
            );
            empty.set_span(group.span());
            out.extend([
                tokens[at].clone(),
                tokens[at + 1].clone(),
                TokenTree::Group(empty),
            ]);
            at += 3;
        } else {
            out.push(match &tokens[at] {
                TokenTree::Group(group) => {
                    let mut inner =
                        Group::new(group.delimiter(), without_templates(group.stream()));
                    inner.set_span(group.span());
                    TokenTree::Group(inner)
                }
                other => other.clone(),
            });
            at += 1;
        }
    }
    out.into_iter().collect()
}

/// Tokens as text that says nothing about where they were written.
fn written(tokens: TokenStream, out: &mut String) {
    for token in tokens {
        match token {
            TokenTree::Group(group) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("", ""),
                };
                out.push_str(open);
                written(group.stream(), out);
                out.push_str(close);
            }
            other => {
                out.push_str(&other.to_string());
                out.push(' ');
            }
        }
    }
}

/// One part of a template, flattened in the order it is written to a page.
#[derive(Debug, PartialEq, Eq)]
enum Part {
    /// Static markup, possibly none, between two values.
    Fixed(String),
    /// Anything Rust evaluates, as text that changes when it does.
    Value(String),
}

/// A value's debug text without the positions its tokens were written at.
fn placeless(debug: &str) -> String {
    let mut out = String::with_capacity(debug.len());
    let mut rest = debug;
    while let Some(at) = rest.find("bytes(") {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        rest = after.find(')').map_or("", |end| &after[end + 1..]);
    }
    out.push_str(rest);
    out
}

/// A template's parts as `html!` writes them: each run of static markup it
/// folds into one write, and each value between. A server component's
/// children are a template of their own; a client tag's are written in this
/// one, after its pieces.
fn flatten(ops: Vec<Op>, out: &mut Vec<Part>, pending: &mut String) {
    for op in ops {
        match op {
            Op::Static(markup) => pending.push_str(&markup),
            Op::Component(mut call) => {
                out.push(Part::Fixed(std::mem::take(pending)));
                let children = call.children.take();
                out.push(Part::Value(placeless(&format!("{call:?}"))));
                if let Some(children) = children {
                    out.push(Part::Value("children".to_string()));
                    let mut inner = String::new();
                    flatten(children, out, &mut inner);
                    out.push(Part::Fixed(inner));
                    out.push(Part::Value("end of children".to_string()));
                }
            }
            Op::ClientTag(mut tag) => {
                out.push(Part::Fixed(std::mem::take(pending)));
                let children = tag.children.take();
                for piece in rahti_js::template::client_tag_pieces(&tag) {
                    match piece {
                        Ok(markup) => pending.push_str(&markup),
                        Err(prop) => {
                            out.push(Part::Fixed(std::mem::take(pending)));
                            out.push(Part::Value(placeless(&format!("{prop:?}"))));
                        }
                    }
                }
                if let Some(children) = children {
                    flatten(children, out, pending);
                }
                pending.push_str(&format!("</{}>", tag.name));
            }
            other => {
                out.push(Part::Fixed(std::mem::take(pending)));
                out.push(Part::Value(placeless(&format!("{other:?}"))));
            }
        }
    }
}

/// What `html!` makes of a route file's template before it writes it: the
/// Rust values its JavaScript reads, declared in its script.
fn as_compiled(
    file: &str,
    parsed: &mut rahti_js::template::Parsed,
) -> Result<(), rahti_js::template::Error> {
    use rahti_js::template::{Kind, into_route, is_loading_file, kind};
    if kind(file, parsed) == Kind::Route && !is_loading_file(file) {
        into_route(parsed)?;
    }
    Ok(())
}

/// A template as written: its parts, and the client code it carries.
struct Template {
    parts: Vec<Part>,
    client: Vec<ClientSource>,
}

fn template(file: &str, body: TokenStream) -> Result<Template, String> {
    let body = without_templates(body);
    let mut parsed = std::panic::catch_unwind(|| parse(body))
        .map_err(|_| "a template could not be read".to_string())?
        .map_err(|error| format!("a template is refused: {}", error.msg))?;
    as_compiled(file, &mut parsed)
        .map_err(|error| format!("a template is refused: {}", error.msg))?;
    let mut parts = Vec::new();
    let mut pending = String::new();
    flatten(parsed.ops, &mut parts, &mut pending);
    parts.push(Part::Fixed(pending));
    Ok(Template {
        parts,
        client: parsed.client_code,
    })
}

/// The largest index at or below `at` that `text` can be cut at.
fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The smallest index at or above `at` that `text` can be cut at.
fn ceil(text: &str, mut at: usize) -> usize {
    while at < text.len() && !text.is_char_boundary(at) {
        at += 1;
    }
    at.min(text.len())
}

/// What to find in `old` and what stands there in `new`, with enough of the
/// text around the change that it is in the template's markup once.
fn edit(old: &str, new: &str, markup: &[&str]) -> Result<Value, String> {
    let prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let prefix = floor(old, prefix);
    let suffix = old[prefix..]
        .bytes()
        .rev()
        .zip(new[prefix..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (mut start, mut end) = (prefix, ceil(old, old.len() - suffix));
    loop {
        let whole = start == 0 && end == old.len();
        start = floor(old, start.saturating_sub(CONTEXT));
        end = ceil(old, end + CONTEXT);
        let find = &old[start..end];
        let times: usize = markup.iter().map(|piece| piece.matches(find).count()).sum();
        if !find.is_empty() && times == 1 {
            let replace = &new[start..new.len() - (old.len() - end)];
            return Ok(json!({ "find": find, "replace": replace }));
        }
        if whole {
            let changed: String = new[prefix..new.len() - suffix].chars().take(60).collect();
            if old.trim().is_empty() {
                return Err(format!(
                    "the change adds markup where the template wrote none of its own, \
                     between component tags or `{{pp.props.…}}` values, so the server has nothing \
                     to find it by: {changed:?}"
                ));
            }
            return Err(format!(
                "the markup around the change, {:?}, is written more than once in this \
                 template, so the server cannot tell which copy changed: {changed:?}",
                old.chars().take(60).collect::<String>()
            ));
        }
    }
}

/// The first line, counted from 1 in the edited file, where `edited` from
/// line `start` no longer reads as `compiled` does: `compiled` begins at the
/// same template. `start` when nothing differs.
fn changed_line(compiled: &[&str], edited: &[&str], start: usize) -> usize {
    let edited = edited.get(start.saturating_sub(1)..).unwrap_or_default();
    let same = compiled
        .iter()
        .zip(edited)
        .take_while(|(old, new)| old.trim_end_matches('\r') == new.trim_end_matches('\r'))
        .count();
    start + same
}

/// The client code `now` carries that `compiled` did not, compiled.
fn added_client_code(
    compiled: &[ClientSource],
    now: &[ClientSource],
    out: &mut Vec<Value>,
) -> Result<(), String> {
    let known: HashSet<(u8, &str)> = compiled
        .iter()
        .map(|code| (code.kind as u8, code.key.as_str()))
        .collect();
    for code in now {
        if known.contains(&(code.kind as u8, code.key.as_str())) {
            continue;
        }
        if code.component.is_some() && code.attribute.is_some() {
            return Err("a binding on a component tag changed".to_string());
        }
        let (kind, js) = match code.kind {
            ClientKind::Expression => ("expression", rahti_js::expression(&code.source)),
            ClientKind::Handler => ("handler", rahti_js::handler(&code.source)),
            ClientKind::Script => (
                "script",
                rahti_js::component_script(&code.source).map(|script| script.js),
            ),
        };
        let js = js.map_err(|error| format!("client code is not JavaScript: {error}"))?;
        // As `html!` registers it: a script that reads nothing of `pp` but
        // `pp.props` mounts with no hooks.
        let props_only =
            code.kind == ClientKind::Script && rahti_js::observes_only_props(&code.source);
        out.push(json!({ "kind": kind, "key": code.key, "js": js, "propsOnly": props_only }));
    }
    Ok(())
}

/// What `html!` refuses in a file, found without the compiler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub file: String,
    /// Where the refused code starts, both from 1.
    pub line: usize,
    pub column: usize,
    /// The refusal as the compiler words it: `rahti[RAHTI_…]: …`.
    pub message: String,
}

impl std::fmt::Display for Refusal {
    /// As the compiler prints one, so the two read alike.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "error: {}\n  --> {}:{}:{}\n",
            self.message, self.file, self.line, self.column
        )
    }
}

/// The project's `css.engine` as `rahti.config.json` under `root` names it,
/// for [`refusals`]: `tailwind` when the file names none, and nothing when
/// there is no configuration to read.
pub fn css_engine(root: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("rahti.config.json")).ok()?;
    let config: Value = serde_json::from_str(&text).ok()?;
    Some(
        config["css"]["engine"]
            .as_str()
            .unwrap_or("tailwind")
            .to_string(),
    )
}

/// Whether `tokens` hold a `$`: the body of a `macro_rules!`, where a
/// template is written with variables and is not yet the template `html!`
/// is given.
fn has_macro_variable(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Punct(punct) => punct.as_char() == '$',
        TokenTree::Group(group) => has_macro_variable(group.stream()),
        _ => false,
    })
}

/// What `html!` refuses in `source`, the text of `file`, as far as that is
/// decided by the template alone: its grammar, client code that is not
/// JavaScript, and a name client code reads that nothing supplies. One
/// refusal per template, the one `html!` reports first.
///
/// These are the checks `html!` makes before the compiler sees what it
/// expands to, run by the same code, so a refusal here is the error a build
/// would end in. The checks that follow a value into its Rust type — a field
/// read off an rpc's response, a prop a component does not take — are the
/// compiler's, and an empty answer says nothing about them. `engine` is the
/// project's `css.engine`, which decides whether `twMerge` is published.
pub fn refusals(file: &str, source: &str, engine: Option<&str>) -> Vec<Refusal> {
    let Ok(tokens) = TokenStream::from_str(&source.replace("\r\n", "\n")) else {
        // Not Rust: the compiler says so better than this can.
        return Vec::new();
    };
    let rust = rust_names(tokens.clone());
    let headers = component_headers(file, &source.replace("\r\n", "\n"));
    let mut written = Vec::new();
    invocations(tokens, &mut written);
    written
        .into_iter()
        .filter(|template| !has_macro_variable(template.body.clone()))
        .filter_map(|template| {
            let body = match headers.get(&(template.line, template.column)) {
                Some(header) => {
                    let mut headed = header.clone();
                    headed.extend(template.body);
                    headed
                }
                None => template.body,
            };
            let (span, message) = refusal(file, body, engine, rust.as_ref())?;
            let at = span.start();
            Some(Refusal {
                file: file.to_string(),
                line: at.line,
                column: at.column + 1,
                message: rahti_js::explain::coded(&message, rahti_js::explain::default::MARKUP),
            })
        })
        .collect()
}

/// The header `#[component]` writes in front of each template a component
/// returns, by the line and column of its `html`: the component's key, its
/// parameters, its body's `let`s and, for a client component, `@client`.
/// Its markup is read with it, as `html!` reads it.
fn component_headers(file: &str, source: &str) -> HashMap<(usize, usize), TokenStream> {
    use quote::quote;
    use syn::visit::Visit;

    struct Returned(Vec<(usize, usize)>);
    impl<'ast> Visit<'ast> for Returned {
        fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
            if invocation
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "html")
            {
                let at = invocation
                    .path
                    .segments
                    .last()
                    .unwrap()
                    .ident
                    .span()
                    .start();
                self.0.push((at.line, at.column + 1));
            }
            // An `html!` inside the markup is placed by it, not returned.
        }
    }

    let mut out = HashMap::new();
    let Ok(parsed) = syn::parse_file(source) else {
        return out;
    };
    let file = file.replace('\\', "/");
    for item in &parsed.items {
        let syn::Item::Fn(function) = item else {
            continue;
        };
        let component = function.attrs.iter().any(|attr| {
            attr.path()
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "component")
        });
        if !component {
            continue;
        }
        let name = function.sig.ident.to_string();
        let key = format!("{file}#{name}");
        let ident = |name: &str| match name.strip_prefix("r#") {
            Some(raw) => proc_macro2::Ident::new_raw(raw, proc_macro2::Span::call_site()),
            None => proc_macro2::Ident::new(name, proc_macro2::Span::call_site()),
        };
        let params: Vec<proc_macro2::Ident> = function
            .sig
            .inputs
            .iter()
            .filter_map(|input| match input {
                syn::FnArg::Typed(typed) => match &*typed.pat {
                    syn::Pat::Ident(pat) => Some(pat.ident.clone()),
                    _ => None,
                },
                syn::FnArg::Receiver(_) => None,
            })
            .collect();
        let (statements, tail) = match function.block.stmts.split_last() {
            Some((syn::Stmt::Expr(tail, None), statements)) => (statements, Some(tail)),
            _ => (function.block.stmts.as_slice(), None),
        };
        let mut lets: Vec<proc_macro2::Ident> = Vec::new();
        for statement in statements {
            if let syn::Stmt::Local(local) = statement {
                let pat = match &local.pat {
                    syn::Pat::Type(typed) => &*typed.pat,
                    pat => pat,
                };
                if let syn::Pat::Ident(pat) = pat
                    && !lets.contains(&pat.ident)
                {
                    lets.push(ident(&pat.ident.to_string()));
                }
            }
        }
        let mut returned = Returned(Vec::new());
        match tail {
            Some(tail) => returned.visit_expr(tail),
            None => returned.visit_block(&function.block),
        }
        let client = crate::components::is_client(function);
        if !client {
            // A server component's markup reads what its function binds, a
            // pattern's names included.
            use quote::ToTokens;
            lets = rahti_js::template::names_outside_markup(function.block.to_token_stream())
                .iter()
                .map(|name| ident(name))
                .collect();
        }
        // The parameters only the browser holds, `Prop<T>` and
        // `Callback<T>`, as `#[component]` lists them.
        let browser: Vec<proc_macro2::Ident> = function
            .sig
            .inputs
            .iter()
            .filter_map(|input| match input {
                syn::FnArg::Typed(typed) => match &*typed.pat {
                    syn::Pat::Ident(pat)
                        if rahti_js::binding_param(
                            &quote::ToTokens::to_token_stream(&*typed.ty).to_string(),
                        )
                        .is_some() =>
                    {
                        Some(pat.ident.clone())
                    }
                    _ => None,
                },
                syn::FnArg::Receiver(_) => None,
            })
            .collect();
        let client = client.then(|| quote! { [#(#browser)*] @client });
        let header = quote! { @component #key [#(#params)*] [#(#lets)*] #client };
        for at in returned.0 {
            out.insert(at, header.clone());
        }
    }
    out
}

/// Every name the file writes outside its templates: its parameters, its
/// `let`s, its items and what its `use`s bring in. `None` for a file with a
/// glob import, whose names cannot be listed.
fn rust_names(tokens: TokenStream) -> Option<HashSet<String>> {
    fn walk(tokens: TokenStream, out: &mut HashSet<String>) -> bool {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let mut at = 0;
        while at < tokens.len() {
            if invocation_at(&tokens, at).is_some() {
                at += 3;
                continue;
            }
            match &tokens[at] {
                TokenTree::Ident(ident) => {
                    out.insert(ident.to_string().trim_start_matches("r#").to_string());
                }
                // `use path::*;`
                TokenTree::Punct(punct)
                    if punct.as_char() == '*'
                        && at >= 2
                        && matches!(&tokens[at - 1], TokenTree::Punct(p) if p.as_char() == ':')
                        && matches!(&tokens[at - 2], TokenTree::Punct(p) if p.as_char() == ':') =>
                {
                    return false;
                }
                TokenTree::Group(group) if !walk(group.stream(), out) => {
                    return false;
                }
                _ => {}
            }
            at += 1;
        }
        true
    }
    let mut out = HashSet::new();
    walk(tokens, &mut out).then_some(out)
}

/// A `pp.props` value a route template's JavaScript reads that the file
/// never names outside its templates: certain not to compile. It is almost
/// always a misspelling, so it is refused as one.
fn unresolved(
    file: &str,
    parsed: &rahti_js::template::Parsed,
    rust: &HashSet<String>,
) -> Option<(proc_macro2::Span, String)> {
    use rahti_js::template::{Kind, is_loading_file, kind, rust_name, rust_reads};
    // A template with no script of its own may be placed inside another's
    // markup and read that one's script, which this cannot see.
    if !parsed.has_script || kind(file, parsed) != Kind::Route || is_loading_file(file) {
        return None;
    }
    let read = rust_reads(&parsed.client_code, &parsed.loops, parsed.has_script)
        .into_iter()
        .find(|read| !read.name.is_empty() && !rust.contains(&rust_name(&read.name)))?;
    let wanted = rust_name(&read.name);
    let mut known: Vec<String> = rust.iter().cloned().collect();
    known.sort();
    for code in &parsed.client_code {
        let kind = match code.kind {
            ClientKind::Expression => rahti_js::Code::Expression,
            ClientKind::Handler => rahti_js::Code::Handler,
            ClientKind::Script => rahti_js::Code::Script,
        };
        let Some(at) = rahti_js::props_reads(kind, &code.source)
            .into_iter()
            .find(|at| at.path.first() == Some(&read.name))
        else {
            continue;
        };
        let line = if code.tokens.is_none() {
            rahti_js::place_in_literal(Some(file), code.span, &code.source, at.span.start)
        } else {
            String::new()
        };
        let place = match code.kind {
            ClientKind::Expression => "binding",
            ClientKind::Handler => "handler",
            ClientKind::Script => "script",
        };
        return Some((
            code.span,
            rahti_js::authoring::unresolved_name(place, &read.name, &wanted, &known, &line),
        ));
    }
    None
}

/// The first thing `html!` refuses in one template, and where.
fn refusal(
    file: &str,
    body: TokenStream,
    engine: Option<&str>,
    rust: Option<&HashSet<String>>,
) -> Option<(proc_macro2::Span, String)> {
    let mut parsed = match std::panic::catch_unwind(|| parse(body)) {
        Ok(Ok(parsed)) => parsed,
        Ok(Err(error)) => return Some((error.span, error.msg)),
        // A template this cannot read is the compiler's to judge.
        Err(_) => return None,
    };
    if let Some(rust) = rust
        && let Some(found) = unresolved(file, &parsed, rust)
    {
        return Some(found);
    }
    if let Err(error) = as_compiled(file, &mut parsed) {
        return Some((error.span, error.msg));
    }
    let mut seen = HashSet::new();
    for code in &parsed.client_code {
        if !seen.insert((code.kind as u8, code.key.as_str())) {
            continue;
        }
        let compiled = match code.kind {
            ClientKind::Expression => rahti_js::expression(&code.source).map(drop),
            ClientKind::Handler => rahti_js::handler(&code.source).map(drop),
            ClientKind::Script => rahti_js::component_script(&code.source).map(drop),
        };
        if let Err(error) = compiled {
            let place = match (error.at, &code.tokens) {
                (Some(at), None) => {
                    rahti_js::place_in_literal(Some(file), code.span, &code.source, at)
                }
                _ => String::new(),
            };
            return Some((
                code.span,
                rahti_js::authoring::not_compiled(code.kind, &error, &place),
            ));
        }
    }
    if let Some((name, code)) = parsed.client_code.iter().find_map(|code| {
        let kind = match code.kind {
            ClientKind::Expression => rahti_js::Code::Expression,
            ClientKind::Handler => rahti_js::Code::Handler,
            ClientKind::Script => rahti_js::Code::Script,
        };
        let (name, _) = rahti_js::hooks::unknown_hooks(kind, &code.source)
            .into_iter()
            .next()?;
        Some((name, code))
    }) {
        return Some((code.span, rahti_js::hooks::refusal(&name, "")));
    }
    // Names are checked where `html!` checks them: in a template holding a
    // script, which every name of its file's markup reads. A template a
    // helper builds reads a script it cannot see.
    if !parsed.has_script {
        return None;
    }
    let read = parsed.client_code.clone();
    let unknown = rahti_js::scope::unknown_under(&read, engine)
        .into_iter()
        .next()?;
    let code = &read[unknown.source];
    // Code written as one literal is placed by its file, line and column,
    // as `html!` places it: a span cannot point inside a literal.
    let line = if code.tokens.is_none() {
        rahti_js::place_in_literal(Some(file), code.span, &code.source, unknown.span.start)
    } else {
        String::new()
    };
    Some((
        code.span,
        rahti_js::authoring::unknown_name(unknown.place, &unknown.name, &unknown.known, &line),
    ))
}

/// A mark for the text of a source file: the same text gives the same mark
/// in every build of the tools, which is all that is asked of it. A patch
/// carries the mark of the file it was made from, and `status` compares it
/// with the file's mark now.
pub fn source_mark(text: &str) -> String {
    // FNV-1a, 64 bits.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The patch that turns the templates of `file` as `compiled` into the ones
/// in `edited`, or why the edit needs a build.
///
/// `file` is the path the build names the file by, `src/app/page.rs`. A
/// patch always describes the whole file against what was compiled, so
/// sending one replaces the patch before it, and a file put back as it was
/// compiled gives a patch with no edits.
pub fn plan(file: &str, compiled: &str, edited: &str) -> Result<Value, String> {
    // The compiler reads a line that ends in a carriage return and a line
    // feed as one that ends in a line feed, also inside a string, so the
    // markup it compiled has no carriage return a file written that way has.
    let read = |source: &str| {
        TokenStream::from_str(&source.replace("\r\n", "\n"))
            .map_err(|error| format!("{file} is not Rust: {error}"))
    };
    let (before, after) = (read(compiled)?, read(edited)?);

    let rust = |tokens: &TokenStream| {
        let mut text = String::new();
        written(without_templates(tokens.clone()), &mut text);
        text
    };
    if rust(&before) != rust(&after) {
        return Err("Rust outside the templates changed".to_string());
    }

    let (mut was, mut is) = (Vec::new(), Vec::new());
    invocations(before, &mut was);
    invocations(after, &mut is);
    if was.len() != is.len() {
        return Err("a template was added or removed".to_string());
    }

    let mut templates = Vec::new();
    let mut client = Vec::new();
    let mut origins = Vec::new();
    let (old_lines, new_lines): (Vec<&str>, Vec<&str>) =
        (compiled.lines().collect(), edited.lines().collect());
    for (was, is) in was.into_iter().zip(is) {
        let (line, column) = (was.line, was.column);
        // Where a refusal points: the first line of this template the edit
        // changed, in the file as it reads now.
        let at = changed_line(&old_lines[line.saturating_sub(1)..], &new_lines, is.line);
        let (was, is) = (template(file, was.body)?, template(file, is.body)?);
        origins.extend(code_origins(&was.client, &is.client, line));
        if was.parts.len() != is.parts.len() {
            return Err(format!("line {at}: a value or a component changed"));
        }
        let markup: Vec<&str> = was
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Fixed(markup) => Some(markup.as_str()),
                Part::Value(_) => None,
            })
            .collect();
        let mut edits = Vec::new();
        for pair in was.parts.iter().zip(&is.parts) {
            match pair {
                (Part::Fixed(old), Part::Fixed(new)) if old != new => {
                    edits.push(edit(old, new, &markup).map_err(|why| format!("line {at}: {why}"))?);
                }
                (Part::Fixed(_), Part::Fixed(_)) => {}
                (Part::Value(old), Part::Value(new)) if old == new => {}
                _ => return Err(format!("line {at}: a value or a component changed")),
            }
        }
        added_client_code(&was.client, &is.client, &mut client)
            .map_err(|why| format!("line {at}: {why}"))?;
        if !edits.is_empty() {
            templates.push(json!({ "line": line, "column": column, "edits": edits }));
        }
    }
    Ok(json!({
        "file": file,
        "source": source_mark(edited),
        "templates": templates,
        "client": client,
        "origins": origins,
    }))
}

/// Where each piece of client code `now` carries is written, and the line
/// the build compiled it at: its own line in `compiled`, or `opened`, the
/// line of the template, for code the edit added. The server places a
/// browser error on these lines.
fn code_origins(compiled: &[ClientSource], now: &[ClientSource], opened: usize) -> Vec<Value> {
    now.iter()
        .map(|code| {
            let was = compiled
                .iter()
                .find(|old| old.kind == code.kind && old.key == code.key)
                .map_or(opened, |old| old.span.start().line);
            let mut origin = json!({
                "kind": kind_name(code.kind),
                "key": code.key,
                "line": code.span.start().line,
                "was": was,
            });
            if let Some(attribute) = &code.attribute {
                origin["attribute"] = json!(attribute);
            }
            origin
        })
        .collect()
}

fn kind_name(kind: ClientKind) -> &'static str {
    match kind {
        ClientKind::Expression => "expression",
        ClientKind::Handler => "handler",
        ClientKind::Script => "script",
    }
}

#[cfg(test)]
#[path = "tests/hot.rs"]
mod tests;
