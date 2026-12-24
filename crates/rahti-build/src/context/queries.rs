//! What one function asks the database for, and which local functions it
//! waits on, read from its source. These are candidates: nothing here runs.
use super::Imports;
use proc_macro2::{TokenStream, TokenTree};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use syn::{
    Expr, Pat, Stmt, Token,
    parse::Parser,
    punctuated::Punctuated,
    spanned::Spanned,
    visit::{self, Visit},
};

/// What a macro's arguments are, as far as its tokens say.
pub(crate) enum MacroBody {
    /// `join!` and `try_join!`: futures that are waited on together.
    Awaited(Vec<Expr>),
    /// Ordinary expressions, as in `vec![…]` or `format!(…)`.
    Values(Vec<Expr>),
    /// It waits on something this cannot read.
    Opaque,
    /// Nothing that waits.
    Nothing,
}

pub(crate) fn macro_body(mac: &syn::Macro) -> MacroBody {
    let name = mac.path.segments.last().map(|s| s.ident.to_string());
    let name = name.as_deref().unwrap_or_default();
    // A template is read by the template parser, its Rust values included.
    if name == "html" {
        return MacroBody::Nothing;
    }
    let joins = matches!(name, "join" | "try_join");
    let mut tokens: Vec<TokenTree> = mac.tokens.clone().into_iter().collect();
    if joins && matches!(tokens.first(), Some(TokenTree::Ident(word)) if word == "biased") {
        tokens.drain(..tokens.len().min(2));
    }
    let tokens: TokenStream = tokens.into_iter().collect();
    match Punctuated::<Expr, Token![,]>::parse_terminated.parse2(tokens.clone()) {
        Ok(items) if joins => MacroBody::Awaited(items.into_iter().collect()),
        Ok(items) if name != "select" => MacroBody::Values(items.into_iter().collect()),
        _ if joins || name == "select" || waits(tokens) => MacroBody::Opaque,
        _ => MacroBody::Nothing,
    }
}

fn waits(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|tree| match tree {
        TokenTree::Ident(word) => word == "await",
        TokenTree::Group(group) => waits(group.stream()),
        _ => false,
    })
}

/// The expression under `?`, `&` and parentheses.
fn bare(mut expr: &Expr) -> &Expr {
    loop {
        expr = match expr {
            Expr::Try(e) => &e.expr,
            Expr::Reference(e) => &e.expr,
            Expr::Paren(e) => &e.expr,
            Expr::Group(e) => &e.expr,
            _ => return expr,
        }
    }
}

fn connection_call(expr: &Expr) -> bool {
    let Expr::Call(call) = expr else { return false };
    let Expr::Path(path) = &*call.func else {
        return false;
    };
    path.path.segments.last().is_some_and(|s| {
        matches!(
            s.ident.to_string().as_str(),
            "db" | "database" | "connection"
        )
    })
}

const READS: &[&str] = &[
    "all",
    "one",
    "count",
    "exists",
    "stream",
    "fetch_page",
    "num_items",
    "num_pages",
    "query_one",
    "query_all",
];
const WRITES: &[&str] = &[
    "insert",
    "save",
    "update",
    "delete",
    "exec",
    "exec_without_returning",
    "exec_with_returning",
    "execute",
    "execute_unprepared",
];

pub(super) fn is_read(method: &str) -> bool {
    READS.contains(&method)
}

/// What a value was built from, followed through method calls and variables.
#[derive(Clone, Default)]
struct Traced {
    /// The module of the entity a query starts at: `todo` in `todo::Entity`.
    entity: Option<String>,
    limited: bool,
    /// A filter, a key or a grouping keeps it from reading every row.
    narrowed: bool,
    /// A branch adds a filter or a limit, so it may be read without one.
    sometimes: bool,
    connection: bool,
    transaction: bool,
    /// The caller chose the connection, so it may be a transaction.
    given: bool,
    /// The name of the value's type, when the source says it.
    ty: Option<String>,
    query: Option<(String, usize)>,
    call: Option<Call>,
}

#[derive(Clone)]
struct Call {
    file: String,
    name: String,
    defined_at: usize,
}

// A component used as a function value is a candidate, even if a
// later branch or lookup selects a different one.
pub(super) struct RustCalls<'a, 's> {
    pub(super) imports: &'a Imports,
    pub(super) scope: &'a mut crate::shapes::Scope<'s>,
    pub(super) calls: Vec<Value>,
    pub(super) awaits: Vec<Value>,
    pub(super) database: Vec<Value>,
    /// Reads that run one after another and use nothing of each other.
    pub(super) sequential: Vec<Value>,
    /// Steps of one block that may each write, and commit, by themselves.
    pub(super) split: Vec<Value>,
    pub(super) gaps: Vec<String>,
    uses: BTreeMap<String, Vec<String>>,
    /// The type of the `impl` being read.
    owner: Option<String>,
    locals: BTreeMap<String, Traced>,
    in_loop: bool,
    concurrent: bool,
    /// Waits on something other than a query or a local function.
    unknown_waits: usize,
}

impl<'a, 's> RustCalls<'a, 's> {
    pub(super) fn new(
        imports: &'a Imports,
        scope: &'a mut crate::shapes::Scope<'s>,
        uses: BTreeMap<String, Vec<String>>,
    ) -> Self {
        Self {
            imports,
            scope,
            calls: Vec::new(),
            awaits: Vec::new(),
            database: Vec::new(),
            sequential: Vec::new(),
            split: Vec::new(),
            gaps: Vec::new(),
            uses,
            owner: None,
            locals: BTreeMap::new(),
            in_loop: false,
            concurrent: false,
            unknown_waits: 0,
        }
    }

    /// Read a function's body, knowing what its signature says of the names
    /// in it. `owner` is the type of the `impl` it is written in.
    pub(super) fn function(
        &mut self,
        signature: &syn::Signature,
        owner: Option<String>,
        block: &syn::Block,
    ) {
        use quote::ToTokens;
        self.owner = owner;
        let text = |tokens: &dyn ToTokens| tokens.to_token_stream().to_string();
        let mut generic = BTreeSet::new();
        for param in signature.generics.type_params() {
            if text(&param.bounds).contains("ConnectionTrait") {
                generic.insert(param.ident.to_string());
            }
        }
        for clause in signature
            .generics
            .where_clause
            .iter()
            .flat_map(|w| &w.predicates)
        {
            if let syn::WherePredicate::Type(bound) = clause
                && text(&bound.bounds).contains("ConnectionTrait")
            {
                generic.insert(text(&bound.bounded_ty));
            }
        }
        for input in &signature.inputs {
            let syn::FnArg::Typed(input) = input else {
                continue;
            };
            let Pat::Ident(name) = &*input.pat else {
                continue;
            };
            let written = text(&input.ty);
            let transaction = written.contains("DatabaseTransaction");
            let connection = transaction
                || written.contains("DatabaseConnection")
                || written.contains("ConnectionTrait")
                || generic.contains(written.trim_start_matches('&').trim());
            self.locals.insert(
                name.ident.to_string(),
                Traced {
                    connection,
                    transaction,
                    given: connection && !transaction && !written.contains("DatabaseConnection"),
                    ty: type_name(&input.ty),
                    ..Traced::default()
                },
            );
        }
        self.visit_block(block);
    }

    fn segments(&self, path: &syn::Path) -> Vec<String> {
        let mut names = path.segments.iter().map(|s| s.ident.to_string());
        let Some(first) = names.next() else {
            return Vec::new();
        };
        let mut full = match self.uses.get(&first) {
            Some(full) => full.clone(),
            None => vec![first],
        };
        full.extend(names);
        full
    }

    /// The local function a path names, or the method of a local type.
    fn declared(&mut self, path: &syn::ExprPath) -> Option<(std::path::PathBuf, syn::Signature)> {
        if path.qself.is_some() {
            return None;
        }
        let written: Vec<_> = path
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        if let Some((file, function)) = self.scope.local_function(&written) {
            return Some((file, function.sig));
        }
        let [.., ty, name] = written.as_slice() else {
            return None;
        };
        let ty = match &self.owner {
            Some(owner) if ty == "Self" => owner.clone(),
            _ => ty.clone(),
        };
        self.scope.local_method(&ty, name)
    }

    /// What calling `sig` gives: a call to wait on, and the type it answers.
    fn answer(&self, file: &std::path::Path, sig: &syn::Signature) -> Traced {
        use quote::ToTokens;
        let future =
            sig.asyncness.is_some() || sig.output.to_token_stream().to_string().contains("Future");
        let ty = match &sig.output {
            syn::ReturnType::Type(_, ty) => type_name(ty),
            syn::ReturnType::Default => None,
        };
        Traced {
            call: future.then(|| Call::to(file, sig)),
            ty: match &self.owner {
                Some(owner) if ty.as_deref() == Some("Self") => Some(owner.clone()),
                _ => ty,
            },
            ..Traced::default()
        }
    }

    fn trace(&mut self, expr: &Expr) -> Traced {
        match bare(expr) {
            // What a wait answered is a value, not a query to be sent.
            Expr::Await(waited) => {
                let traced = self.trace(&waited.base);
                Traced {
                    connection: traced.connection,
                    transaction: traced.transaction,
                    given: traced.given,
                    ty: traced.ty,
                    ..Traced::default()
                }
            }
            Expr::MethodCall(part) => {
                let mut traced = self.trace(&part.receiver);
                let method = part.method.to_string();
                let line = part.method.span().start().line;
                match method.as_str() {
                    "limit" | "paginate" | "cursor_by" => traced.limited = true,
                    "filter" | "having" | "group_by" => traced.narrowed = true,
                    "begin" | "begin_with_config" if traced.connection => {
                        traced.transaction = true;
                    }
                    _ => {}
                }
                if traced.query.is_some() || traced.call.is_some() {
                    return traced;
                }
                if READS.contains(&method.as_str()) || WRITES.contains(&method.as_str()) {
                    let arguments: Vec<_> = part.args.iter().map(|a| self.trace(a)).collect();
                    let connected = arguments.iter().any(|a| a.connection)
                        || (traced.connection
                            && (method.starts_with("query") || method.starts_with("execute")));
                    if traced.entity.is_some() || connected {
                        traced.transaction |= arguments.iter().any(|a| a.transaction);
                        traced.given |= arguments.iter().any(|a| a.given);
                        traced.query = Some((method, line));
                        return traced;
                    }
                }
                let ty = match (bare(&part.receiver), &self.owner) {
                    (Expr::Path(p), Some(owner)) if p.path.is_ident("self") => Some(owner.clone()),
                    _ => traced.ty.clone(),
                };
                if traced.entity.is_none()
                    && let Some((file, sig)) =
                        ty.and_then(|ty| self.scope.local_method(&ty, &method))
                {
                    return self.answer(&file, &sig);
                }
                traced
            }
            Expr::Call(call) => {
                if connection_call(bare(expr)) {
                    return Traced {
                        connection: true,
                        ..Traced::default()
                    };
                }
                let Expr::Path(path) = &*call.func else {
                    return Traced::default();
                };
                let full = self.segments(&path.path);
                if let [.., module, entity, method] = full.as_slice()
                    && entity == "Entity"
                {
                    return Traced {
                        entity: Some(module.clone()),
                        narrowed: method.starts_with("find_by") || method.starts_with("delete_by"),
                        ..Traced::default()
                    };
                }
                match self.declared(path) {
                    Some((file, sig)) => {
                        let mut traced = self.answer(&file, &sig);
                        if traced.ty.as_deref() == Some("Self") {
                            traced.ty = full.iter().rev().nth(1).cloned();
                        }
                        traced
                    }
                    None => Traced::default(),
                }
            }
            Expr::Struct(made) => {
                let full = self.segments(&made.path);
                match full.as_slice() {
                    [.., module, model] if model == "ActiveModel" => Traced {
                        entity: Some(module.clone()),
                        ..Traced::default()
                    },
                    _ => Traced {
                        ty: full.last().cloned(),
                        ..Traced::default()
                    },
                }
            }
            Expr::Path(path) => path
                .path
                .get_ident()
                .and_then(|name| self.locals.get(&name.to_string()).cloned())
                .unwrap_or_default(),
            _ => Traced::default(),
        }
    }

    /// `expr` is waited on, by an `.await` or by a `join!`.
    fn waited(&mut self, expr: &Expr, line: usize) {
        let traced = self.trace(expr);
        if let Some((method, at)) = &traced.query {
            let every = method == "all" && !traced.limited;
            let mut item = json!({
                "line": at, "method": method, "entityModule": traced.entity,
                "allWithoutLimit": every, "inLoop": self.in_loop,
            });
            if every && !traced.narrowed && traced.entity.is_some() {
                item["wholeTable"] = json!(true);
                if traced.sometimes {
                    item["sometimesNarrowed"] = json!(true);
                }
            }
            if self.concurrent {
                item["concurrent"] = json!(true);
            }
            if traced.transaction {
                item["transaction"] = json!(true);
            } else if traced.given {
                item["givenConnection"] = json!(true);
            }
            self.database.push(item);
        } else if let Some(call) = &traced.call {
            let mut item = json!({
                "line": line, "file": call.file, "name": call.name, "definedAt": call.defined_at,
            });
            if self.concurrent {
                item["concurrent"] = json!(true);
            }
            if self.in_loop {
                item["inLoop"] = json!(true);
            }
            let arguments = match bare(expr) {
                Expr::Call(call) => call.args.iter().collect(),
                Expr::MethodCall(call) => call.args.iter().collect(),
                _ => Vec::new(),
            };
            if arguments.into_iter().any(|argument| {
                let argument = self.trace(argument);
                argument.transaction || argument.given
            }) {
                item["givenConnection"] = json!(true);
            }
            self.awaits.push(item);
        } else if !matches!(bare(expr), Expr::Async(_))
            && (traced.transaction || !traced.connection)
        {
            self.unknown_waits += 1;
        }
    }

    fn record(&mut self, expr: &syn::ExprPath, kind: &str) {
        if expr.qself.is_some() {
            return;
        }
        let path: Vec<_> = expr
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        let Some(last) = path.last() else { return };
        if !last.starts_with(char::is_uppercase) {
            return;
        }
        let resolved = if path.len() == 1 {
            self.imports.get(last).cloned()
        } else {
            self.scope
                .component_path(&path)
                .map(|(p, n)| (p.to_string_lossy().replace('\\', "/"), n))
        };
        if let Some((file, name)) = resolved {
            self.calls.push(
                json!({"kind":kind,"tag":path.join("::"),"file":file,"name":name,
                "line":expr.path.segments.last().unwrap().ident.span().start().line}),
            );
        }
    }

    /// Keep `run` when it holds two reads or more, and start again.
    fn close(&mut self, run: &mut Run) {
        if run.members.len() > 1 {
            self.sequential.push(json!(run.members));
        }
        *run = Run::default();
    }
}

impl Call {
    fn to(file: &std::path::Path, sig: &syn::Signature) -> Self {
        Call {
            file: file.to_string_lossy().replace('\\', "/"),
            name: sig.ident.to_string(),
            defined_at: sig.ident.span().start().line,
        }
    }
}

/// The name of the type a value has under what only wraps it.
fn type_name(ty: &syn::Type) -> Option<String> {
    let path = match ty {
        syn::Type::Reference(inner) => return type_name(&inner.elem),
        syn::Type::Path(path) if path.qself.is_none() => path,
        _ => return None,
    };
    let last = path.path.segments.last()?;
    if matches!(
        last.ident.to_string().as_str(),
        "Arc" | "Rc" | "Box" | "Result" | "Option"
    ) && let syn::PathArguments::AngleBracketed(inside) = &last.arguments
    {
        return inside.args.iter().find_map(|arg| match arg {
            syn::GenericArgument::Type(ty) => type_name(ty),
            _ => None,
        });
    }
    Some(last.ident.to_string())
}

/// Reads found one after another in a block, and the names that carry what
/// they answered.
#[derive(Default)]
struct Run {
    members: Vec<Value>,
    tainted: BTreeSet<String>,
}

/// What a statement does besides the reads in it.
#[derive(Default)]
struct Shape {
    leaves: bool,
    /// A wait that happens on one branch only, or inside another wait.
    nested_wait: bool,
    inside: bool,
}
impl<'ast> Visit<'ast> for Shape {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        let outer = self.inside;
        match expr {
            Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) => self.leaves = true,
            Expr::Await(_) => {
                self.nested_wait |= self.inside;
                self.inside = true;
            }
            Expr::If(_)
            | Expr::Match(_)
            | Expr::ForLoop(_)
            | Expr::While(_)
            | Expr::Loop(_)
            | Expr::Closure(_)
            | Expr::Async(_)
            | Expr::Block(_)
            | Expr::Unsafe(_) => self.inside = true,
            _ => {}
        }
        visit::visit_expr(self, expr);
        self.inside = outer;
    }
}

fn words(tokens: TokenStream, out: &mut BTreeSet<String>) {
    for tree in tokens {
        match tree {
            TokenTree::Ident(word) => {
                out.insert(word.to_string());
            }
            TokenTree::Group(group) => words(group.stream(), out),
            _ => {}
        }
    }
}

/// A function that decides whether the next one may run at all.
fn guards(call: &Value) -> bool {
    let name = call["name"].as_str().unwrap_or_default();
    let file = call["file"].as_str().unwrap_or_default();
    ["require", "authorize", "ensure", "check", "guard", "verify"]
        .iter()
        .any(|word| name.starts_with(word))
        || file.ends_with("/auth.rs")
        || file.ends_with("/authorization.rs")
}

impl<'ast> Visit<'ast> for RustCalls<'_, '_> {
    fn visit_block(&mut self, block: &'ast syn::Block) {
        use quote::ToTokens;
        let outer = self.locals.clone();
        let mut run = Run::default();
        let mut split: Vec<Value> = Vec::new();
        for stmt in &block.stmts {
            let (reads, calls, unknown) = (
                self.database.len(),
                self.awaits.len(),
                self.unknown_waits + self.gaps.len(),
            );
            self.visit_stmt(stmt);
            let mut shape = Shape::default();
            shape.visit_stmt(stmt);
            let mut used = BTreeSet::new();
            words(stmt.to_token_stream(), &mut used);
            let mut found: Vec<Value> = Vec::new();
            for read in &self.database[reads..] {
                found.push(json!({"line":read["line"],"method":read["method"],
                    "entityModule":read["entityModule"],"concurrent":read["concurrent"],
                    "transaction":read["transaction"],"givenConnection":read["givenConnection"]}));
            }
            for call in &self.awaits[calls..] {
                found.push(json!({"line":call["line"],"concurrent":call["concurrent"],
                    "file":call["file"],"name":call["name"],"definedAt":call["definedAt"],
                    "givenConnection":call["givenConnection"]}));
            }
            found.sort_by_key(|item| item["line"].as_u64());
            // A statement that may leave can be the only one of them to write.
            if !shape.leaves {
                let step: Vec<_> = found
                    .iter()
                    .filter(|item| {
                        item["transaction"] != true
                            && item["givenConnection"] != true
                            && !item["method"].as_str().is_some_and(is_read)
                            && !guards(item)
                    })
                    .collect();
                if !step.is_empty() {
                    split.push(json!(step));
                }
            }
            let waits = !found.is_empty() || self.unknown_waits + self.gaps.len() != unknown;
            let plain = self.unknown_waits + self.gaps.len() == unknown
                && !shape.nested_wait
                && found.iter().all(|item| {
                    item["transaction"] != true
                        && item["method"].as_str().is_none_or(is_read)
                        && !guards(item)
                });
            let depends = used.iter().any(|word| run.tainted.contains(word));
            let bound = match stmt {
                Stmt::Local(local) => {
                    let mut names = BTreeSet::new();
                    words(local.pat.to_token_stream(), &mut names);
                    names
                }
                _ => used.clone(),
            };
            let exits = shape.leaves
                || matches!(stmt, Stmt::Local(l) if l.init.as_ref().is_some_and(|i| i.diverge.is_some()));
            if waits && !plain {
                self.close(&mut run);
            } else if waits {
                if depends {
                    self.close(&mut run);
                }
                // A join is one wait, however many reads it holds.
                if found.iter().any(|item| item["concurrent"] == true) {
                    let line = found[0]["line"].clone();
                    found = vec![json!({"line":line,"joined":found})];
                }
                for mut item in found {
                    item.as_object_mut().unwrap().retain(|_, v| !v.is_null());
                    run.members.push(item);
                }
                run.tainted.extend(bound);
                if exits {
                    self.close(&mut run);
                }
            } else if exits {
                self.close(&mut run);
            } else if depends {
                run.tainted.extend(bound);
            }
        }
        self.close(&mut run);
        if split.len() > 1 {
            self.split.push(json!(split));
        }
        // What a branch did to a query holds only on that branch.
        let inner = std::mem::replace(&mut self.locals, outer);
        for (name, local) in &mut self.locals {
            local.sometimes |= inner.get(name).is_some_and(|inner| {
                inner.entity.is_some() && (inner.sometimes || inner.limited || inner.narrowed)
            });
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        let start = self.calls.len();
        visit::visit_local(self, local);
        let (pat, ty) = match &local.pat {
            Pat::Type(typed) => (&*typed.pat, Some(&*typed.ty)),
            pat => (pat, None),
        };
        let Pat::Ident(binding) = pat else { return };
        for candidate in &mut self.calls[start..] {
            if candidate["kind"] == "candidate" && candidate["initializer"].is_null() {
                candidate["initializer"] = json!(binding.ident.to_string());
            }
        }
        let mut traced = match &local.init {
            Some(init) => self.trace(&init.expr),
            None => Traced::default(),
        };
        if let Some(ty) = ty {
            traced.ty = type_name(ty);
            if let syn::Type::Path(path) = ty
                && let [.., module, model] = self.segments(&path.path).as_slice()
                && model == "ActiveModel"
            {
                traced.entity = Some(module.clone());
            }
        }
        self.locals.insert(binding.ident.to_string(), traced);
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, assign);
        if let Expr::Path(path) = &*assign.left
            && let Some(name) = path.path.get_ident()
        {
            let traced = self.trace(&assign.right);
            self.locals.insert(name.to_string(), traced);
        }
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let outer = self.in_loop;
        if let Expr::ForLoop(each) = expr {
            // What a `for` goes through is asked for once, before it starts.
            self.visit_expr(&each.expr);
            self.in_loop = true;
            self.visit_block(&each.body);
            self.in_loop = outer;
            return;
        }
        self.in_loop |= matches!(expr, Expr::While(_) | Expr::Loop(_));
        visit::visit_expr(self, expr);
        self.in_loop = outer;
    }

    fn visit_expr_await(&mut self, expr: &'ast syn::ExprAwait) {
        self.waited(&expr.base, expr.await_token.span.start().line);
        visit::visit_expr_await(self, expr);
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        // `cell.get_or_init(|| load(id))` waits on what the closure gives.
        let body = bare(&closure.body);
        if matches!(body, Expr::Call(_) | Expr::MethodCall(_)) && self.trace(body).call.is_some() {
            self.waited(body, body.span().start().line);
        }
        visit::visit_expr_closure(self, closure);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        match macro_body(mac) {
            MacroBody::Awaited(items) => {
                let outer = std::mem::replace(&mut self.concurrent, true);
                for item in &items {
                    self.waited(item, item.span().start().line);
                    self.visit_expr(item);
                }
                self.concurrent = outer;
            }
            MacroBody::Values(items) => items.iter().for_each(|item| self.visit_expr(item)),
            MacroBody::Opaque => {
                let name = mac.path.segments.last().unwrap().ident.to_string();
                let line = mac.path.span().start().line;
                self.gaps.push(format!(
                    "{name}! at line {line} was not inspected: read what it waits on"
                ));
            }
            MacroBody::Nothing => {}
        }
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(path) = &*call.func {
            self.record(path, "rustCall");
            for arg in &call.args {
                self.visit_expr(arg);
            }
        } else {
            let start = self.calls.len();
            self.visit_expr(&call.func);
            for candidate in &mut self.calls[start..] {
                if candidate["kind"] == "candidate" && candidate["invocationLine"].is_null() {
                    candidate["invocationLine"] = json!(call.paren_token.span.open().start().line);
                }
            }
            for arg in &call.args {
                self.visit_expr(arg);
            }
        }
    }
    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        self.record(path, "candidate");
    }
}

#[cfg(test)]
#[path = "../tests/queries.rs"]
mod tests;
