//! What a template's `@{…}` server value is, read from the Rust around it.
//!
//! A script takes server values — `const rows = @{rows};` — and a type
//! checker that does not know what `rows` is can say nothing about anything
//! made from it. The compiler knows, but a build script cannot ask it. So
//! this reads the function the template is written in and answers only when
//! the source leaves no room for doubt:
//!
//! ```ignore
//! pub async fn page(session: Session, Path(id): Path<i32>) -> Result<Html> {   // a parameter, an extractor
//!     let limit: u32 = 20;                                      // a declared type
//!     let rows = projects::list(&session.id).await?;            // a function's return type
//!     let filter = Filter { open: true };                       // a struct written out
//!     let (cards, total): (Vec<Card>, u64) = tokio::try_join!(…)?;   // a declared tuple
//!     let Some(first) = projects::first(&session.id).await? else { … };   // what the `Option` holds
//!     let admin = rahti::authorization::allows("projects.manage");       // a Rahti function
//!     html! { … <script>r##" const rows = @{rows}; "##</script> … }
//! }
//! ```
//!
//! A name the function's own body binds again, `let id = parse(&id)?;` after
//! `Path(id)`, is the last of those bindings above the template, as Rust
//! reads it.
//!
//! Everything else is left open rather than guessed: a value from a method
//! call, an iterator chain, a field, a pattern, or a name that is also bound
//! inside a block, a closure or a pattern — a closure's parameter or an
//! `if let` of the same name would make the outer binding the wrong one. A
//! script that is not written directly in a function's own template, such as
//! one inside a closure the template calls, has no values typed at all.
//!
//! An open value is `any` to the checker. `html!` still checks the fields
//! read off it at compile time (see `rahti::shape`). Each one is reported
//! with why it is open ([`Open`]): the line its name is bound on and which of
//! the forms above that binding is not, so its `let` can be given a type.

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

/// What one parameter or `let` of a function's own body says a name is: the
/// binding, or the form it is written in when that form states no type.
type Stated = Result<Binding, &'static str>;

/// The names a script's server values can be read from: what the enclosing
/// function's parameters and the `let`s of its own body bind, with the line
/// each is bound on.
#[derive(Clone, Default)]
pub struct Context {
    /// The function the template is written in: a component's own name.
    pub function: String,
    /// Each parameter (line 0) and `let` of the function's own body that
    /// binds a name, in the order written.
    own: HashMap<String, Vec<(usize, Stated)>>,
    /// Every line the function binds each name on, a parameter's included
    /// and so is a binding inside a block, a closure or a pattern.
    lines: HashMap<String, Vec<usize>>,
    /// The names the file brings in from `rahti` with `use`, each with the
    /// path it stands for.
    imports: std::sync::Arc<HashMap<String, Vec<String>>>,
    /// For a `#[component]`, each parameter but `children`, with its type:
    /// a client component's props, as `pp.props` holds them.
    props: Option<Vec<(String, Box<Type>)>>,
}

/// What a parameter written as a pattern is called in [`Context::untyped`].
const PARAMETER_PATTERN: &str = "a parameter pattern";

/// Why a server value has no type, for the report of a check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    /// The name the value is written with, when it is one.
    pub name: Option<String>,
    /// The line of the binding the template reads, when that is certain.
    pub bound_line: Option<usize>,
    /// What keeps the value open and what to write, as one sentence.
    pub reason: String,
    /// The script is not written in a function's own template, so no `let`
    /// can type its values: the script is what has to move.
    pub unplaced: bool,
}

impl Context {
    /// Whether the function is a `#[component]` that takes a prop.
    pub fn has_props(&self) -> bool {
        self.props.as_ref().is_some_and(|props| !props.is_empty())
    }

    /// The props a client component's script reads, as a TypeScript object
    /// type: each parameter of the `#[component]` function but `children`,
    /// under the name `pp.props` holds it (`start_count` is `startCount`),
    /// and no other. `None` for a function that is not a component.
    ///
    /// - a value the server knows is the JSON its type serializes to;
    /// - a `Prop<T>` is `T`, the value the writer works out;
    /// - a `Callback<T>` is a function of the values `T` names;
    /// - in an `Option`, a `Prop` or a `Callback` is one a tag may leave out,
    ///   `name?:`.
    ///
    /// A type the build cannot read is `any`.
    pub fn props_type(&self, scope: &mut Scope) -> Option<String> {
        let props = self.props.as_ref()?;
        let mut fields: Vec<String> = props
            .iter()
            .map(|(name, ty)| {
                let name = prop_name(name);
                let ty: &Type = ty;
                let (ty, optional) = match option_inner(ty) {
                    Some(inner) if binding_inner(inner).is_some() => (inner, "?"),
                    _ => (ty, ""),
                };
                if let Some(arguments) = callback_arguments(ty) {
                    let parameters = callback_parameters(&arguments, scope);
                    return format!("{name}{optional}: ({parameters}) => void");
                }
                let ty = binding_inner(ty).unwrap_or(ty);
                let shape = scope.shape(ty, Direction::Send);
                let typescript = match shape.status {
                    Status::Resolved | Status::Partial => self::open(&shape.typescript),
                    Status::Unresolved | Status::Dynamic => "any".to_string(),
                };
                format!("{name}{optional}: {typescript}")
            })
            .collect();
        // Each other `@{…}` of the markup, worked out per tag.
        fields.push("[value: `rahtiValue${number}`]: any".to_string());
        Some(format!("{{ {} }}", fields.join("; ")))
    }

    /// The binding of `name` a template on `line` reads: the last one the
    /// function's own body states above it. `Err` says why that is not
    /// certain, or that the name is bound below.
    fn read(&self, name: &str, line: usize) -> Result<(usize, &Stated), Open> {
        let open = |bound_line: Option<usize>, reason: String| Open {
            name: Some(name.to_string()),
            bound_line,
            reason,
            unplaced: false,
        };
        let lines = self.lines.get(name).map_or(&[][..], Vec::as_slice);
        let own = self.own.get(name).map_or(&[][..], Vec::as_slice);
        if lines.len() != own.len() {
            // Some binding is inside a block, a closure or a pattern.
            return Err(match lines {
                [bound] => open(
                    Some(*bound),
                    format!(
                        "`{name}` is bound on line {bound} inside a block, closure or pattern, \
                         not by a `let` of the function's own body: bind it there, \
                         `let {name}: Type = …;`"
                    ),
                ),
                _ => {
                    let mut sorted = lines.to_vec();
                    sorted.sort_unstable();
                    sorted.dedup();
                    let listed: Vec<String> = sorted.iter().map(usize::to_string).collect();
                    open(
                        None,
                        format!(
                            "`{name}` is bound {} times in this function (lines {}), and not \
                             every one is a `let` of the function's own body (one is inside a \
                             block, a closure or a pattern), so which one the template reads is \
                             not certain: rename the inner one",
                            lines.len(),
                            listed.join(", ")
                        ),
                    )
                }
            });
        }
        match own.iter().rev().find(|(bound, _)| *bound < line) {
            Some((bound, stated)) => Ok((*bound, stated)),
            None => Err(match own.first() {
                Some((bound, _)) => open(
                    Some(*bound),
                    format!(
                        "`{name}` is bound on line {bound}, below the template: bind it above \
                         the template"
                    ),
                ),
                None => open(
                    None,
                    format!(
                        "`{name}` is not bound in this function (a constant, a static or an \
                         item from outside it): bind it above the template, \
                         `let value: Type = {name};`, and write `@{{value}}`"
                    ),
                ),
            }),
        }
    }
}

/// The context of every script written directly in a function's own
/// template, by where the script's string literal starts: `(line, column)`,
/// as `proc_macro2` counts them.
pub fn contexts(source: &str) -> HashMap<(usize, usize), Context> {
    let mut functions = Functions::default();
    if let Ok(file) = syn::parse_file(source) {
        let mut imports = HashMap::new();
        for item in &file.items {
            if let syn::Item::Use(item) = item {
                imported(&item.tree, &mut Vec::new(), &mut imports);
            }
        }
        functions.imports = std::sync::Arc::new(imports);
        functions.visit_file(&file);
    }
    functions.found
}

/// The names a `use` of `rahti` brings in, through the application's
/// re-export or the crate itself: `use crate::rahti::authorization::allows;`
/// is `allows`, and `use crate::rahti::authorization;` is `authorization`.
fn imported(tree: &syn::UseTree, prefix: &mut Vec<String>, out: &mut HashMap<String, Vec<String>>) {
    let from_rahti = |prefix: &[String]| prefix.first().is_some_and(|first| first == "rahti");
    match tree {
        // `crate::rahti` is `rahti`, re-exported by the application's root.
        syn::UseTree::Path(path) if prefix.is_empty() && path.ident == "crate" => {
            imported(&path.tree, prefix, out);
        }
        syn::UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            imported(&path.tree, prefix, out);
            prefix.pop();
        }
        syn::UseTree::Group(group) => {
            for tree in &group.items {
                imported(tree, prefix, out);
            }
        }
        syn::UseTree::Name(name) if from_rahti(prefix) => {
            let mut path = prefix.clone();
            path.push(name.ident.to_string());
            out.insert(name.ident.to_string(), path);
        }
        syn::UseTree::Rename(rename) if from_rahti(prefix) => {
            let mut path = prefix.clone();
            path.push(rename.ident.to_string());
            out.insert(rename.rename.to_string(), path);
        }
        _ => {}
    }
}

/// What a function of `rahti` returns as JSON, for the ones a page binds a
/// server value from. The build reads this crate's source and not Rahti's,
/// so these are written down; a test holds each to its signature.
pub(crate) const RAHTI_FUNCTIONS: &[(&str, &str)] = &[
    ("rahti::authorization::allows", "boolean"),
    ("rahti::authorization::allows_resource", "boolean"),
    ("rahti::auth::is_authenticated", "boolean"),
    ("rahti::asset", "string"),
    ("rahti::app_url", "string | null"),
    ("rahti::i18n::t", "string"),
    ("rahti::i18n::t_with", "string"),
    ("rahti::i18n::localized_path", "string"),
    ("rahti::i18n::scoped_path", "string"),
];

/// The JSON a call of a Rahti function is, when `path` names one of
/// [`RAHTI_FUNCTIONS`] in full or through a `use` of the file.
fn rahti_call(path: &syn::Path, imports: &HashMap<String, Vec<String>>) -> Option<&'static str> {
    let mut segments: Vec<String> = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    if segments.len() > 1 && segments[0] == "crate" && segments[1] == "rahti" {
        segments.remove(0);
    }
    if let Some(full) = segments.first().and_then(|first| imports.get(first)) {
        segments.splice(0..1, full.iter().cloned());
    }
    let written = segments.join("::");
    RAHTI_FUNCTIONS
        .iter()
        .find(|(name, _)| *name == written)
        .map(|(_, ty)| *ty)
}

#[derive(Default)]
struct Functions {
    found: HashMap<(usize, usize), Context>,
    imports: std::sync::Arc<HashMap<String, Vec<String>>>,
}

impl Functions {
    fn function(&mut self, signature: &syn::Signature, block: &syn::Block, component: bool) {
        let mut body = Body::default();
        body.visit_block(block);
        // A component with no script still has props, which its markup and
        // its tags are checked against: it answers where its template starts.
        if body.scripts.is_empty() {
            let (true, [template]) = (component, body.templates.as_slice()) else {
                return;
            };
            body.scripts.push(*template);
        }
        let mut own: HashMap<String, Vec<(usize, Stated)>> = HashMap::new();
        let mut state = |name: String, line: usize, stated: Stated| {
            own.entry(name).or_default().push((line, stated));
        };
        for input in &signature.inputs {
            let FnArg::Typed(input) = input else {
                continue;
            };
            // A parameter is bound above every line of the body: line 0.
            if let Pat::Ident(pattern) = &*input.pat {
                let name = pattern.ident.to_string();
                let line = pattern.ident.span().start().line;
                body.lines.entry(name.clone()).or_default().push(line);
                state(name, 0, Ok(Binding::Typed(input.ty.clone())));
            } else if let Some(typed) = extracted(&input.pat, &input.ty) {
                // `Path(id): Path<i32>` says what `id` is.
                for (name, line, ty) in typed {
                    body.lines.entry(name.clone()).or_default().push(line);
                    state(name, 0, Ok(Binding::Typed(Box::new(ty))));
                }
            } else {
                for (name, line) in names(&input.pat) {
                    body.lines.entry(name.clone()).or_default().push(line);
                    state(name, 0, Err(PARAMETER_PATTERN));
                }
            }
        }
        drop(state);
        for statement in &block.stmts {
            let Stmt::Local(local) = statement else {
                continue;
            };
            let line = local.let_token.span.start().line;
            let mut state = |name: String, stated: Stated| {
                own.entry(name).or_default().push((line, stated));
            };
            let unstated = |local: &syn::Local| {
                local
                    .init
                    .as_ref()
                    .map_or("a `let` with no value", |init| form(&init.expr))
            };
            match &local.pat {
                Pat::Type(typed) => match (&*typed.pat, &*typed.ty) {
                    (Pat::Ident(pattern), _) if pattern.subpat.is_none() => {
                        state(
                            pattern.ident.to_string(),
                            Ok(Binding::Typed(typed.ty.clone())),
                        );
                    }
                    // `let (rows, total): (Vec<Row>, u64) = …;`
                    (Pat::Tuple(tuple), Type::Tuple(types))
                        if tuple.elems.len() == types.elems.len() =>
                    {
                        for (element, ty) in tuple.elems.iter().zip(&types.elems) {
                            match element {
                                Pat::Ident(pattern) if pattern.subpat.is_none() => state(
                                    pattern.ident.to_string(),
                                    Ok(Binding::Typed(Box::new(ty.clone()))),
                                ),
                                nested => {
                                    for name in all_names(nested) {
                                        state(name, Err("a pattern inside a typed tuple"));
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        for name in all_names(&local.pat) {
                            state(
                                name,
                                Err("a pattern whose declared type is not a tuple of its names"),
                            );
                        }
                    }
                },
                Pat::Ident(pattern) if pattern.subpat.is_none() => {
                    let stated = local
                        .init
                        .as_ref()
                        .and_then(|init| initial(&init.expr))
                        .ok_or_else(|| unstated(local));
                    state(pattern.ident.to_string(), stated);
                }
                // `let Some(row) = find(id).await? else { … };`
                pattern => match (unwrapped(pattern), &local.init) {
                    (Some(name), Some(init)) if init.diverge.is_some() => {
                        let held = held(&init.expr, &own).ok_or_else(|| unstated(local));
                        own.entry(name).or_default().push((line, held));
                    }
                    _ => {
                        for name in all_names(&local.pat) {
                            state(name, Err("a pattern with no declared type"));
                        }
                    }
                },
            }
        }
        let props = component.then(|| {
            signature
                .inputs
                .iter()
                .filter_map(|input| match input {
                    FnArg::Typed(input) => match &*input.pat {
                        Pat::Ident(pattern) if pattern.ident != "children" => {
                            Some((pattern.ident.to_string(), input.ty.clone()))
                        }
                        _ => None,
                    },
                    FnArg::Receiver(_) => None,
                })
                .collect()
        });
        let context = Context {
            function: signature.ident.to_string(),
            own,
            lines: body.lines,
            imports: self.imports.clone(),
            props,
        };
        for script in body.scripts {
            self.found.insert(script, context.clone());
        }
    }
}

impl<'ast> Visit<'ast> for Functions {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        let component = crate::components::is_component(item);
        self.function(&item.sig, &item.block, component);
        // A function written inside this one answers for its own scripts.
        visit::visit_item_fn(self, item);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.function(&item.sig, &item.block, false);
        visit::visit_impl_item_fn(self, item);
    }
}

/// Every name a function body binds, with each line it binds it on, and the
/// scripts written directly in a macro of its own.
#[derive(Default)]
struct Body {
    lines: HashMap<String, Vec<usize>>,
    scripts: Vec<(usize, usize)>,
    /// Where each `html!` it writes directly starts: its first token.
    templates: Vec<(usize, usize)>,
}

impl<'ast> Visit<'ast> for Body {
    fn visit_pat_ident(&mut self, pattern: &'ast syn::PatIdent) {
        self.lines
            .entry(pattern.ident.to_string())
            .or_default()
            .push(pattern.ident.span().start().line);
        visit::visit_pat_ident(self, pattern);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        direct_scripts(invocation.tokens.clone(), &mut self.scripts);
        if invocation.path.is_ident("html")
            && let Some(first) = invocation.tokens.clone().into_iter().next()
        {
            let start = first.span().start();
            self.templates.push((start.line, start.column));
        }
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

/// The names an extractor's pattern binds with the type each one has:
/// `Path(id): Path<i32>` is `id: i32`, and `Path((team, id)): Path<(String,
/// i32)>` is one name per element. `None` for any other pattern.
fn extracted(pattern: &Pat, ty: &Type) -> Option<Vec<(String, usize, Type)>> {
    let Pat::TupleStruct(pattern) = pattern else {
        return None;
    };
    let Type::Path(ty) = ty else {
        return None;
    };
    let wrapper = ty.path.segments.last()?;
    if pattern.qself.is_some()
        || pattern.path.segments.last()?.ident != wrapper.ident
        || pattern.elems.len() != 1
    {
        return None;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &wrapper.arguments else {
        return None;
    };
    let mut types = arguments.args.iter().filter_map(|argument| match argument {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    });
    let (inner, None) = (types.next()?, types.next()) else {
        return None;
    };
    let named = |pattern: &Pat, ty: &Type| match pattern {
        Pat::Ident(name) if name.subpat.is_none() => Some((
            name.ident.to_string(),
            name.ident.span().start().line,
            ty.clone(),
        )),
        _ => None,
    };
    match (&pattern.elems[0], inner) {
        (Pat::Tuple(names), Type::Tuple(types)) if names.elems.len() == types.elems.len() => names
            .elems
            .iter()
            .zip(&types.elems)
            .map(|(name, ty)| named(name, ty))
            .collect(),
        (name, ty) => Some(vec![named(name, ty)?]),
    }
}

/// The name `Some(name)` or `Ok(name)` binds.
fn unwrapped(pattern: &Pat) -> Option<String> {
    let Pat::TupleStruct(pattern) = pattern else {
        return None;
    };
    let wrapper = pattern.path.get_ident()?;
    if (wrapper != "Some" && wrapper != "Ok") || pattern.elems.len() != 1 {
        return None;
    }
    match &pattern.elems[0] {
        Pat::Ident(name) if name.subpat.is_none() => Some(name.ident.to_string()),
        _ => None,
    }
}

/// What `let Some(name) = <expr> else { … };` says `name` is: what the
/// `Option` or `Result` of a plain call holds, or of a name bound above with
/// a declared type or from such a call.
fn held(expr: &Expr, own: &HashMap<String, Vec<(usize, Stated)>>) -> Option<Binding> {
    let source = match expr {
        Expr::Path(path) => own
            .get(&path.path.get_ident()?.to_string())?
            .last()?
            .1
            .clone()
            .ok()?,
        _ => initial(expr)?,
    };
    match source {
        Binding::Call {
            path,
            awaited,
            tried,
        } => Some(Binding::Call {
            path,
            awaited,
            tried: tried + 1,
        }),
        Binding::Typed(ty) => {
            let Type::Path(wrapper) = &*ty else {
                return None;
            };
            let last = wrapper.path.segments.last()?;
            if last.ident != "Option" && last.ident != "Result" {
                return None;
            }
            let syn::PathArguments::AngleBracketed(arguments) = &last.arguments else {
                return None;
            };
            arguments.args.iter().find_map(|argument| match argument {
                syn::GenericArgument::Type(ty) => Some(Binding::Typed(Box::new(ty.clone()))),
                _ => None,
            })
        }
        Binding::Literal(_) => None,
    }
}

/// The names a pattern binds, each with its line.
fn names(pattern: &Pat) -> Vec<(String, usize)> {
    let mut found = Body::default();
    found.visit_pat(pattern);
    found
        .lines
        .into_iter()
        .filter_map(|(name, lines)| Some((name, *lines.first()?)))
        .collect()
}

/// Each name a pattern binds, once per place it binds it.
fn all_names(pattern: &Pat) -> Vec<String> {
    let mut found = Body::default();
    found.visit_pat(pattern);
    found
        .lines
        .into_iter()
        .flat_map(|(name, lines)| vec![name; lines.len()])
        .collect()
}

/// What a `let`'s value is, when it is none of the forms [`initial`] reads.
fn form(expr: &Expr) -> &'static str {
    let mut expr = expr;
    loop {
        expr = match expr {
            Expr::Try(inner) => &inner.expr,
            Expr::Await(inner) => &inner.base,
            Expr::Paren(inner) => &inner.expr,
            Expr::Group(inner) => &inner.expr,
            _ => break,
        };
    }
    match expr {
        Expr::MethodCall(_) => "a method call",
        Expr::Field(_) => "a field",
        Expr::Macro(_) => "a macro",
        Expr::Call(_) => "a call the build cannot follow to one function's signature",
        Expr::Closure(_) => "a closure",
        Expr::If(_) | Expr::Match(_) | Expr::Block(_) => "a block",
        Expr::Path(_) => "another name",
        Expr::Reference(_) => "a reference",
        Expr::Array(_) | Expr::Tuple(_) => "a list written out",
        _ => "an expression",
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
            Expr::Path(function) if function.qself.is_none() => {
                if tried == 0
                    && !awaited
                    && let Some(lit) = std_call_literal(&function.path)
                {
                    return Some(Binding::Literal(lit));
                }
                Some(Binding::Call {
                    path: function.path.clone(),
                    awaited,
                    tried,
                })
            }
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
        Expr::Macro(mac) if tried == 0 && !awaited => {
            if mac.mac.path.is_ident("format") {
                Some(Binding::Literal("string"))
            } else {
                None
            }
        }
        Expr::Binary(bin) if tried == 0 && !awaited => match bin.op {
            syn::BinOp::Eq(_)
            | syn::BinOp::Ne(_)
            | syn::BinOp::Lt(_)
            | syn::BinOp::Le(_)
            | syn::BinOp::Gt(_)
            | syn::BinOp::Ge(_)
            | syn::BinOp::And(_)
            | syn::BinOp::Or(_) => Some(Binding::Literal("boolean")),
            _ => None,
        },
        Expr::Unary(un) if tried == 0 && !awaited && matches!(un.op, syn::UnOp::Not(_)) => {
            Some(Binding::Literal("boolean"))
        }
        Expr::MethodCall(call) if tried == 0 && !awaited => {
            std_method_literal(&call.method.to_string()).map(Binding::Literal)
        }
        Expr::If(branch) if tried == 0 && !awaited => {
            let then_ty = block_literal(&branch.then_branch)?;
            let (_, else_expr) = branch.else_branch.as_ref()?;
            let else_ty = match &**else_expr {
                Expr::Block(b) => block_literal(&b.block)?,
                other => match initial(other)? {
                    Binding::Literal(lit) => lit,
                    _ => return None,
                },
            };
            (then_ty == else_ty).then_some(Binding::Literal(then_ty))
        }
        _ => None,
    }
}

fn block_literal(block: &syn::Block) -> Option<&'static str> {
    let syn::Stmt::Expr(expr, None) = block.stmts.last()? else {
        return None;
    };
    match initial(expr)? {
        Binding::Literal(lit) => Some(lit),
        _ => None,
    }
}

fn std_call_literal(path: &syn::Path) -> Option<&'static str> {
    let segs: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
    match segs.as_slice() {
        [a, b] if a == "String" && matches!(b.as_str(), "new" | "from") => Some("string"),
        [a, b, c] if a == "std" && b == "string" && c == "String" => None,
        _ => None,
    }
}

fn std_method_literal(method: &str) -> Option<&'static str> {
    match method {
        "is_some" | "is_none" | "is_empty" | "is_ok" | "is_err" | "contains" | "starts_with"
        | "ends_with" => Some("boolean"),
        "to_string" | "to_lowercase" | "to_uppercase" | "trim" | "trim_start" | "trim_end" => {
            Some("string")
        }
        "len" => Some("number"),
        _ => None,
    }
}

/// The name `pp.props` holds a parameter under: `r#type` is `type` and
/// `start_count` is `startCount`, as the runtime reads `start-count`.
fn prop_name(parameter: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in parameter.trim_start_matches("r#").chars() {
        if c == '_' {
            upper = !out.is_empty();
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// The JSON one `@{…}` of a script is, as a TypeScript type: `Ok` only for
/// `name` and `&name` where the context knows
/// `name` and it is bound above `line`. Every other value is open, and the
/// error says why.
pub fn slot_type(
    expression: &str,
    line: usize,
    context: Option<&Context>,
    scope: &mut Scope,
) -> Result<String, Open> {
    let open = |name: Option<&str>, bound_line: Option<usize>, reason: String| Open {
        name: name.map(str::to_string),
        bound_line,
        reason,
        unplaced: false,
    };
    let Some(context) = context else {
        return Err(Open {
            unplaced: true,
            ..open(
                None,
                None,
                "the script is not written directly in a function's own `html!` (it is inside \
                 a closure, a `@{…}` or a `macro_rules!`), so none of its values is typed and no \
                 `let` can type one: move the script into the `html!` of a function written \
                 outside it, such as a component the page calls"
                    .to_string(),
            )
        });
    };
    let Some(name) = bound_name(expression) else {
        return Err(open(
            None,
            None,
            "it is an expression, not `name` or `&name`: bind it \
             above the template, `let value: Type = …;`, and write `@{value}`"
                .to_string(),
        ));
    };
    let name = name.as_str();
    let (bound_on, binding) = match context.read(name, line)? {
        (bound, Ok(binding)) => (bound, binding),
        (_, Err(PARAMETER_PATTERN)) => {
            return Err(open(
                Some(name),
                context
                    .lines
                    .get(name)
                    .and_then(|lines| lines.first().copied()),
                format!(
                    "`{name}` is bound by a parameter pattern, which types the pattern and not \
                     the name: write `let {name}: Type = {name};` above the template"
                ),
            ));
        }
        (bound, Err(form)) => {
            return Err(open(
                Some(name),
                Some(bound),
                format!(
                    "`{name}` is bound on line {bound} from {form}, which states no type: \
                     write `let {name}: Type = …;`"
                ),
            ));
        }
    };
    let bound_on = &bound_on;
    let unread = |what: String| {
        open(
            Some(name),
            Some(*bound_on).filter(|line| *line > 0),
            format!(
                "`{name}` is {what} with a type that has no shape the build can read (a                  `serde_json::Value`, or a type it could not find in this crate): give it a                  struct type that derives `Serialize`"
            ),
        )
    };
    let shape = match binding {
        Binding::Typed(ty) => scope.shape(ty, Direction::Send),
        Binding::Call {
            path,
            awaited,
            tried,
        } => scope
            .call_shape(path, *awaited, *tried)
            .or_else(|| {
                let ty = rahti_call(path, &context.imports).filter(|_| !*awaited && *tried == 0)?;
                Some(Shape {
                    typescript: ty.to_string(),
                    status: Status::Resolved,
                })
            })
            .ok_or_else(|| {
                let path = path
                    .segments
                    .iter()
                    .map(|segment| segment.ident.to_string())
                    .collect::<Vec<_>>()
                    .join("::");
                open(
                    Some(name),
                    Some(*bound_on),
                    format!(
                        "`{name}` is bound on line {bound_on} from a call to `{path}`, whose \
                     return type the build could not read: the function is generic, is not \
                     declared in this crate, or is awaited or tried differently from its \
                     signature: write `let {name}: Type = …;`"
                    ),
                )
            })?,
        Binding::Literal(ty) => Shape {
            typescript: ty.to_string(),
            status: Status::Resolved,
        },
    };
    match shape.status {
        Status::Resolved | Status::Partial => Ok(self::open(&shape.typescript)),
        Status::Unresolved | Status::Dynamic if *bound_on == 0 => {
            Err(unread("a parameter".to_string()))
        }
        Status::Unresolved | Status::Dynamic => Err(unread(format!("bound on line {bound_on}"))),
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
            let Ok((_, Ok(binding))) = context.read(&name, literal.line) else {
                continue;
            };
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

/// The name a server value is written with: `name` or `&name`.
fn bound_name(expression: &str) -> Option<String> {
    let parsed = syn::parse_str::<Expr>(expression).ok()?;
    let mut expr = &parsed;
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

/// The values a `rahti::client::Callback` is called with, when `ty` is one,
/// by its last segment: none for `Callback` and `Callback<()>`, each element
/// of a tuple `Callback<(u32, String)>`, else the one type it names.
/// `T` of `Option<T>`, by the path's last segment.
fn option_inner(ty: &Type) -> Option<&Type> {
    single_argument(ty, "Option")
}

/// What a parameter a binding fills stands for: `T` of a `Prop<T>`, and a
/// `Callback<…>` itself.
fn binding_inner(ty: &Type) -> Option<&Type> {
    if callback_arguments(ty).is_some() {
        return Some(ty);
    }
    single_argument(ty, "Prop")
}

/// `T` of `Name<T>`, when `ty` is a path ending in `Name<T>`.
fn single_argument<'t>(ty: &'t Type, name: &str) -> Option<&'t Type> {
    let Type::Path(path) = ty else { return None };
    let segment = path.path.segments.last()?;
    if path.qself.is_some() || segment.ident != name {
        return None;
    }
    let syn::PathArguments::AngleBracketed(generics) = &segment.arguments else {
        return None;
    };
    generics.args.iter().find_map(|argument| match argument {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

fn callback_arguments(ty: &Type) -> Option<Vec<Type>> {
    let Type::Path(path) = ty else { return None };
    let segment = path.path.segments.last()?;
    if path.qself.is_some() || segment.ident != "Callback" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(generics) = &segment.arguments else {
        return Some(Vec::new());
    };
    let argument = generics.args.iter().find_map(|argument| match argument {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    });
    Some(match argument {
        None => Vec::new(),
        Some(Type::Tuple(tuple)) => tuple.elems.iter().cloned().collect(),
        Some(Type::Paren(inner)) => vec![(*inner.elem).clone()],
        Some(ty) => vec![ty.clone()],
    })
}

/// A callback's parameters in TypeScript: `value: string` for one value,
/// `value0: number, value1: string` for several. A type the build cannot
/// read is `any`.
fn callback_parameters(arguments: &[Type], scope: &mut Scope) -> String {
    let typed = |ty: &Type, scope: &mut Scope| {
        let shape = scope.shape(ty, Direction::Send);
        match shape.status {
            Status::Resolved | Status::Partial => open(&shape.typescript),
            Status::Unresolved | Status::Dynamic => "any".to_string(),
        }
    };
    match arguments {
        [one] => format!("value: {}", typed(one, scope)),
        many => many
            .iter()
            .enumerate()
            .map(|(at, ty)| format!("value{at}: {}", typed(ty, scope)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}
