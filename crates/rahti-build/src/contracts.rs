//! Source contracts for local agent tooling: each `#[rpc]` as written, and
//! the TypeScript shape of the JSON it receives and returns (see `shapes`).

use crate::shapes::{Direction, Scope, Sources, Status};
use crate::{components::Rpc, route::Kind, scanner::Entry};
use quote::ToTokens;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs};
use syn::{FnArg, Item, Pat, ReturnType, Type};

/// Every rpc's contract, the named types those contracts refer to, and the
/// files the types were read from.
pub struct Inventory {
    pub contracts: Value,
    pub context: Value,
    pub(crate) references: crate::context::references::References,
    /// File to `{ "Name<T>": "body" }`: the declarations a contract in that
    /// file names. A name is unique within its file, not across files.
    pub types: Value,
    /// The shapes as the macros read them, one line each:
    /// `R\tfile\trpc\ttype` for a response and `T\tfile\thead\tbody` for a
    /// declaration it names; then, under the file `*`, `P\t*\trpc\tfile` for every rpc and the file that
    /// declares it, and `G\t*\tpath\ttype` for every
    /// struct of the crate a generated module can name, and the `T\t*\t…`
    /// declarations those use.
    pub shapes: String,
    pub read: Vec<String>,
}

pub fn inventory(
    entries: &[Entry],
    components: &[Rpc],
    routes: &str,
    templates: &[String],
) -> Inventory {
    let mut files = BTreeMap::new();
    for entry in entries
        .iter()
        .filter(|e| e.kind == Kind::Page && !e.rpcs.is_empty())
    {
        files
            .entry(entry.file.clone())
            .or_insert_with(Vec::new)
            .extend(
                entry
                    .rpcs
                    .iter()
                    .map(|name| (name.clone(), "page", entry.urls.clone(), None)),
            );
    }
    for rpc in components {
        files
            .entry(rpc.file.clone())
            .or_insert_with(Vec::new)
            .push((
                rpc.name.clone(),
                "component",
                Vec::new(),
                Some(rpc.module.clone()),
            ));
    }
    let mut contracts = Vec::new();
    let mut types = serde_json::Map::new();
    let mut lines = String::new();
    let mut sources = Sources::default();
    for (file, owners) in files {
        // Which file declares each rpc, for the refusal of a call written in
        // another: known from the scan, whether or not the file parses.
        for (name, ..) in &owners {
            lines.push_str(&format!("P\t*\t{name}\t{file}\n"));
        }
        // A file that does not parse is rustc's to report, with the line the
        // mistake is on: its contracts are left out until it does.
        let Some(parsed) = fs::read_to_string(&file)
            .ok()
            .and_then(|source| syn::parse_file(&source).ok())
        else {
            continue;
        };
        let mut functions = Vec::new();
        functions_in(&parsed.items, &mut functions);
        let mut shapes = Scope::new(&mut sources, &file);
        for (name, scope, urls, module) in owners {
            // Written where the scan saw an `#[rpc]` line but syn sees no
            // such function, as inside a macro: the compiler says what it is.
            let Some(function) = functions.iter().find(|f| f.sig.ident == name) else {
                continue;
            };
            let mut contract = describe(function, &mut shapes);
            contract["scope"] = json!(scope);
            contract["file"] = json!(file);
            contract["urls"] = json!(urls);
            contract["module"] = json!(module);
            if let Some(response) = contract["response"]["typescript"].as_str() {
                lines.push_str(&format!("R\t{file}\t{name}\t{response}\n"));
            }
            contracts.push(contract);
        }
        if !shapes.types.is_empty() {
            types.insert(file.clone(), json!(shapes.types));
        }
        for (head, body) in &shapes.types {
            lines.push_str(&format!("T\t{file}\t{head}\t{body}\n"));
        }
    }
    let mut references = crate::context::references::References::default();
    let mut context = json!({"version":1,"files":{}});
    let mut pending: std::collections::VecDeque<String> = entries
        .iter()
        .map(|entry| &entry.file)
        .chain(templates)
        .cloned()
        .collect();
    let mut seen: std::collections::BTreeSet<String> = pending.iter().cloned().collect();
    // A file a function is waited on in is read too, and what it waits on:
    // the query a page is slow for is often two files away.
    while let Some(file) = &pending.pop_front() {
        let Some((source, parsed)) = fs::read_to_string(file).ok().and_then(|source| {
            let parsed = syn::parse_file(&source).ok()?;
            Some((source, parsed))
        }) else {
            continue;
        };
        // A server value whose struct is private to the file: its reads are
        // unchecked, and `html!` says so.
        if source.contains("<script>") {
            for (line, index, name) in crate::server_values::private_values(&source) {
                lines.push_str(&format!("U\t{file}\t{line}\t{index}\t{name}\n"));
            }
        }
        let mut scope = Scope::new(&mut sources, file);
        let mut imports = BTreeMap::new();
        for name in callable(&parsed) {
            let Some((declared, function)) = scope.component(&name) else {
                continue;
            };
            imports.insert(
                name.clone(),
                (
                    declared.to_string_lossy().replace('\\', "/"),
                    function.clone(),
                ),
            );
        }
        context["files"][file] = crate::context::source(file, &parsed, &imports, &mut scope);
        let url = entries
            .iter()
            .find(|e| e.kind == Kind::Page && e.page_cache && e.file == *file)
            .and_then(|e| e.urls.first())
            .map(String::as_str);
        context["files"][file]["references"] = json!(references.sites(&parsed, url));
        let helpers: Vec<String> = context["files"][file]["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|block| block["awaits"].as_array().into_iter().flatten())
            .filter_map(|call| call["file"].as_str())
            .map(str::to_string)
            .collect();
        pending.extend(helpers.into_iter().filter(|file| seen.insert(file.clone())));
    }

    // Every struct the module generated beside the routes can name, with its
    // JSON: what `rahti::shapes!` implements `rahti::shape::Shape` for, and
    // what `html!` checks a server value's reads against.
    let mut crate_wide = Scope::new(&mut sources, routes);
    if crate_wide.has_routes() {
        for (path, shape) in crate_wide.reachable() {
            lines.push_str(&format!("G\t*\t{path}\t{shape}\n"));
        }
        for (head, body) in &crate_wide.types {
            lines.push_str(&format!("T\t*\t{head}\t{body}\n"));
        }
    }
    Inventory {
        references,
        context,
        contracts: Value::Array(contracts),
        types: Value::Object(types),
        shapes: lines,
        read: sources
            .read
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect(),
    }
}

/// The names a template in this file may call a component by: each
/// `#[component]` function the file declares at its top level, and each
/// capitalised name a top-level `use` brings in.
pub(crate) fn callable(file: &syn::File) -> Vec<String> {
    fn imported(tree: &syn::UseTree, out: &mut Vec<String>) {
        match tree {
            syn::UseTree::Path(path) => imported(&path.tree, out),
            syn::UseTree::Name(name) => out.push(name.ident.to_string()),
            syn::UseTree::Rename(rename) => out.push(rename.rename.to_string()),
            syn::UseTree::Group(group) => group.items.iter().for_each(|tree| imported(tree, out)),
            syn::UseTree::Glob(_) => {}
        }
    }
    let mut names = Vec::new();
    for item in &file.items {
        match item {
            Item::Fn(function)
                if function
                    .attrs
                    .iter()
                    .any(|attr| crate::scanner::is_attribute(attr, "component")) =>
            {
                names.push(function.sig.ident.to_string());
            }
            Item::Use(item) => imported(&item.tree, &mut names),
            _ => {}
        }
    }
    names.retain(|name| name.starts_with(|c: char| c.is_ascii_uppercase()));
    names.sort();
    names.dedup();
    names
}

fn functions_in<'a>(items: &'a [Item], out: &mut Vec<&'a syn::ItemFn>) {
    for item in items {
        match item {
            Item::Fn(f)
                if f.attrs
                    .iter()
                    .any(|a| crate::scanner::is_attribute(a, "rpc")) =>
            {
                out.push(f)
            }
            Item::Mod(m) => {
                if let Some((_, items)) = &m.content {
                    functions_in(items, out);
                }
            }
            _ => {}
        }
    }
}

fn type_name(ty: &Type) -> String {
    ty.to_token_stream().to_string()
}

fn outer(ty: &Type) -> Option<&syn::PathSegment> {
    if let Type::Path(path) = ty {
        path.path.segments.last()
    } else {
        None
    }
}

fn inner<'a>(ty: &'a Type, wrapper: &str) -> Option<&'a Type> {
    let segment = outer(ty)?;
    if segment.ident != wrapper {
        return None;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|arg| {
        if let syn::GenericArgument::Type(ty) = arg {
            Some(ty)
        } else {
            None
        }
    })
}

fn describe(function: &syn::ItemFn, shapes: &mut Scope) -> Value {
    let signature = &function.sig;
    let mut payload = Vec::new();
    let mut payload_resolved = true;
    let parameters: Vec<_> = signature
        .inputs
        .iter()
        .filter_map(|arg| {
            let FnArg::Typed(arg) = arg else {
                return None;
            };
            let Pat::Ident(name) = &*arg.pat else {
                return None;
            };
            let ty = &*arg.ty;
            let optional = inner(ty, "Option");
            let files =
                inner(ty, "Vec").is_some_and(|t| outer(t).is_some_and(|s| s.ident == "RpcFile"));
            let value_type = optional.unwrap_or(ty);
            let transport = if outer(value_type).is_some_and(|s| s.ident == "RpcUpload") {
                "streaming-file"
            } else if files {
                "files"
            } else if outer(value_type).is_some_and(|s| s.ident == "RpcFile") {
                "file"
            } else {
                "json"
            };
            let required = optional.is_none() && !files;
            let shape = shapes.shape(ty, Direction::Receive);
            payload.push(format!(
                "{}{}: {}",
                name.ident,
                if required { "" } else { "?" },
                shape.typescript
            ));
            payload_resolved &= shape.status == Status::Resolved;
            Some(json!({
                "name": name.ident.to_string(), "rustType": type_name(ty),
                "required": required,
                "transport": transport, "schemaStatus": shape.status.label(),
                "typescript": shape.typescript,
            }))
        })
        .collect();
    let output: Type = match &signature.output {
        ReturnType::Default => syn::parse_quote!(()),
        ReturnType::Type(_, ty) => (**ty).clone(),
    };
    let fallible = inner(&output, "Result");
    let success = fallible.unwrap_or(&output);
    let event = inner(success, "TypedRpcStream");
    let streaming = event.is_some();
    let mut chunk = Value::Null;
    let (response_status, response_type) = if let Some(ty) = event {
        let shape = shapes.shape(ty, Direction::Send);
        chunk = json!({"rustType":type_name(ty),"typescript":shape.typescript,"schemaStatus":shape.status.label()});
        (shape.status.label(), Value::Null)
    } else {
        let shape = shapes.shape(success, Direction::Send);
        (shape.status.label(), json!(shape.typescript))
    };
    let payload = if payload.is_empty() {
        "{}".to_string()
    } else {
        format!("{{ {} }}", payload.join("; "))
    };
    json!({
        "name": signature.ident.to_string(),
        "line": signature.ident.span().start().line,
        "column": signature.ident.span().start().column + 1,
        "authRequired": function.attrs.iter().any(|a| crate::scanner::is_attribute(a, "rpc")
            && a.meta.require_list().is_ok_and(|list| list.tokens.to_string() == "auth")),
        "parameters": parameters,
        "payload": { "typescript": payload,
            "schemaStatus": if payload_resolved { "resolved" } else { "partial" } },
        "response": { "rustType": type_name(success), "fallible": fallible.is_some(),
            "transport": if streaming { "stream" } else { "json" },
            "schemaStatus": response_status, "typescript": response_type, "chunk":chunk },
        "checks": { "name": "compile-time", "literalKeys": "compile-time",
            "literalValueShapes": "conservative", "dynamicValues": "server",
            "responseUsage": "compile-time for fields read off an awaited result, a state that holds one, and a `pp-for` row; typed everywhere by the script check" },
        "call": format!("pp.rpc(\"{}\", {{ … }})", signature.ident),
    })
}

#[cfg(test)]
#[path = "tests/contracts.rs"]
mod tests;
