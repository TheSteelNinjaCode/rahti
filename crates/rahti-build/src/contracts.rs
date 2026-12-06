//! Source contracts for local agent tooling: each `#[rpc]` as written, and
//! the TypeScript shape of the JSON it receives and returns (see `shapes`).

use crate::shapes::{Direction, Scope, Sources, Status};
use crate::{components::Rpc, route::Kind, scanner::Entry};
use quote::ToTokens;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
use syn::{FnArg, Item, Pat, ReturnType, Type};

/// Every rpc's contract, the named types those contracts refer to, and the
/// files the types were read from.
pub struct Inventory {
    pub contracts: Value,
    /// File to `{ "Name<T>": "body" }`: the declarations a contract in that
    /// file names. A name is unique within its file, not across files.
    pub types: Value,
    /// The shapes as the macros read them, one line each:
    /// `R\tfile\trpc\ttype` for a response and `T\tfile\thead\tbody` for a
    /// declaration it names; `C\tfile\tComponent\tprops` for each component a
    /// file can call, with the props that component reads and, after a `;`,
    /// the ones a caller has to pass (see [`component_props`]), and
    /// `A\tfile\tComponent\tname:str name:slice` for its `&str` and `&[T]`
    /// parameters, which a tag's value is coerced to; then, under
    /// the file `*`, `P\t*\trpc\tfile` for every rpc and the file that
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
    // Each component a template's file can call, and the props it reads: a
    // `{…}` prop the component never reads is refused at the tag.
    let mut read_by: BTreeMap<std::path::PathBuf, BTreeMap<String, ComponentProps>> =
        BTreeMap::new();
    for file in entries
        .iter()
        .filter(|entry| entry.kind != Kind::Route)
        .map(|entry| &entry.file)
        .chain(templates)
    {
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
        for name in callable(&parsed) {
            let Some((declared, function)) = scope.component(&name) else {
                continue;
            };
            let components = read_by.entry(declared.clone()).or_insert_with(|| {
                fs::read_to_string(&declared)
                    .map(|source| component_props(&source))
                    .unwrap_or_default()
            });
            let props = components.get(&function).cloned().unwrap_or_default();
            if !props.coerced.is_empty() {
                lines.push_str(&format!("A\t{file}\t{name}\t{}\n", props.coerced.join(" ")));
            }
            // `*`: the component may read any prop.
            let read = props
                .read
                .map(|props| props.into_iter().collect::<Vec<_>>().join(" "))
                .unwrap_or_else(|| "*".to_string());
            let props = match props.required {
                Some(required) => format!("{read};{}", required.join(" ")),
                None => read,
            };
            lines.push_str(&format!("C\t{file}\t{name}\t{props}\n"));
        }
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
                    .any(|attr| attr.path().is_ident("component")) =>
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

/// What a caller of one component can be held to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ComponentProps {
    /// The props it reads, as `pp.props.name`; `None` when it may read one
    /// some way the build cannot see.
    pub read: Option<BTreeSet<String>>,
    /// The props a caller has to pass it as `{…}` bindings; `None` when that
    /// cannot be said for certain.
    pub required: Option<Vec<String>>,
    /// Each Rust parameter taken as `&str` or `&[T]`, as `name:str` or
    /// `name:slice`: a tag's `@{&owned}` for it is coerced as a call would
    /// coerce it, `&String` to `&str` and `&Vec<T>` to `&[T]`.
    pub coerced: Vec<String>,
}

/// `name:str` for each parameter of `function` taken as `&str`, and
/// `name:slice` for each taken as `&[T]`.
fn coerced(function: &syn::ItemFn) -> Vec<String> {
    function
        .sig
        .inputs
        .iter()
        .filter_map(|input| {
            let FnArg::Typed(input) = input else {
                return None;
            };
            let Pat::Ident(pattern) = &*input.pat else {
                return None;
            };
            let Type::Reference(reference) = &*input.ty else {
                return None;
            };
            if reference.mutability.is_some() {
                return None;
            }
            let kind = match &*reference.elem {
                Type::Path(path) if path.qself.is_none() && path.path.is_ident("str") => "str",
                Type::Slice(_) => "slice",
                _ => return None,
            };
            let name = pattern.ident.to_string();
            Some(format!("{}:{kind}", name.trim_start_matches("r#")))
        })
        .collect()
}

/// What each `#[component]` a file declares at its top level reads and
/// requires, by the function's name.
///
/// A component's reads are those of the templates in its own function, and
/// of the templates in every item of the file that is not a component: a
/// helper's markup may render inside any of them. Comments and strings are
/// never read, because the file is read as tokens and each template's client
/// code as JavaScript.
pub(crate) fn component_props(source: &str) -> BTreeMap<String, ComponentProps> {
    let Ok(file) = syn::parse_file(source) else {
        return BTreeMap::new();
    };
    let is_component = |item: &Item| {
        matches!(item, Item::Fn(function)
            if function.attrs.iter().any(|attr| attr.path().is_ident("component")))
    };
    let mut shared = proc_macro2::TokenStream::new();
    for item in file.items.iter().filter(|item| !is_component(item)) {
        shared.extend(item.to_token_stream());
    }
    let shared = reads_in(shared);
    file.items
        .iter()
        .filter_map(|item| match item {
            Item::Fn(function) if is_component(item) => Some(function),
            _ => None,
        })
        .map(|function| {
            let tokens = function.to_token_stream();
            let read = match (&shared, reads_in(tokens.clone())) {
                (Some(shared), Some(own)) => Some(own.union(shared).cloned().collect()),
                _ => None,
            };
            let props = ComponentProps {
                read,
                required: required_in(tokens),
                coerced: coerced(function),
            };
            (function.sig.ident.to_string(), props)
        })
        .collect()
}

/// The props the templates in `tokens` read, or `None` when a prop could be
/// read some way this cannot see: `pp.props` used whole, a template that
/// does not parse, or a `bindings` value forwarded to another component or
/// used for anything but its declaration and a spread on a plain element.
fn reads_in(tokens: proc_macro2::TokenStream) -> Option<BTreeSet<String>> {
    use rahti_js::template::ClientKind;

    if forwards_bindings(tokens.clone()) {
        return None;
    }
    let mut templates = Vec::new();
    crate::markup::find_templates(tokens, &mut templates);
    let mut names = BTreeSet::new();
    for template in templates {
        // A template `html!` refuses is the compiler's to report.
        let Ok(Ok(parsed)) = std::panic::catch_unwind(|| rahti_js::template::parse(template))
        else {
            return None;
        };
        for code in &parsed.client_code {
            let kind = match code.kind {
                ClientKind::Expression => rahti_js::Code::Expression,
                ClientKind::Handler => rahti_js::Code::Handler,
                ClientKind::Script => rahti_js::Code::Script,
            };
            let reads = rahti_js::prop_reads(kind, &code.source);
            if reads.whole {
                return None;
            }
            names.extend(reads.names.into_iter().map(|(name, _)| name));
        }
    }
    Some(names)
}

/// Whether `tokens` use the identifier `bindings` for anything but a
/// declaration (`bindings: Bindings`) and a spread on a plain element
/// (`<div @{..bindings}>`).
fn forwards_bindings(tokens: proc_macro2::TokenStream) -> bool {
    use proc_macro2::{Delimiter, Spacing, TokenTree};

    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let punct = |tree: Option<&TokenTree>, c: char| matches!(tree, Some(TokenTree::Punct(p)) if p.as_char() == c);
    for (at, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Ident(ident) if ident == "bindings" => {
                let declared = matches!(trees.get(at + 1),
                    Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Alone);
                if !declared {
                    return true;
                }
            }
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                let spread = group.delimiter() == Delimiter::Brace
                    && at >= 1
                    && punct(trees.get(at - 1), '@')
                    && inner.len() == 3
                    && punct(inner.first(), '.')
                    && punct(inner.get(1), '.')
                    && matches!(&inner[2], TokenTree::Ident(ident) if ident == "bindings");
                if spread {
                    // The tag the spread is written in: the nearest `<` before it.
                    let tag = trees[..at - 1]
                        .iter()
                        .rposition(|tree| punct(Some(tree), '<'))
                        .and_then(|open| trees.get(open + 1));
                    let plain = matches!(tag, Some(TokenTree::Ident(name))
                        if name.to_string().starts_with(|c: char| c.is_ascii_lowercase()));
                    if !plain {
                        return true;
                    }
                } else if forwards_bindings(group.stream()) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The props a caller has to pass the component whose function is `tokens`
/// as `{…}` bindings: what its `Props` type requires, less what the
/// component writes on its own root. `None` when that cannot be said for
/// certain.
///
/// It is certain for a component with one template whose script declares
/// `Props` as a plain object type, and a root element whose only spread is
/// the caller's `bindings`: every other way a prop can reach `pp.props` is
/// then written in that template.
fn required_in(tokens: proc_macro2::TokenStream) -> Option<Vec<String>> {
    use rahti_js::template::ClientKind;

    let mut templates = Vec::new();
    crate::markup::find_templates(tokens, &mut templates);
    let mut declaring = Vec::new();
    for template in templates {
        // A template `html!` refuses is the compiler's to report.
        let Ok(Ok(parsed)) = std::panic::catch_unwind(|| rahti_js::template::parse(template))
        else {
            return None;
        };
        let props = parsed
            .client_code
            .iter()
            .filter(|code| code.kind == ClientKind::Script && code.block == 0 && !code.foreign)
            .find_map(|script| crate::template_scripts::props_type(&script.source));
        if let Some(props) = props {
            declaring.push((props, parsed.root_element));
        }
    }
    let [(props, Some((written, spreads)))] = declaring.as_slice() else {
        return None;
    };
    if spreads.iter().any(|spread| spread.trim() != "bindings") {
        return None;
    }
    let written: Vec<String> = written.iter().map(|name| camel(name)).collect();
    let mut required = rahti_js::required_props(props)?;
    required.retain(|name| !written.contains(name));
    // A name with a character a line of the shapes file splits on is not one
    // a tag can be checked for.
    if required
        .iter()
        .any(|name| name.contains(|c: char| c.is_whitespace() || c == ';'))
    {
        return None;
    }
    Some(required)
}

/// `user-name` as `pp.props` names it: `userName`.
fn camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.chars() {
        match c {
            '-' => upper = true,
            c if upper => {
                out.extend(c.to_uppercase());
                upper = false;
            }
            c => out.push(c),
        }
    }
    out
}

fn functions_in<'a>(items: &'a [Item], out: &mut Vec<&'a syn::ItemFn>) {
    for item in items {
        match item {
            Item::Fn(f) if f.attrs.iter().any(|a| a.path().is_ident("rpc")) => out.push(f),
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
    let streaming = outer(success).is_some_and(|s| s.ident == "RpcStream");
    // A stream's events are whatever the handler sends: nothing declares them.
    let (response_status, response_type) = if streaming {
        ("stream", Value::Null)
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
        "authRequired": function.attrs.iter().any(|a| a.path().is_ident("rpc") && a.meta.to_token_stream().to_string().replace(' ', "") == "rpc(auth)"),
        "parameters": parameters,
        "payload": { "typescript": payload,
            "schemaStatus": if payload_resolved { "resolved" } else { "partial" } },
        "response": { "rustType": type_name(success), "fallible": fallible.is_some(),
            "transport": if streaming { "stream" } else { "json" },
            "schemaStatus": response_status, "typescript": response_type },
        "checks": { "name": "compile-time", "literalKeys": "compile-time",
            "literalValueShapes": "conservative", "dynamicValues": "server",
            "responseUsage": "compile-time for fields read off an awaited result, a state that holds one, and a `pp-for` row; typed everywhere by the script check" },
        "call": format!("pp.rpc(\"{}\", {{ … }})", signature.ident),
    })
}

#[cfg(test)]
#[path = "tests/contracts.rs"]
mod tests;
