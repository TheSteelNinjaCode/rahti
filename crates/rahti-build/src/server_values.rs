//! What a template's `@{…}` server value is, read from the Rust around it.
//!
//! A script takes server values — `const rows = @{Json(&rows)};` — and a type
//! checker that does not know what `rows` is can say nothing about anything
//! made from it. The compiler knows, but a build script cannot ask it. So
//! this reads the function the template is written in and answers only when
//! the source leaves no room for doubt:
//!
//! ```ignore
//! pub async fn page(session: Session) -> Result<Html> {        // a parameter
//!     let limit: u32 = 20;                                      // a declared type
//!     let rows = projects::list(&session.id).await?;            // a function's return type
//!     let filter = Filter { open: true };                       // a struct written out
//!     let (cards, total): (Vec<Card>, u64) = tokio::try_join!(…)?;   // a declared tuple
//!     html! { … <script>r##" const rows = @{Json(&rows)}; "##</script> … }
//! }
//! ```
//!
//! Everything else is left open rather than guessed: a value from a method
//! call, an iterator chain, a field, a pattern, or a name the function binds
//! more than once — a closure's parameter or an `if let` of the same name
//! would make the outer binding the wrong one. A script that is not written
//! directly in a function's own template, such as one inside a closure the
//! template calls, has no values typed at all.
//!
//! An open value is `any` to the checker. `html!` still checks the fields
//! read off it at compile time (see `rahti::shape`).

use crate::shapes::{Direction, Scope, Shape, Status};
use proc_macro2::{TokenStream, TokenTree};
use std::collections::HashMap;
use syn::visit::{self, Visit};
use syn::{Expr, FnArg, Lit, Pat, Stmt, Type};

/// How one name of a function is bound.
#[derive(Clone)]
enum Binding {
    /// `name: T`, as a parameter or a `let`.
    Typed(Box<Type>),
    /// `let name = path(…)`, with the `.await` and `?`s written after it.
    Call {
        path: syn::Path,
        awaited: bool,
        tried: usize,
    },
    /// `let name = 20;`
    Literal(&'static str),
}

/// The names a script's server values can be read from: each one the
/// enclosing function binds exactly once, with the line it is bound on.
#[derive(Clone, Default)]
pub struct Context {
    /// The function the template is written in: a component's own name.
    pub function: String,
    bindings: HashMap<String, (usize, Binding)>,
}

/// The context of every script written directly in a function's own
/// template, by where the script's string literal starts: `(line, column)`,
/// as `proc_macro2` counts them.
pub fn contexts(source: &str) -> HashMap<(usize, usize), Context> {
    let mut functions = Functions::default();
    if let Ok(file) = syn::parse_file(source) {
        functions.visit_file(&file);
    }
    functions.found
}

#[derive(Default)]
struct Functions {
    found: HashMap<(usize, usize), Context>,
}

impl Functions {
    fn function(&mut self, signature: &syn::Signature, block: &syn::Block) {
        let mut body = Body::default();
        body.visit_block(block);
        if body.scripts.is_empty() {
            return;
        }
        let mut bound: HashMap<String, (usize, Binding)> = HashMap::new();
        for input in &signature.inputs {
            let FnArg::Typed(input) = input else {
                continue;
            };
            if let Pat::Ident(pattern) = &*input.pat {
                let name = pattern.ident.to_string();
                *body.counts.entry(name.clone()).or_default() += 1;
                bound.insert(name, (0, Binding::Typed(input.ty.clone())));
            }
        }
        for statement in &block.stmts {
            let Stmt::Local(local) = statement else {
                continue;
            };
            let line = local.let_token.span.start().line;
            let (name, binding) = match &local.pat {
                Pat::Type(typed) => match (&*typed.pat, &*typed.ty) {
                    (Pat::Ident(pattern), _) => (
                        pattern.ident.to_string(),
                        Some(Binding::Typed(typed.ty.clone())),
                    ),
                    // `let (rows, total): (Vec<Row>, u64) = …;`
                    (Pat::Tuple(names), Type::Tuple(types))
                        if names.elems.len() == types.elems.len() =>
                    {
                        for (name, ty) in names.elems.iter().zip(&types.elems) {
                            if let Pat::Ident(pattern) = name {
                                bound.insert(
                                    pattern.ident.to_string(),
                                    (line, Binding::Typed(Box::new(ty.clone()))),
                                );
                            }
                        }
                        continue;
                    }
                    _ => continue,
                },
                Pat::Ident(pattern) => (
                    pattern.ident.to_string(),
                    local.init.as_ref().and_then(|init| initial(&init.expr)),
                ),
                _ => continue,
            };
            if let Some(binding) = binding {
                bound.insert(name, (line, binding));
            }
        }
        bound.retain(|name, _| body.counts.get(name) == Some(&1));
        let context = Context {
            function: signature.ident.to_string(),
            bindings: bound,
        };
        for script in body.scripts {
            self.found.insert(script, context.clone());
        }
    }
}

impl<'ast> Visit<'ast> for Functions {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.function(&item.sig, &item.block);
        // A function written inside this one answers for its own scripts.
        visit::visit_item_fn(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.function(&item.sig, &item.block);
        visit::visit_impl_item_fn(self, item);
    }
}

/// Every name a function body binds, and the scripts written directly in a
/// macro of its own.
#[derive(Default)]
struct Body {
    counts: HashMap<String, usize>,
    scripts: Vec<(usize, usize)>,
}

impl<'ast> Visit<'ast> for Body {
    fn visit_pat_ident(&mut self, pattern: &'ast syn::PatIdent) {
        *self.counts.entry(pattern.ident.to_string()).or_default() += 1;
        visit::visit_pat_ident(self, pattern);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        direct_scripts(invocation.tokens.clone(), &mut self.scripts);
    }
}

/// The scripts a template holds itself, not the ones inside a `@{…}` of it:
/// Rust written there can bind names this cannot see.
fn direct_scripts(tokens: TokenStream, out: &mut Vec<(usize, usize)>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        let TokenTree::Literal(literal) = tree else {
            continue;
        };
        if at >= 3
            && matches!(&trees[at - 3], TokenTree::Punct(p) if p.as_char() == '<')
            && matches!(&trees[at - 2], TokenTree::Ident(i) if i == "script")
            && matches!(&trees[at - 1], TokenTree::Punct(p) if p.as_char() == '>')
        {
            let start = literal.span().start();
            out.push((start.line, start.column));
        }
    }
}

/// What `let name = <expr>;` says about `name`, when it says it plainly.
fn initial(expr: &Expr) -> Option<Binding> {
    let mut expr = expr;
    let mut tried = 0;
    let mut awaited = false;
    loop {
        expr = match expr {
            // `f()?.await` awaits what the `?` left, which is not `f`'s future.
            Expr::Try(inner) if !awaited => {
                tried += 1;
                &inner.expr
            }
            Expr::Await(inner) if !awaited => {
                awaited = true;
                &inner.base
            }
            Expr::Paren(inner) => &inner.expr,
            Expr::Group(inner) => &inner.expr,
            _ => break,
        };
    }
    match expr {
        Expr::Call(call) => match &*call.func {
            Expr::Path(function) if function.qself.is_none() => Some(Binding::Call {
                path: function.path.clone(),
                awaited,
                tried,
            }),
            _ => None,
        },
        Expr::Struct(written) if tried == 0 && !awaited && written.qself.is_none() => {
            let path = &written.path;
            Some(Binding::Typed(Box::new(syn::parse_quote!(#path))))
        }
        Expr::Lit(literal) if tried == 0 && !awaited => match &literal.lit {
            Lit::Str(_) => Some(Binding::Literal("string")),
            Lit::Int(_) | Lit::Float(_) => Some(Binding::Literal("number")),
            Lit::Bool(_) => Some(Binding::Literal("boolean")),
            _ => None,
        },
        _ => None,
    }
}

/// The JSON one `@{…}` of a script is, as a TypeScript type: `Some` only for
/// `name`, `&name`, `Json(name)` and `Json(&name)` where the context knows
/// `name` and it is bound above `line`.
pub fn slot_type(
    expression: &str,
    line: usize,
    context: &Context,
    scope: &mut Scope,
) -> Option<String> {
    let parsed = syn::parse_str::<Expr>(expression).ok()?;
    let mut expr = &parsed;
    if let Expr::Call(call) = expr
        && let Expr::Path(function) = &*call.func
        && function.path.is_ident("Json")
        && call.args.len() == 1
    {
        expr = &call.args[0];
    }
    loop {
        expr = match expr {
            Expr::Reference(inner) => &inner.expr,
            Expr::Paren(inner) => &inner.expr,
            _ => break,
        };
    }
    let Expr::Path(name) = expr else {
        return None;
    };
    let name = name.path.get_ident()?.to_string();
    let (bound_on, binding) = context.bindings.get(&name)?;
    if *bound_on >= line {
        return None;
    }
    let shape = match binding {
        Binding::Typed(ty) => scope.shape(ty, Direction::Send),
        Binding::Call {
            path,
            awaited,
            tried,
        } => scope.call_shape(path, *awaited, *tried)?,
        Binding::Literal(ty) => Shape {
            typescript: ty.to_string(),
            status: Status::Resolved,
        },
    };
    match shape.status {
        Status::Resolved | Status::Partial => Some(open(&shape.typescript)),
        Status::Unresolved | Status::Dynamic => None,
    }
}

/// Each server value of the file's scripts whose struct the file declares
/// private, as `(line, index, struct)`: the line the script's string starts
/// on, which of its `@{…}` values, counted from zero, and the struct.
///
/// `html!` checks the fields a script reads off a server value against the
/// value's struct, through code generated beside the routes, which cannot
/// name a struct private to a page or component. Such a value is read
/// unchecked, and `html!` says so at the script (see `rahti::shape`). A
/// value's struct is found as [`slot_type`] finds its type — through `&`,
/// `Vec`, `Option`, `Box`, a slice and an array, and through `Result` for a
/// call of a function the file declares.
pub fn private_values(source: &str) -> Vec<(usize, usize, String)> {
    let source = source.trim_start_matches('\u{feff}');
    let Ok(file) = syn::parse_file(source) else {
        return Vec::new();
    };
    let mut declared = Declared::default();
    declared.visit_file(&file);
    if declared.private.is_empty() {
        return Vec::new();
    }
    let Ok(tokens) = source.parse::<TokenStream>() else {
        return Vec::new();
    };
    let contexts = contexts(source);
    let mut literals = Vec::new();
    crate::template_scripts::literals(tokens, &mut literals);
    let mut out = Vec::new();
    for literal in literals {
        let (Some(context), Some(body)) = (
            contexts.get(&(literal.line, literal.column)),
            crate::template_scripts::body_of(&literal.text),
        ) else {
            continue;
        };
        for (index, expression) in crate::template_scripts::server_values(&body)
            .iter()
            .enumerate()
        {
            let Some(name) = bound_name(expression) else {
                continue;
            };
            let Some((bound_on, binding)) = context.bindings.get(&name) else {
                continue;
            };
            if *bound_on >= literal.line {
                continue;
            }
            let ty = match binding {
                Binding::Typed(ty) => Some(&**ty),
                Binding::Call { path, .. } => path
                    .get_ident()
                    .and_then(|function| declared.returns.get(&function.to_string())),
                Binding::Literal(_) => None,
            };
            if let Some(name) = ty.and_then(core_struct)
                && declared.private.contains(&name)
            {
                out.push((literal.line, index, name));
            }
        }
    }
    out
}

/// The name a server value is written with: `name`, `&name`, `Json(name)`
/// or `Json(&name)`.
fn bound_name(expression: &str) -> Option<String> {
    let parsed = syn::parse_str::<Expr>(expression).ok()?;
    let mut expr = &parsed;
    if let Expr::Call(call) = expr
        && let Expr::Path(function) = &*call.func
        && function.path.is_ident("Json")
        && call.args.len() == 1
    {
        expr = &call.args[0];
    }
    while let Expr::Reference(inner) = expr {
        expr = &inner.expr;
    }
    let Expr::Path(name) = expr else {
        return None;
    };
    Some(name.path.get_ident()?.to_string())
}

/// The struct a type holds its data in: `Row` for `&[Row]`,
/// `Vec<Option<Row>>` or `Result<Vec<Row>>`.
fn core_struct(ty: &Type) -> Option<String> {
    match ty {
        Type::Reference(inner) => core_struct(&inner.elem),
        Type::Slice(inner) => core_struct(&inner.elem),
        Type::Array(inner) => core_struct(&inner.elem),
        Type::Paren(inner) => core_struct(&inner.elem),
        Type::Path(path) if path.qself.is_none() => {
            let last = path.path.segments.last()?;
            let wrapper = matches!(
                last.ident.to_string().as_str(),
                "Vec" | "Option" | "Box" | "Result"
            );
            if wrapper {
                let syn::PathArguments::AngleBracketed(arguments) = &last.arguments else {
                    return None;
                };
                return arguments.args.iter().find_map(|argument| match argument {
                    syn::GenericArgument::Type(inner) => core_struct(inner),
                    _ => None,
                });
            }
            (path.path.segments.len() == 1 && last.arguments.is_empty())
                .then(|| last.ident.to_string())
        }
        _ => None,
    }
}

/// The structs a file declares that code generated beside the routes cannot
/// name — neither `pub` nor `pub(crate)` — and that serialize; and what
/// each function it declares returns.
#[derive(Default)]
struct Declared {
    private: std::collections::HashSet<String>,
    returns: HashMap<String, Type>,
}

impl<'ast> Visit<'ast> for Declared {
    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let reachable = match &item.vis {
            syn::Visibility::Public(_) => true,
            syn::Visibility::Restricted(restricted) => restricted.path.is_ident("crate"),
            syn::Visibility::Inherited => false,
        };
        let serializes = item.attrs.iter().any(|attr| {
            attr.path().is_ident("derive")
                && attr.meta.require_list().is_ok_and(|list| {
                    list.tokens.clone().into_iter().any(
                        |token| matches!(&token, TokenTree::Ident(name) if name == "Serialize"),
                    )
                })
        });
        if !reachable && serializes && item.generics.params.is_empty() {
            self.private.insert(item.ident.to_string());
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if let syn::ReturnType::Type(_, ty) = &item.sig.output {
            self.returns
                .insert(item.sig.ident.to_string(), (**ty).clone());
        }
        visit::visit_item_fn(self, item);
    }
}

/// A shape for a checker: a part the build could not follow is `unknown` in
/// the manifest, which says so to a reader, and `any` here, because
/// `unknown` would refuse every read of a value that is merely undescribed.
pub fn open(shape: &str) -> String {
    let mut out = String::with_capacity(shape.len());
    let mut rest = shape;
    while let Some(at) = rest.find("unknown") {
        let before = rest[..at].trim_end().chars().next_back();
        let after = &rest[at + "unknown".len()..];
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
        let starts_a_type =
            before.is_none_or(|c| matches!(c, ':' | '|' | '&' | '<' | '[' | '(' | ',' | '='));
        let is_whole = !rest[..at].chars().next_back().is_some_and(word)
            && !after.starts_with(word)
            // `unknown: T` and `unknown?: T` are a field of that name.
            && !after.trim_start().starts_with([':', '?']);
        out.push_str(&rest[..at]);
        out.push_str(if starts_a_type && is_whole {
            "any"
        } else {
            "unknown"
        });
        rest = after;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "tests/server_values.rs"]
mod tests;
