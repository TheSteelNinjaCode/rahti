//! Read-only agent views shared by the CLI and MCP. Source inspection happens
//! during the build. Queries never interpret a user-supplied name as a file.
use quote::ToTokens;
use rahti_js::template::{ClientKind, Op};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use syn::{FnArg, Item, Pat};

mod security;
pub use security::{diagnostic_sites, security, security_at, template_sites};
mod advice;
pub use advice::{budget, task};
mod impact;
pub(crate) mod private_visit;
pub use private_visit::private_page;
pub(crate) mod references;
pub use impact::{capabilities, verification};

type Imports = BTreeMap<String, (String, String)>;

fn connection_call(arg: &syn::Expr) -> bool {
    let arg = if let syn::Expr::Try(t) = arg {
        &t.expr
    } else {
        arg
    };
    let syn::Expr::Call(db) = arg else {
        return false;
    };
    let syn::Expr::Path(path) = &*db.func else {
        return false;
    };
    path.path.segments.last().is_some_and(|s| {
        matches!(
            s.ident.to_string().as_str(),
            "db" | "database" | "connection"
        )
    })
}

// A component used as a function value is a candidate, even if a
// later branch or lookup selects a different one.
struct RustCalls<'a, 's> {
    imports: &'a Imports,
    scope: &'a mut crate::shapes::Scope<'s>,
    calls: Vec<Value>,
    awaits: Vec<Value>,
    database: Vec<Value>,
    in_loop: bool,
}
impl RustCalls<'_, '_> {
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
}

impl<'ast> syn::visit::Visit<'ast> for RustCalls<'_, '_> {
    fn visit_local(&mut self, local: &'ast syn::Local) {
        let start = self.calls.len();
        syn::visit::visit_local(self, local);
        if let syn::Pat::Ident(binding) = &local.pat {
            for candidate in &mut self.calls[start..] {
                if candidate["kind"] == "candidate" && candidate["initializer"].is_null() {
                    candidate["initializer"] = json!(binding.ident.to_string());
                }
            }
        }
    }
    fn visit_expr(&mut self, expr: &'ast syn::Expr) {
        let outer = self.in_loop;
        self.in_loop |= matches!(
            expr,
            syn::Expr::ForLoop(_) | syn::Expr::While(_) | syn::Expr::Loop(_)
        );
        syn::visit::visit_expr(self, expr);
        self.in_loop = outer;
    }

    fn visit_expr_await(&mut self, expr: &'ast syn::ExprAwait) {
        if let syn::Expr::MethodCall(call) = &*expr.base {
            let method = call.method.to_string();
            let mut receiver = &*call.receiver;
            let mut limit = false;
            while let syn::Expr::MethodCall(part) = receiver {
                limit |= part.method == "limit";
                receiver = &part.receiver;
            }
            let entity = if let syn::Expr::Call(root) = receiver
                && let syn::Expr::Path(path) = &*root.func
                && path
                    .path
                    .segments
                    .iter()
                    .rev()
                    .nth(1)
                    .is_some_and(|s| s.ident == "Entity")
            {
                path.path
                    .segments
                    .iter()
                    .rev()
                    .nth(2)
                    .map(|s| s.ident.to_string())
            } else {
                None
            };
            let terminal = matches!(
                method.as_str(),
                "all"
                    | "one"
                    | "count"
                    | "insert"
                    | "update"
                    | "delete"
                    | "exec"
                    | "exec_without_returning"
                    | "query_one"
                    | "query_all"
                    | "execute"
                    | "execute_unprepared"
            );
            if terminal && (entity.is_some() || call.args.iter().any(connection_call)) {
                self.database.push(json!({
                    "line": call.method.span().start().line, "method": method,
                    "entityModule": entity, "allWithoutLimit": method=="all" && !limit,
                    "inLoop":self.in_loop
                }));
            }
        }
        if let syn::Expr::Call(call) = &*expr.base
            && let syn::Expr::Path(path) = &*call.func
            && path.qself.is_none()
        {
            let segments = path
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>();
            if let Some((file, function)) = self.scope.local_function(&segments) {
                self.awaits.push(json!({
                    "line": expr.await_token.span.start().line,
                    "file": file.to_string_lossy().replace('\\', "/"),
                    "name": function.sig.ident.to_string(),
                    "definedAt": function.sig.ident.span().start().line,
                }));
            }
        }
        syn::visit::visit_expr_await(self, expr);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = &*call.func {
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

fn tags(ops: &[Op], imports: &Imports, calls: &mut Vec<Value>, rust: &mut RustCalls<'_, '_>) {
    for op in ops {
        if let Op::Text(tokens) = op
            && let Ok(expr) = syn::parse2::<syn::Expr>(tokens.clone())
        {
            syn::visit::Visit::visit_expr(rust, &expr);
        }
        let children = match op {
            Op::Component(call) => {
                let tag = call.name.to_string();
                let resolved = imports.get(&tag);
                calls.push(json!({
                    "kind":"tag","tag":tag, "line":call.name.span().start().line,
                    "file":resolved.map(|v|&v.0),"name":resolved.map(|v|&v.1),
                    "props":call.props.iter().map(|(key,_)|key.to_string()).collect::<Vec<_>>(),
                    "client":call.client.iter().filter_map(|p| p.name()).collect::<Vec<_>>(),
                }));
                &call.children
            }
            Op::ClientTag(tag) => {
                let name = rahti_js::template::tag_component(&tag.name);
                let resolved = name.as_ref().and_then(|name| imports.get(name));
                calls.push(json!({
                    "kind":"clientTag","tag":tag.name, "line":tag.span.start().line,
                    "file":resolved.map(|v|&v.0),"name":resolved.map(|v|&v.1),
                    "props":tag.props.iter().filter(|p| p.is_prop()).filter_map(|p| p.name()).collect::<Vec<_>>(),
                }));
                &tag.children
            }
            _ => continue,
        };
        if let Some(children) = children {
            tags(children, imports, calls, rust);
        }
    }
}

/// One parameter of a `#[component]`, as its tag passes it: `name` as the
/// tag writes it, `prop` as `pp.props` reads it, its `kind`, whether a tag
/// has to pass it, and for a `Prop` or a `Callback` the type `T` it names.
///
/// - `server`: a value the server knows, `name="…"` or `name=@{…}`, which
///   a tag may leave out for its default;
/// - `prop`: a `Prop<T>`, a value the writer works out, `name={…}`;
/// - `callback`: a `Callback<T>`, a function the component calls;
/// - `children`: the markup between its tags.
pub(crate) fn parameter(name: &str, rust_type: &str) -> Value {
    let name = name.trim_start_matches("r#");
    let prop = rahti_js::template::prop_name(&rahti_js::template::parameter_attribute(name));
    let binding = rahti_js::binding_param(rust_type);
    let kind = match &binding {
        _ if name == "children" => "children",
        Some(binding) if binding.callback => "callback",
        Some(_) => "prop",
        None => "server",
    };
    let mut out = json!({
        "name": name,
        "prop": prop,
        "kind": kind,
        "required": binding.as_ref().is_some_and(|binding| !binding.optional),
        "rustType": rust_type,
    });
    if let Some(binding) = binding {
        out["type"] = json!(binding.inner);
    }
    out
}

/// Keep names and locations, never literal values or script bodies.
pub(crate) fn source(
    file: &str,
    parsed: &syn::File,
    imports: &Imports,
    scope: &mut crate::shapes::Scope<'_>,
) -> Value {
    let mut trace_sites = Vec::new();
    let mut definitions = Vec::new();
    let mut blocks = Vec::new();
    let mut gaps = Vec::new();
    for item in &parsed.items {
        let Item::Fn(f) = item else { continue };
        let name = f.sig.ident.to_string();
        if f.attrs.iter().any(|attr| {
            attr.path()
                .segments
                .last()
                .is_some_and(|s| s.ident == "component")
        }) {
            let params = f
                .sig
                .inputs
                .iter()
                .filter_map(|arg| {
                    let FnArg::Typed(t) = arg else { return None };
                    let Pat::Ident(p) = &*t.pat else { return None };
                    Some(parameter(
                        &p.ident.to_string(),
                        &t.ty.to_token_stream().to_string(),
                    ))
                })
                .collect::<Vec<_>>();
            let component = crate::components::Component {
                file: file.to_string(),
                name: name.clone(),
                client: crate::components::is_client(f),
            };
            definitions.push(json!({"name":name,"line":f.sig.ident.span().start().line,
                "kind": if component.client { "client" } else { "server" },
                "tag":component.tag(),"key":component.key(),
                "parameters":params}));
        }
        let mut rust = RustCalls {
            imports,
            scope,
            calls: Vec::new(),
            awaits: Vec::new(),
            database: Vec::new(),
            in_loop: false,
        };
        syn::visit::Visit::visit_block(&mut rust, &f.block);
        let mut templates = Vec::new();
        crate::markup::find_templates(f.block.to_token_stream(), &mut templates);
        for template in templates {
            let Ok(Ok(t)) = std::panic::catch_unwind(|| rahti_js::template::parse(template)) else {
                gaps.push(format!("Could not inspect a template in {name}"));
                continue;
            };
            for c in &t.client_code {
                let kind = match c.kind {
                    ClientKind::Script => "scripts",
                    ClientKind::Handler => "handlers",
                    ClientKind::Expression => "expressions",
                };
                trace_sites.push(
                    json!({"kind":kind,"id":format!("{:016x}",rahti_js::template::fnv1a64(&c.key)),
                    "function":name,"line":c.span.start().line}),
                );
            }
            let mut calls = Vec::new();
            tags(&t.ops, imports, &mut calls, &mut rust);
            let mut scripts = Vec::new();
            for code in t
                .client_code
                .iter()
                .filter(|c| c.kind == ClientKind::Script)
            {
                let bindings = rahti_js::component_script(&code.source)
                    .ok()
                    .map(|s| s.bindings);
                let mut reads: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
                let mut handlers = BTreeSet::new();
                let mut expressions = BTreeSet::new();
                for c in &t.client_code {
                    match c.kind {
                        ClientKind::Handler => {
                            handlers.insert(c.span.start().line);
                        }
                        ClientKind::Expression => {
                            expressions.insert(c.span.start().line);
                        }
                        ClientKind::Script => continue,
                    }
                    // A loop variable or handler event can shadow a script binding.
                    if let Some((kind, _, local)) =
                        rahti_js::scope::markup_code(c, Default::default())
                    {
                        for (id, _) in rahti_js::free_names(kind, &c.source) {
                            if !local.contains(id.as_str())
                                && bindings.as_ref().is_some_and(|names| names.contains(&id))
                            {
                                reads.entry(id).or_default().insert(c.span.start().line);
                            }
                        }
                    }
                }
                scripts.push(json!({"line":code.span.start().line,
                    "bindings":bindings,"readLines":reads,"handlerLines":handlers,"expressionLines":expressions}));
            }
            if !calls.is_empty() || !scripts.is_empty() {
                blocks.push(json!({"function":name,"calls":calls,"scripts":scripts}));
            }
        }
        if !rust.calls.is_empty() || !rust.awaits.is_empty() || !rust.database.is_empty() {
            blocks.push(
                json!({"function":name,"calls":rust.calls,"scripts":[],"awaits":rust.awaits,"database":rust.database}),
            );
        }
    }
    json!({"traceSites":trace_sites,"definitions":definitions,"blocks":blocks,"gaps":gaps})
}

fn array<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn index(m: &Value) -> Result<&Value, String> {
    if m["generatedBy"] != "rahti-build"
        || m["context"]["version"] != 1
        || !m["context"]["files"].is_object()
        || array(m, "sockets")
            .iter()
            .any(|v| !v["name"].is_string() || !v["file"].is_string())
        || m["context"]["files"].as_object().is_some_and(|files| {
            files.values().any(|f| {
                array(f, "definitions")
                    .iter()
                    .any(|v| !v["name"].is_string())
            })
        })
    {
        return Err("Missing or unsupported agent context. Run cargo check with the current rahti-build in this project.".into());
    }
    Ok(&m["context"])
}

/// One entry per function, even when a source file declares several.
pub fn components(m: &Value) -> Result<Vec<Value>, String> {
    let mut result = Vec::new();
    for (file, info) in index(m)?["files"].as_object().unwrap() {
        for definition in array(info, "definitions") {
            let mut item = definition.clone();
            item["file"] = json!(file);
            item["fileRpcs"] = json!(
                array(m, "rpcContracts")
                    .iter()
                    .filter(|r| r["file"] == *file)
                    .map(|r| &r["name"])
                    .collect::<Vec<_>>()
            );
            result.push(item);
        }
    }
    Ok(result)
}

/// Frame directions are always from the browser's point of view.
pub fn sockets(m: &Value) -> Result<Vec<Value>, String> {
    let idx = index(m)?;
    Ok(array(m, "sockets")
        .iter()
        .map(|socket| {
            let mut result = socket.clone();
            if let Some(contract) = socket["name"]
                .as_str()
                .and_then(|n| idx["sockets"][n].as_object())
            {
                result.as_object_mut().unwrap().extend(contract.clone());
            } else {
                result["contractComplete"] = json!(false);
                result["gaps"] = json!(["Socket signature unavailable"]);
            }
            result["urls"] = json!(
                array(m, "routes")
                    .iter()
                    .filter(|r| r["file"] == socket["file"])
                    .map(|r| &r["url"])
                    .collect::<Vec<_>>()
            );
            result
        })
        .collect())
}

fn matching<'a>(m: &'a Value, path: &str) -> Option<&'a Value> {
    let routes = array(m, "routes");
    // A literal manifest pattern such as /items/{*rest} also fits /items/{id}.
    if let Some(exact) = routes.iter().find(|r| r["url"] == path) {
        return Some(exact);
    }
    let names: Vec<_> = routes
        .iter()
        .filter_map(|r| r["url"].as_str().map(str::to_owned))
        .collect();
    let best = crate::dev_server::best_page(&names, path)?;
    routes.iter().find(|r| r["url"] == best)
}

/// Resolve a browser observation without returning the concrete request.
pub fn route_pattern<'a>(m: &'a Value, path: &str) -> Option<&'a str> {
    let path = path.split(['?', '#']).next()?;
    matching(m, path)?["url"].as_str()
}

/// A concrete URL selects a specific visit. A pattern selects all visits
/// that resolved to that pattern, including the static-route precedence rule.
pub fn route(m: &Value, path: &str, status: &Value) -> Result<Value, String> {
    let idx = index(m)?;
    let path = path.split(['?', '#']).next().unwrap_or_default();
    if !path.starts_with('/') {
        return Err(
            "Give a route starting with /, for example cargo rahti context /orders/7".into(),
        );
    }
    let route = matching(m, path).ok_or_else(|| {
        format!("No route matches {path}. Check the project and run cargo check after route edits.")
    })?;
    let url = &route["url"];
    let layouts: Vec<_> = array(m, "layouts")
        .iter()
        .filter(|l| array(l, "wraps").contains(url))
        .collect();
    let errors: Vec<_> = array(m, "errors")
        .iter()
        .filter(|l| array(l, "catches").contains(url))
        .collect();
    let loading: Vec<_> = array(m, "loading")
        .iter()
        .filter(|item| {
            route["kind"] == "page"
                && item["covers"]
                    .as_str()
                    .is_some_and(|prefix| loading_covers(prefix, path))
        })
        .collect();
    let mut pending = vec![route];
    pending.extend(loading.iter().copied());
    pending.extend(layouts.iter().chain(&errors).copied());
    let mut files = BTreeSet::new();
    let mut server_calls = Vec::new();
    let mut candidates = Vec::new();
    let mut referenced = BTreeSet::new();
    let mut scripts = Vec::new();
    let mut calls = Vec::new();
    let mut gaps = Vec::new();
    while let Some(entry) = pending.pop() {
        let Some(file) = entry["file"].as_str() else {
            continue;
        };
        if !files.insert(file) {
            continue;
        }
        let info = &idx["files"][file];
        if info.is_null() && route["kind"] == "page" {
            gaps.push(format!("No template index for {file}"));
        }
        for gap in array(info, "gaps") {
            gaps.push(format!("{file}: {gap}"));
        }
        for block in array(info, "blocks") {
            for query in array(block, "database") {
                let mut item = query.clone();
                item["file"] = json!(file);
                item["function"] = block["function"].clone();
                candidates.push(item);
            }
            for call in array(block, "awaits") {
                let mut item = call.clone();
                item["caller"] = json!(file);
                item["function"] = block["function"].clone();
                server_calls.push(item);
            }
            for script in array(block, "scripts") {
                let mut item = script.clone();
                item["file"] = json!(file);
                item["function"] = block["function"].clone();
                scripts.push(item);
            }
            for call in array(block, "calls") {
                let mut item = call.clone();
                item["caller"] = json!(file);
                item["function"] = block["function"].clone();
                calls.push(item);
                if let (Some(target), Some(name)) = (call["file"].as_str(), call["name"].as_str()) {
                    referenced.insert((target, name));
                    pending.push(call);
                } else {
                    gaps.push(format!(
                        "Unresolved component {} at {file}:{}",
                        call["tag"], call["line"]
                    ));
                }
            }
        }
    }
    let owns = |r: &Value| r["file"].as_str().is_some_and(|f| files.contains(f));
    let components: Vec<_> = components(m)?
        .into_iter()
        .filter(|c| {
            referenced.contains(&(
                c["file"].as_str().unwrap_or_default(),
                c["name"].as_str().unwrap_or_default(),
            ))
        })
        .collect();
    let sockets: Vec<_> = sockets(m)?.into_iter().filter(owns).collect();
    let rpcs: Vec<_> = array(m, "rpcContracts")
        .iter()
        .filter(|r| owns(r))
        .map(|r| with_types(r, &m["rpcTypes"]))
        .collect();
    let matches = |s: &Value| {
        s.as_str()
            .is_some_and(|p| p == path || (url == path && matching(m, p) == Some(route)))
    };
    let browser = &status["browser"];
    let visits: Vec<_> = array(browser, "routes")
        .iter()
        .filter(|v| matches(&v["route"]))
        .collect();
    let problems: Vec<_> = array(browser, "problems")
        .iter()
        .filter(|v| array(v, "routes").iter().any(matches))
        .collect();
    let compact = |items: Vec<&Value>, key: &str| {
        items
            .into_iter()
            .map(|v| {
                let mut item = v.clone();
                if let Some(obj) = item.as_object_mut() {
                    obj.remove(key);
                }
                item
            })
            .collect::<Vec<_>>()
    };
    let mut layouts = compact(layouts, "wraps");
    layouts.sort_by_key(|l| l["file"].as_str().unwrap_or_default().matches('/').count());
    let errors = compact(errors, "catches");
    let performance: Vec<_> = array(status, "performance")
        .iter()
        .filter(|sample| sample["route"] == *url)
        .collect();
    let db = &status["database"];
    let samples: Vec<_> = array(db, "samples")
        .iter()
        .filter(|s| s["route"] == *url && s["mode"] != "job")
        .collect();
    let relevant = |site: &&Value| {
        site["file"].as_str().is_some_and(|f| files.contains(f))
            || server_calls
                .iter()
                .any(|call| call["file"] == site["file"] && call["name"] == site["function"])
    };
    let mut tables = Vec::new();
    for table in array(&m["db"]["catalog"], "tables") {
        let reads = array(table, "readers").iter().filter(relevant).count();
        let writes = array(table, "writers").iter().filter(relevant).count();
        if reads + writes > 0 {
            tables.push(json!({"name":table["name"],"model":table["file"],
                "readSites":reads,"writeSites":writes}));
        }
    }
    let database = json!({"tables":tables,"backend":m["db"]["backend"],"instrumented":db["instrumented"],
        "coverage":db["coverage"],"samples":samples,"candidates":candidates});
    let mut references = vec![];
    let reference_files: BTreeSet<_> = files
        .iter()
        .copied()
        .chain(server_calls.iter().filter_map(|s| s["file"].as_str()))
        .collect();
    for file in reference_files {
        for site in array(&idx["files"][file], "references") {
            let mut item = site.clone();
            item["file"] = json!(file);
            references.push(item);
        }
    }
    let policy = array(status, "pagePolicies")
        .iter()
        .find(|p| p["pattern"] == *url && status["running"] == true && status["stale"] == false)
        .and_then(|p| p["policy"].as_str())
        .filter(|p| matches!(*p, "sign-in" | "public" | "private"));
    let private_visit = (route["kind"] == "page"
        && policy == Some("private")
        && !visits.iter().any(|v| v["animationFrame"] == true))
    .then(|| private_visit::guide(m, status, url.as_str().unwrap_or_default()));
    let mut docs = vec!["routing"];
    if private_visit.is_some() {
        docs.push("authentication");
    }
    if !tables.is_empty() || !candidates.is_empty() || !samples.is_empty() {
        docs.push("database");
    }
    if private_visit.is_some() || !server_calls.is_empty() || !performance.is_empty() {
        docs.extend(["diagnostics", "caching"]);
    }
    // Add navigation hints only after selecting the contracts this route owns.
    for call in &server_calls {
        if let Some(target) = call["file"].as_str() {
            files.insert(target);
        }
    }
    if !components.is_empty() {
        docs.push("rendering-and-components");
    }
    if !scripts.is_empty() {
        docs.push("pulsepoint");
    }
    if !sockets.is_empty() {
        docs.push("websockets");
    }
    if !rpcs.is_empty() {
        docs.push("rpc-and-uploads");
    }
    Ok(
        json!({"path":path,"route":route,"layouts":layouts,"errors":errors,"loading":loading,
        "routePrivacyKnown":policy.is_some(),"routePolicy":"runtime","sessionPolicy":policy,"privateVisit":private_visit,"references":references,"files":files,
        "scope":"Static tags, Rust calls, candidate function references and scripts across these files, including helpers and conditional branches. Runtime execution is not inferred.",
        "database":database,"performance":performance,"serverCalls":server_calls,
        "components":components,"calls":calls,"scripts":scripts,"sockets":sockets,"rpcs":rpcs,
        "gaps":gaps,"docs":docs,"server":{"running":status["running"],"stale":status["stale"],
        "changedFiles":status["changedFiles"],"next":status["next"]},
        "browser":{"visits":visits,"problems":problems,"boot":browser["boot"]}}),
    )
}

/// A name can have multiple owners. Never choose one by iteration order.
pub fn inspect(m: &Value, kind: &str, name: &str) -> Result<Value, String> {
    index(m)?;
    if kind == "file" {
        let info = &m["context"]["files"][name];
        let routes: Vec<_> = array(m, "routes")
            .iter()
            .filter(|r| r["file"] == name)
            .collect();
        if info.is_null() && routes.is_empty() {
            return Err(
                "Use a project-relative source file from the manifest, with forward slashes."
                    .into(),
            );
        }
        let mut callers = BTreeSet::new();
        for (file, source) in index(m)?["files"].as_object().unwrap() {
            if array(source, "blocks")
                .iter()
                .any(|b| array(b, "calls").iter().any(|tag| tag["file"] == name))
            {
                callers.insert(file);
            }
        }
        return Ok(
            json!({"file":name,"routes":routes,"templates":info,"calledFrom":callers,
            "rpcs":array(m,"rpcContracts").iter().filter(|c|c["file"]==name).map(|c|with_types(c,&m["rpcTypes"])).collect::<Vec<_>>(),
            "sockets":sockets(m)?.into_iter().filter(|c|c["file"]==name).collect::<Vec<_>>()}),
        );
    }
    let entries = match kind {
        "component" => components(m)?,
        "socket" => sockets(m)?,
        "rpc" => array(m, "rpcContracts")
            .iter()
            .map(|c| with_types(c, &m["rpcTypes"]))
            .collect(),
        "job" => array(m, "jobs").to_vec(),
        "table" => array(&m["db"]["catalog"], "tables").to_vec(),
        _ => return Err("Choose file, component, socket, rpc, job or table.".into()),
    };
    let hits: Vec<_> = entries.into_iter().filter(|e| e["name"] == name).collect();
    if hits.is_empty() {
        return Err(format!(
            "No {kind} named {name} in this manifest. Check spelling and run cargo check after edits."
        ));
    }
    if kind == "table" {
        let catalog = &m["db"]["catalog"];
        return Ok(
            json!({"kind":kind,"name":name,"matches":hits,"backend":m["db"]["backend"],
            "coverage":catalog["coverage"],"source":catalog["source"],"gaps":catalog["gaps"]}),
        );
    }
    Ok(json!({"kind":kind,"name":name,"matches":hits}))
}

/// A contract with the declarations its shapes name, so one entry can be
/// read alone. The manifest keeps one copy per file; a contract names only
/// some of them, and a declaration may name others.
pub fn with_types(contract: &Value, rpc_types: &Value) -> Value {
    let mut contract = contract.clone();
    let declared = contract["file"]
        .as_str()
        .and_then(|file| rpc_types.get(file))
        .and_then(Value::as_object);
    let Some(declared) = declared else {
        return contract;
    };
    // `Page<Row>` is declared under that head and named as `Page`.
    let name = |head: &str| head.split('<').next().unwrap_or(head).to_string();
    let mut pending: Vec<String> = [
        &contract["payload"],
        &contract["response"],
        &contract["response"]["chunk"],
    ]
    .iter()
    .filter_map(|part| part["typescript"].as_str())
    .map(str::to_string)
    .collect();
    let mut types = serde_json::Map::new();
    while let Some(text) = pending.pop() {
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$')) {
            let found = declared
                .iter()
                .find(|(head, _)| name(head) == word && !types.contains_key(*head));
            if let Some((head, body)) = found {
                types.insert(head.clone(), body.clone());
                pending.extend(body.as_str().map(str::to_string));
            }
        }
    }
    if !types.is_empty() {
        contract["types"] = Value::Object(types);
    }
    contract
}

/// Report missing evidence separately from observed failures.
pub fn diagnose(m: &Value, status: &Value) -> Result<Value, String> {
    let mut gaps = Vec::new();
    for socket in sockets(m)? {
        if socket["contractComplete"] != true {
            gaps.push(json!({"kind":"socket","name":socket["name"],"file":socket["file"],"line":socket["line"],
                "issues":socket["gaps"],"next":"Check recv::<T>(), typed send values and typed_sender::<T>() delegation in websockets.md."}));
        }
    }
    for rpc in array(m, "rpcContracts") {
        for part in ["payload", "response"] {
            if let Some(state) = rpc[part]["schemaStatus"]
                .as_str()
                .filter(|s| *s != "resolved")
            {
                gaps.push(json!({"kind":"rpc","name":rpc["name"],"file":rpc["file"],"line":rpc["line"],"part":part,"schemaStatus":state,
                    "next":if state=="stream" {"Declare the event with TypedRpcStream<T> and its channel."} else {"Inspect the Rust signature and serialized fields before using this shape."}}));
            }
        }
    }
    for (file, info) in index(m)?["files"].as_object().unwrap() {
        for reason in array(info, "gaps") {
            gaps.push(json!({"kind":"template","file":file,"reason":reason,"next":"Check the html! template and rerun cargo check."}));
        }
        for block in array(info, "blocks") {
            for tag in array(block, "calls").iter().filter(|t| t["file"].is_null()) {
                gaps.push(json!({"kind":"component","name":tag["tag"],"file":file,"line":tag["line"],"next":"Verify the component import and definition."}));
            }
        }
    }
    let mut sites = BTreeMap::<&str, (u64, BTreeSet<&str>)>::new();
    for problem in array(&status["browser"], "problems") {
        if problem["atAmbiguous"] == true || problem["atOthers"].as_u64().unwrap_or(0) > 0 {
            continue;
        }
        if let [at] = array(problem, "at")
            && let Some(site) = at.as_str()
        {
            let (count, routes) = sites.entry(site).or_default();
            *count = count.saturating_add(problem["count"].as_u64().unwrap_or(1));
            routes.extend(array(problem, "routes").iter().filter_map(Value::as_str));
        }
    }
    let mut suspects: Vec<_> = sites.into_iter().collect();
    suspects.sort_by_key(|(_, (n, routes))| std::cmp::Reverse((routes.len(), *n)));
    let ranked: Vec<_> = suspects
        .into_iter()
        .take(10)
        .map(|(site, (count, routes))| json!({"at":site,"count":count,"routes":routes}))
        .collect();
    let findings: Vec<_> = array(status, "performanceNotes")
        .iter()
        .map(|note| {
            let mut finding = note.clone();
            if note["mode"] != "job"
                && let Some(pattern) = note["route"].as_str()
                && let Some(route) = array(m, "routes")
                    .iter()
                    .find(|r| r["url"] == pattern && r["kind"] == "page")
            {
                finding["file"] = route["file"].clone();
            }
            finding
        })
        .collect();
    Ok(
        json!({"contractGaps":gaps,"suspectSites":ranked,"performanceFindings":findings,"server":status}),
    )
}

/// A navigation index. Keep contract uncertainty and the need for runtime policy checks visible.
pub fn brief(view: &Value) -> Value {
    let symbols = |key: &str| {
        array(view, key)
            .iter()
            .map(|v| {
                let mut item = json!({"name":v["name"],"file":v["file"]});
                for field in ["line", "auth", "authRequired", "contractComplete", "gaps"] {
                    if let Some(value) = v.get(field) {
                        item[field] = value.clone();
                    }
                }
                item
            })
            .collect::<Vec<_>>()
    };
    json!({"path":view["path"],"file":view["route"]["file"],"pattern":view["route"]["url"],
        "routePrivacyKnown":view["routePrivacyKnown"],"sessionPolicy":view["sessionPolicy"],"privateVisit":view["privateVisit"],"files":view["files"],"components":symbols("components"),
        "rpcs":symbols("rpcs"),"sockets":symbols("sockets"),"gaps":view["gaps"],
        "performance":view["performance"],"database":view["database"],
        "visits":array(&view["browser"],"visits").len(),"problems":array(&view["browser"],"problems").len(),
        "running":view["server"]["running"],"stale":view["server"]["stale"]})
}

/// Locate literal references in the application test suite. These are
/// navigation hints only. A mention cannot establish execution or coverage.
pub fn route_at(root: &std::path::Path, m: &Value, path: &str) -> Result<Value, String> {
    let mut view = route(m, path, &crate::dev_server::status(root))?;
    let pattern = &view["route"]["url"];
    view["testReferences"] = json!(
        test_index(root, m)?
            .get(pattern.as_str().unwrap_or_default())
            .cloned()
            .unwrap_or_default()
    );
    Ok(view)
}

fn test_index(root: &std::path::Path, m: &Value) -> Result<BTreeMap<String, Vec<Value>>, String> {
    let mut references = BTreeMap::<String, Vec<Value>>::new();
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let dir = root.join("src/tests");
    let mut paths = vec![root.join("src/tests.rs")];
    if dir.canonicalize().is_ok_and(|d| d == dir) {
        paths.extend(
            std::fs::read_dir(&dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path()),
        );
    }
    paths.sort();
    for file in paths {
        if file.extension().is_none_or(|s| s != "rs")
            || !file.canonicalize().is_ok_and(|p| p == file)
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let Ok(parsed) = syn::parse_file(&text) else {
            continue;
        };
        for item in parsed.items {
            let Item::Fn(f) = item else { continue };
            if !f
                .attrs
                .iter()
                .any(|a| a.path().segments.last().is_some_and(|s| s.ident == "test"))
            {
                continue;
            }
            let mut mentions = LiteralPaths::default();
            syn::visit::Visit::visit_block(&mut mentions, &f.block);
            for pattern in mentions
                .0
                .iter()
                .filter_map(|s| matching(m, s)?["url"].as_str())
                .collect::<BTreeSet<_>>()
            {
                references.entry(pattern.to_owned()).or_default().push(json!({"file":file.strip_prefix(&root).unwrap().to_string_lossy().replace('\\',"/"),"line":f.sig.ident.span().start().line,"name":f.sig.ident.to_string()}));
            }
        }
    }
    Ok(references)
}

#[derive(Default)]
struct LiteralPaths(Vec<String>);
impl<'a> syn::visit::Visit<'a> for LiteralPaths {
    fn visit_lit_str(&mut self, lit: &'a syn::LitStr) {
        let text = lit.value();
        if text.starts_with('/') && !text.starts_with("//") {
            self.0
                .push(text.split(['?', '#']).next().unwrap().to_string());
        }
    }
}

/// Whether a `loading.rs` `covers` folder pattern (such as `/`, `/customers/[id]`,
/// `/posts/[...slug]`, or `/docs/[[...slug]]`) covers `path`.
fn loading_covers(prefix: &str, path: &str) -> bool {
    let prefix = prefix.trim_matches('/');
    if prefix.is_empty() {
        return true;
    }
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or(path)
        .trim_matches('/');
    let p_segs: Vec<&str> = prefix.split('/').collect();
    let t_segs: Vec<&str> = if path.is_empty() {
        Vec::new()
    } else {
        path.split('/').collect()
    };
    let mut i = 0;
    while i < p_segs.len() {
        match crate::route::parse_segment(p_segs[i]) {
            crate::route::Segment::Group => {
                i += 1;
            }
            crate::route::Segment::OptionalCatchAll(_) => return true,
            crate::route::Segment::CatchAll(_) => return i < t_segs.len(),
            crate::route::Segment::Dynamic(_) => {
                if i >= t_segs.len() {
                    return false;
                }
                i += 1;
            }
            crate::route::Segment::Literal(lit) => {
                if t_segs.get(i).copied() != Some(lit.as_str()) {
                    return false;
                }
                i += 1;
            }
        }
    }
    true
}

#[cfg(test)]
#[path = "tests/context.rs"]
mod tests;
