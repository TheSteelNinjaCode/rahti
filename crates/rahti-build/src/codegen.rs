//! Phase 2: turn the scanned routes into Rust source and a manifest.

use crate::Config;
use crate::components::Rpc;
use crate::route::{self, Kind};
use crate::scanner::{Entry, layout_chain, root_layout};

#[cfg(test)]
#[path = "tests/codegen.rs"]
mod tests;

/// `#[path]` on a module in `src/routes.rs` resolves relative to `src/`,
/// so the crate-root-relative path loses its `src/` prefix.
fn module_path(file: &str) -> &str {
    file.strip_prefix("src/").unwrap_or_else(|| {
        panic!(
            "rahti: {file} lives outside `src/`, so the generated router \
             cannot reach it. Move the app directory under `src/`."
        )
    })
}

/// Routable entries, ordered static -> dynamic -> catch-all, then by URL.
/// Cosmetic only: axum ranks matches itself.
fn ordered(entries: &[Entry]) -> Vec<(&Entry, &String)> {
    let mut pairs: Vec<(&Entry, &String)> = entries
        .iter()
        .filter(|e| e.kind.is_routable())
        .flat_map(|e| e.urls.iter().map(move |u| (e, u)))
        .collect();
    pairs.sort_by_key(|(_, url)| (route::rank(url), url.len(), (*url).clone()));
    pairs
}

/// The `error.rs` that catches this page's failures: the deepest one at or
/// above it. Nearest boundary wins, as in Next.js.
fn error_boundary<'a>(entry: &Entry, entries: &'a [Entry]) -> Option<&'a Entry> {
    if entry.kind != Kind::Page {
        return None;
    }
    entries
        .iter()
        .filter(|e| {
            e.kind == Kind::Error && e.native == entry.native && route::covers(&e.dirs, &entry.dirs)
        })
        .max_by_key(|e| e.dirs.len())
}

/// The `loading.rs` files, each with the folder path it covers.
///
/// A loading region belongs to no route group: the client picks one at the
/// start of a navigation, from whatever the app installed, by matching the
/// path being opened against each folder, `[id]` matching any one segment.
/// So every one of them is emitted, sorted by path so the generated list is
/// the same for the same tree.
fn loading_regions(entries: &[Entry]) -> Vec<(String, &Entry)> {
    let mut regions: Vec<(String, &Entry)> = entries
        .iter()
        .filter(|e| e.kind == Kind::Loading)
        .map(|e| (route::folder_path(&e.dirs), e))
        .collect();
    regions.sort_by(|a, b| a.0.cmp(&b.0));
    regions
}

/// Wrap `inner` in a chain of layout calls, outermost layout applied last.
fn nest_calls(chain: &[&Entry], inner: &str) -> String {
    chain.iter().fold(inner.to_string(), |acc, layout| {
        format!("{}::layout({acc})", layout.module)
    })
}

/// `.route(..)` for one URL, method chain included.
fn route_line(entry: &Entry, url: &str) -> String {
    let handler = match entry.kind {
        Kind::Route => {
            let mut chain = String::new();
            for (i, method) in entry.methods.iter().enumerate() {
                if i == 0 {
                    chain.push_str(&format!(
                        "::rahti::convention::route(\"{}\", axum::routing::MethodFilter::{}, {}::{method})",
                        entry.file,
                        method.to_uppercase(),
                        entry.module
                    ));
                } else {
                    chain.push_str(&format!(
                        ".merge(::rahti::convention::route(\"{}\", axum::routing::MethodFilter::{}, {}::{method}))",
                        entry.file,
                        method.to_uppercase(),
                        entry.module
                    ));
                }
            }
            chain.push_str(".fallback(::rahti::method_not_allowed)");
            chain
        }
        _ => {
            let mut route = format!(
                "::rahti::convention::page(\"{}\", {}::page)",
                entry.file, entry.module
            );
            if entry.metadata {
                route.push_str(&format!(
                    ".layer(axum::middleware::map_response(|res| \
                     ::rahti::apply_metadata({}::metadata(), res)))",
                    entry.module
                ));
            }
            route
        }
    };
    format!(".route(\"{url}\", {handler})")
}

/// Pages that declare at least one `#[rpc]`, in the order they are routed.
fn callable(entries: &[Entry]) -> Vec<&Entry> {
    let mut pages: Vec<&Entry> = entries
        .iter()
        .filter(|e| e.kind == Kind::Page && !e.rpcs.is_empty())
        .collect();
    pages.sort_by_key(|e| e.file.clone());
    pages
}

/// What one URL answers.
///
/// In an app with an rpc anywhere (`rpcs`), every page answers POST: an rpc
/// call arrives on the URL of the page it is made from, and one that names no
/// rpc there is answered 404 like any other unknown name, rather than refused
/// for its method.
fn methods_of(entry: &Entry, rpcs: bool) -> Vec<String> {
    match entry.kind {
        Kind::Route => entry.methods.iter().map(|m| m.to_uppercase()).collect(),
        Kind::Page if rpcs => vec!["GET".to_string(), "POST".to_string()],
        _ => vec!["GET".to_string()],
    }
}

/// Whether any page or component declares an rpc.
fn any_rpc(entries: &[Entry], component_rpcs: &[Rpc]) -> bool {
    !component_rpcs.is_empty() || entries.iter().any(|entry| !entry.rpcs.is_empty())
}

/// Reading who is being called, which every dispatcher starts with.
///
/// The name and the CSRF check are headers, so this touches no part of the
/// body: reading it belongs to the shim, which is the only thing that knows
/// whether its rpc wants the file spooled or handed over as it arrives.
fn read_name() -> String {
    let mut out = String::new();
    out.push_str("    let name = match ::rahti::rpc_name(req.headers()) {\n");
    out.push_str("        Ok(name) => name,\n");
    out.push_str("        Err(res) => return res,\n");
    out.push_str("    };\n");
    out
}

/// The POST handler for one page's rpcs.
///
/// A `match` on the name the client sent, written out at build time — the
/// dispatch a registry would do at runtime, done by the compiler instead.
///
/// A name the page does not have falls through to the components, because the
/// components on this page post to this URL too and the page cannot know which
/// of them it rendered.
fn dispatcher(entry: &Entry, components: bool) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "/// The rpcs of {}, reached by POST on its own URL.\n",
        entry.file
    ));
    out.push_str(&format!(
        "async fn rpc_{}(req: axum::extract::Request) -> axum::response::Response {{\n",
        entry.module
    ));
    out.push_str(&read_name());
    out.push_str("    match name.as_str() {\n");
    for name in &entry.rpcs {
        out.push_str(&format!(
            "        \"{name}\" => {}::__rahti_rpc_{name}(req).await,\n",
            entry.module
        ));
    }
    if components {
        out.push_str("        _ => component_rpc(&name, req).await,\n");
    } else {
        out.push_str("        other => ::rahti::rpc_unknown(other),\n");
    }
    out.push_str("    }\n}\n\n");
    out
}

/// Every rpc name declared by a `page.rs`, sorted so the generated list is
/// the same for the same tree.
fn page_rpc_names(entries: &[Entry]) -> Vec<String> {
    let mut names: Vec<String> = entries
        .iter()
        .filter(|e| e.kind == Kind::Page)
        .flat_map(|e| e.rpcs.iter().cloned())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The dispatcher every page falls through to.
///
/// A component is rendered by whoever calls it, so its rpcs belong to no URL
/// of their own: the client posts to the page it is on, and that page hands
/// the name here.
///
/// Unlike a page's rpcs, these are not matched by name in generated code.
/// They are looked up in the link-time registry every `#[rpc]` submits to,
/// so one dispatcher answers for every component in the binary, whatever
/// file it was written in.
///
/// `PAGE_RPCS` is the exclusion that keeps a page's rpc to its own URL: the
/// registry holds those too, and without it any page could answer any other
/// page's rpc by falling through to here.
fn component_dispatcher(rpcs: &[Rpc], page_rpcs: &[String]) -> String {
    let mut out = String::new();

    out.push_str("/// The app's own page rpcs, which the registry fallback must not answer:\n");
    out.push_str("/// a page's rpc belongs to that page's URL.\n");
    out.push_str("const PAGE_RPCS: &[&str] = &[\n");
    for name in page_rpcs {
        out.push_str(&format!("    \"{name}\",\n"));
    }
    out.push_str("];\n\n");

    out.push_str("/// The rpcs written beside a component, reached from whatever page\n");
    out.push_str("/// rendered it.\n");
    out.push_str("///\n");
    for rpc in rpcs {
        out.push_str(&format!("/// - `{}` — {}\n", rpc.name, rpc.file));
    }
    out.push_str(
        "async fn component_rpc(name: &str, req: axum::extract::Request) \
         -> axum::response::Response {\n",
    );
    out.push_str("    ::rahti::dispatch_registered(name, PAGE_RPCS, req).await\n");
    out.push_str("}\n\n");
    out
}

/// The POST handler of every page with no `#[rpc]` of its own: written only
/// when such a page exists, so the router never carries one nothing uses.
///
/// Every page answers POST, so a call to one is an rpc call however the page
/// was written: a page that declares none answers for the components it
/// renders, or, in an app whose components declare none either, that no rpc
/// of that name exists — the 404 an unknown name gets on any other page.
fn page_without_rpcs(components: bool) -> String {
    let mut out = String::new();
    if components {
        out.push_str("/// A page with no rpcs of its own, answering for the components it\n");
        out.push_str("/// renders.\n");
    } else {
        out.push_str("/// A page with no rpcs, answering an rpc call as any page answers a\n");
        out.push_str("/// name it does not have.\n");
    }
    out.push_str(&format!(
        "async fn {}(req: axum::extract::Request) -> axum::response::Response {{\n",
        no_rpcs_handler(components)
    ));
    out.push_str(&read_name());
    if components {
        out.push_str("    component_rpc(&name, req).await\n}\n\n");
    } else {
        out.push_str("    ::rahti::rpc_unknown(&name)\n}\n\n");
    }
    out
}

/// The name of [`page_without_rpcs`].
fn no_rpcs_handler(components: bool) -> &'static str {
    if components {
        "rpc_components"
    } else {
        "rpc_none"
    }
}

/// Several layers as one `.layer((…))` call, outermost first.
///
/// One call rather than one per layer: axum boxes a router's routes again
/// for every `layer` call, and each box copies the chain inside it on every
/// request. A tuple of layers is one layer, so the stack is boxed once.
fn layer_stack(layers: &[String]) -> String {
    match layers {
        [] => String::new(),
        [only] => format!("        .layer({only})\n"),
        _ => format!("        .layer({})\n", layer_tuple(layers, 3)),
    }
}

/// `layers` as a tuple expression. A tuple is a layer up to sixteen members,
/// so a longer stack continues in a tuple that is its sixteenth.
fn layer_tuple(layers: &[String], depth: usize) -> String {
    const MEMBERS: usize = 16;
    let indent = "    ".repeat(depth);
    let (head, rest) = if layers.len() > MEMBERS {
        layers.split_at(MEMBERS - 1)
    } else {
        (layers, &[] as &[String])
    };
    let mut out = String::from("(\n");
    for layer in head {
        out.push_str(&format!("{indent}{layer},\n"));
    }
    if !rest.is_empty() {
        out.push_str(&format!("{indent}{},\n", layer_tuple(rest, depth + 1)));
    }
    out.push_str(&format!("{})", "    ".repeat(depth - 1)));
    out
}

/// The service an unclaimed path reaches: a public file, then the
/// application's `not-found.rs` when it has one, indented `depth` levels.
/// The 404 runs under the auth guard, so it is rendered for the visitor who
/// asked: a layout reads the session there as it does on every page.
///
/// The 404 renders the root layout, so the components there post their rpcs
/// to whatever URL the visitor mistyped. When the app has component rpcs, a
/// POST to an unclaimed path is dispatched as one, through the application
/// pipeline as on any page; `ServeDir` would otherwise answer it 405. That
/// service is `ServeDir`'s `fallback`, not its `not_found_service`, which
/// would force the rpc's answer to 404: `not_found` sets its own status.
fn fallback_service(has_not_found: bool, components: bool, depth: usize) -> String {
    let indent = "    ".repeat(depth);
    let inner = "    ".repeat(depth + 1);
    // What answers a path with nothing there. `public_files` sends a GET or
    // HEAD it already knows is missing straight to it; the file server sends
    // it the rest of what it cannot serve.
    let missing = |at: &str| -> String {
        if has_not_found && components {
            format!(
                "axum::routing::post_service(\n\
                 {at}    axum::routing::post(rpc_components).layer(\n\
                 {at}        ::rahti::request_pipeline::layer(::rahti::request_pipeline::state()),\n\
                 {at}    ),\n\
                 {at})\n\
                 {at}.fallback(not_found)\n\
                 {at}.layer(::rahti::auth_guard())"
            )
        } else if has_not_found {
            "axum::routing::any(not_found).layer(::rahti::auth_guard())".to_string()
        } else {
            "axum::routing::any(|| async { axum::http::StatusCode::NOT_FOUND })".to_string()
        }
    };
    let mut files =
        format!("{inner}tower_http::services::ServeDir::new(::rahti::public_dir(PUBLIC_DIR))");
    let deeper = "    ".repeat(depth + 3);
    if has_not_found && components {
        files.push_str(&format!(
            "\n{inner}    .call_fallback_on_method_not_allowed(true)\n\
             {inner}    .fallback(\n\
             {inner}        {}\n\
             {inner}    )",
            missing(&deeper)
        ));
    } else if has_not_found {
        files.push_str(&format!(
            "\n{inner}    .not_found_service({})",
            missing(&deeper)
        ));
    }
    format!(
        "{indent}::rahti::public_files(\n\
         {files},\n\
         {inner}{},\n\
         {indent})\n",
        missing(&inner)
    )
}

/// The layers every dynamic-route group and the rpc router carry outside
/// their own, outermost first.
///
/// The auth layer is always there, unlike the CSRF layer: an app that never
/// calls `rahti::auth::configure` gets the default policy, under which no
/// route is private and the layer does nothing but look for a cookie that is
/// not there. Making it conditional would mean a project could not call
/// `auth::sign_in` until it had first configured a policy it did not need.
fn request_layers(config: &Config) -> Vec<String> {
    let mut layers = Vec::new();
    if config.i18n.is_some() {
        layers.push(
            "axum::middleware::from_fn_with_state(i18n.clone(), ::rahti::i18n::middleware)"
                .to_string(),
        );
    }
    // Outermost of a group's own layers, so a route the policy refuses is a
    // redirect rather than a redirect wrapped in a document — and so the
    // session is decoded before the layouts that may want to render the
    // visitor's name.
    //
    // Here rather than over the whole router because `public/` is served by
    // the fallback below it: a stylesheet needs no session, and an
    // all-private app whose stylesheet redirected to the sign-in page would
    // render that page unstyled.
    layers.push("::rahti::auth_guard()".to_string());
    // Application middleware sees matched dynamic requests only. Keep it
    // immediately inside auth: a user step may stop dispatch, but it may
    // never answer a protected route before the framework checks the
    // session. Its response remains outside layouts and page caching.
    layers.push("::rahti::request_pipeline::layer(::rahti::request_pipeline::state())".to_string());
    layers
}

/// Routes that share the same wrapping, and so the same sub-router.
struct Group<'a> {
    chain: Vec<&'a Entry>,
    boundary: Option<&'a Entry>,
    cache: Option<&'a Entry>,
    lines: Vec<String>,
}

/// The generated router with each of `refusals` written into it as a
/// `compile_error!`, below its header.
///
/// A mistake only the build can see — two rpcs under one name — is reported
/// this way rather than by failing the build script: the compiler prints it
/// as one error among its own, and a failed compile is what `cargo rahti
/// restart` keeps the running server through.
pub fn refused(refusals: &[String], routes: String) -> String {
    if refusals.is_empty() {
        return routes;
    }
    let errors: String = refusals
        .iter()
        .map(|refusal| format!("compile_error!({refusal:?});\n"))
        .collect();
    match routes.find("\n\n") {
        Some(at) => format!("{}\n\n{errors}{}", &routes[..at], &routes[at..]),
        None => format!("{errors}{routes}"),
    }
}

pub fn routes_rs(
    entries: &[Entry],
    component_rpcs: &[Rpc],
    sockets: &[Rpc],
    config: &Config,
) -> String {
    let mut out = String::new();
    let has_components = !component_rpcs.is_empty();

    out.push_str("// @generated by rahti-build — do not edit.\n");
    out.push_str("// Regenerated on every build from ");
    out.push_str(&config.app_dir);
    out.push_str("/\n\n");
    out.push_str("use axum::Router;\n\n");
    if config.a2a {
        out.push_str("#[path = \"a2a_agent.rs\"]\nmod a2a_agent;\n\n");
    }

    out.push_str("/// Host from rahti.config.json.\n");
    out.push_str(&format!("pub const HOST: &str = \"{}\";\n", config.host));
    out.push_str("/// Port from rahti.config.json.\n");
    out.push_str(&format!("pub const PORT: u16 = {};\n", config.port));
    out.push_str("/// Static asset root from rahti.config.json.\n");
    out.push_str(&format!(
        "pub const PUBLIC_DIR: &str = \"{}\";\n\n",
        config.public_dir
    ));

    let not_found = entries
        .iter()
        .find(|e| e.kind == Kind::NotFound && e.dirs.is_empty());

    // Only files the router actually calls get a module. A layout counts
    // once some page below it inherits it.
    // A layout above another layout's document is inherited by nothing, so
    // membership of a real chain — not mere ancestry — is what counts.
    let used_layouts: Vec<&Entry> = entries
        .iter()
        .filter(|l| {
            l.kind == Kind::Layout
                && entries
                    .iter()
                    .any(|e| layout_chain(e, entries).iter().any(|c| c.file == l.file))
        })
        .collect();

    let used_errors: Vec<&Entry> = entries
        .iter()
        .filter(|e| {
            e.kind == Kind::Error
                && entries
                    .iter()
                    .any(|p| error_boundary(p, entries).is_some_and(|b| b.file == e.file))
        })
        .collect();

    let wired: Vec<&Entry> = entries
        .iter()
        .filter(|e| {
            e.kind.is_routable()
                || (e.kind == Kind::NotFound && e.dirs.is_empty())
                || e.kind == Kind::Loading
                || used_layouts.iter().any(|l| l.file == e.file)
                || used_errors.iter().any(|b| b.file == e.file)
        })
        .collect();

    for entry in &wired {
        out.push_str(&format!(
            "#[path = \"{}\"]\nmod {};\n",
            module_path(&entry.file),
            entry.module
        ));
    }
    out.push('\n');

    // `ROOT_LAYOUT` is read from the file's text by the scanner, and nothing
    // in Rust would otherwise name it. Naming it here keeps the dead-code lint
    // on for the whole application without a layout having to silence it.
    let declared_roots: Vec<&&Entry> = wired
        .iter()
        .filter(|e| {
            e.kind == Kind::Layout
                && e.root
                && !e.dirs.is_empty()
                && !(e.native.is_some() && e.dirs.len() == 2)
        })
        .collect();
    for layout in &declared_roots {
        out.push_str(&format!(
            "const _: bool = {}::ROOT_LAYOUT;\n",
            layout.module
        ));
    }
    if !declared_roots.is_empty() {
        out.push('\n');
    }

    // Routes sharing a layout chain and an error boundary share a
    // sub-router, because both are layers and a layer covers a whole router.
    let mut groups: Vec<Group> = Vec::new();
    for (entry, url) in ordered(entries) {
        let chain = layout_chain(entry, entries);
        let boundary = error_boundary(entry, entries);
        let cache = entry.page_cache.then_some(entry);
        let line = route_line(entry, url);
        match groups.iter_mut().find(|g| {
            g.boundary.map(|b| &b.file) == boundary.map(|b| &b.file)
                && g.cache.map(|entry| &entry.file) == cache.map(|entry| &entry.file)
                && g.chain
                    .iter()
                    .map(|e| &e.file)
                    .eq(chain.iter().map(|e| &e.file))
        }) {
            Some(group) => group.lines.push(line),
            None => groups.push(Group {
                chain,
                boundary,
                cache,
                lines: vec![line],
            }),
        }
    }

    if let Some(nf) = not_found {
        let as_page = Entry {
            kind: Kind::Page,
            ..nf.clone()
        };
        let chain = layout_chain(&as_page, entries);
        out.push_str("/// The 404 handler, wrapped in the layouts at the app root.\n");
        out.push_str("///\n");
        out.push_str("/// Called below the static-file fallback rather than inside a route\n");
        out.push_str("/// group, so its layouts are applied here instead of as layers.\n");
        out.push_str("async fn not_found() -> impl axum::response::IntoResponse {\n");
        out.push_str("    (\n        axum::http::StatusCode::NOT_FOUND,\n        ");
        let nested = nest_calls(&chain, &format!("{}::not_found().await", nf.module));
        match root_layout(&as_page, entries) {
            // The route a page's layers would build: each layout rendered
            // with its slot, root first, then the 404 page.
            Some(_) => {
                let mut sources: Vec<String> = chain
                    .iter()
                    .filter(|entry| entry.metadata)
                    .map(|entry| format!("{}::metadata()", entry.module))
                    .collect();
                if nf.metadata {
                    sources.push(format!("{}::metadata()", nf.module));
                }
                let metadata = sources
                    .into_iter()
                    .fold("::rahti::Metadata::new()".to_string(), |merged, source| {
                        format!("::rahti::merge_metadata({merged}, {source})")
                    });
                let route: Vec<String> = chain
                    .iter()
                    .rev()
                    .map(|layout| format!("{}::layout(::rahti::slot())", layout.module))
                    .chain([format!("{}::not_found().await", nf.module)])
                    .collect();
                out.push_str(&format!(
                    "::rahti::root_document_metadata(vec![{}], {metadata})",
                    route.join(", ")
                ));
            }
            None => out.push_str(&nested),
        }
        out.push_str(",\n    )\n}\n\n");
    }

    let with_rpcs = callable(entries);
    if has_components {
        out.push_str(&component_dispatcher(
            component_rpcs,
            &page_rpc_names(entries),
        ));
    }
    for entry in &with_rpcs {
        out.push_str(&dispatcher(entry, has_components));
    }

    // Once the app has an rpc, every page answers POST: a component may be
    // rendered on it, and a call naming no rpc there is a 404 like any unknown
    // name. An app with none has no rpc endpoint, and pays for none.
    let posting: Vec<&Entry> = if has_components || !with_rpcs.is_empty() {
        let mut pages: Vec<&Entry> = entries.iter().filter(|e| e.kind == Kind::Page).collect();
        pages.sort_by_key(|e| e.file.clone());
        pages
    } else {
        Vec::new()
    };
    // The 404 answers component rpcs too (see `fallback_service`).
    if posting.iter().any(|entry| entry.rpcs.is_empty()) || (has_components && not_found.is_some())
    {
        out.push_str(&page_without_rpcs(has_components));
    }

    let mut static_pages: Vec<&Entry> = entries
        .iter()
        .filter(|entry| entry.kind == Kind::Page && entry.native.is_none())
        .collect();
    static_pages.sort_by(|a, b| a.file.cmp(&b.file));
    out.push_str("/// Pages the in-process static exporter considers.\n");
    out.push_str("pub async fn static_routes() -> Vec<::rahti::StaticRoute> {\n");
    out.push_str("    vec![\n");
    for page in static_pages {
        if page.urls.iter().any(|url| url.contains('{')) {
            let patterns = page
                .urls
                .iter()
                .map(|url| format!("\"{url}\""))
                .collect::<Vec<_>>()
                .join(", ");
            let locale_only = config.i18n.is_some() && crate::scanner::locale_only(&page.urls);
            if locale_only {
                let paths = page
                    .urls
                    .iter()
                    .flat_map(|url| {
                        config.i18n.iter().flat_map(move |i18n| {
                            i18n.locales.iter().map(move |locale| {
                                url.replace("{locale}", locale).replace("{lang}", locale)
                            })
                        })
                    })
                    .map(|path| format!("{path:?}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!(
                    "        ::rahti::StaticRoute::dynamic(&[{patterns}], vec![{paths}]),\n"
                ));
            } else if page.static_paths {
                out.push_str(&format!(
                    "        ::rahti::StaticRoute::dynamic(&[{patterns}], {}::static_paths().await),\n",
                    page.module
                ));
            } else {
                out.push_str(&format!(
                    "        ::rahti::StaticRoute::undeclared(&[{patterns}]),\n"
                ));
            }
        } else {
            for url in &page.urls {
                out.push_str(&format!(
                    "        ::rahti::StaticRoute::fixed(\"{url}\"),\n"
                ));
            }
        }
    }
    out.push_str("    ]\n}\n\n");

    out.push_str("/// The application router, built from the file tree.\n");
    out.push_str("///\n");
    for (entry, url) in ordered(entries) {
        let methods = methods_of(entry, any_rpc(entries, component_rpcs)).join(", ");
        let chain = layout_chain(entry, entries);
        let mut notes = Vec::new();
        if !chain.is_empty() {
            notes.push(format!(
                "layouts: {}",
                chain
                    .iter()
                    .map(|l| l.file.as_str())
                    .collect::<Vec<_>>()
                    .join(" > ")
            ));
        }
        if let Some(boundary) = error_boundary(entry, entries) {
            notes.push(format!("errors: {}", boundary.file));
        }
        if !entry.rpcs.is_empty() {
            notes.push(format!("rpc: {}", entry.rpcs.join(", ")));
        }
        let via = if notes.is_empty() {
            String::new()
        } else {
            format!(" ({})", notes.join("; "))
        };
        out.push_str(&format!(
            "/// - `{url}` [{methods}] — {}{via}\n",
            entry.file
        ));
    }
    out.push_str("///\n");
    if has_components {
        out.push_str("/// Every page above also answers the component rpcs, because a\n");
        out.push_str("/// component posts to the page it was rendered on: ");
        out.push_str(
            &component_rpcs
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        );
        out.push_str(".\n///\n");
    }
    if !sockets.is_empty() {
        out.push_str(&format!(
            "/// Every `#[socket]` connects on `{}?name=…`, dispatched from the\n",
            "/__pulsepoint/ws"
        ));
        out.push_str("/// link-time registry by name alone:\n");
        for socket in sockets {
            out.push_str(&format!("/// - `{}` — {}\n", socket.name, socket.file));
        }
        out.push_str("///\n");
    }
    let regions = loading_regions(entries);
    if !regions.is_empty() {
        out.push_str("/// While a navigation is in flight the client shows the deepest\n");
        out.push_str("/// loading region covering the path being opened:\n");
        for (url, entry) in &regions {
            out.push_str(&format!("/// - `{url}` and below — {}\n", entry.file));
        }
        out.push_str("///\n");
    }

    out.push_str("/// Anything the routes above do not claim falls through to `");
    out.push_str(&config.public_dir);
    out.push_str("/`.\n");
    out.push_str("pub fn router() -> Router {\n");

    if has_components {
        // The build checks the names it scanned; this checks the names the
        // linker actually assembled. Two `#[rpc]`s reaching one binary under
        // one name would have whichever the linker placed first answer for
        // both, so the whole set is checked once, here, where everything that
        // will ever be linked in is present.
        out.push_str("    ::rahti::check_rpc_names(PAGE_RPCS);\n\n");
    }

    // Rendered once and held, then written into every root document: a
    // loading region takes no arguments, so it cannot differ between two
    // requests. Before the router is assembled only for readability — nothing
    // can be navigating yet.
    if !regions.is_empty() {
        out.push_str("    // The `loading.rs` files, each with the route it stands in for.\n");
        out.push_str("    ::rahti::install_loading(&[\n");
        for (url, entry) in &regions {
            out.push_str(&format!(
                "        (\"{url}\", {}::loading as fn() -> ::rahti::Html),\n",
                entry.module
            ));
        }
        out.push_str("    ]);\n\n");
    }

    // The version `rahti::asset` writes into a URL, hashed once from the
    // public directory and the client registry, and the entry script's
    // imports for every document to name as module preloads.
    out.push_str("    ::rahti::install_assets(&::rahti::public_dir(PUBLIC_DIR));\n\n");

    // One immutable snapshot supplies the probes and the outer lifecycle
    // middleware, so configuration cannot differ between them.
    out.push_str(
        "    let observability = ::rahti::observability::state(\n        \
         env!(\"CARGO_PKG_NAME\"),\n        \
         ::rahti::public_dir(PUBLIC_DIR),\n    );\n\n",
    );

    if let Some(i18n) = &config.i18n {
        let locales = i18n
            .locales
            .iter()
            .map(|locale| format!("{locale:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str("    // Validated Fluent catalogs embedded by rahti-build.\n");
        out.push_str(&format!(
            "    let i18n = ::rahti::i18n::state({:?}, &[{}], &[\n",
            i18n.default, locales
        ));
        for (locale, fallbacks) in &i18n.fallbacks {
            let fallbacks = fallbacks
                .iter()
                .map(|fallback| format!("{fallback:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(
                "        ::rahti::i18n::FallbackSource {{ locale: {locale:?}, fallbacks: &[{fallbacks}] }},\n"
            ));
        }
        out.push_str("    ], &[\n");
        for resource in &i18n.resources {
            out.push_str(&format!(
                "        ::rahti::i18n::ResourceSource {{ locale: {:?}, source: {:?} }},\n",
                resource.locale, resource.source
            ));
        }
        out.push_str("    ]);\n");
        // A root `[locale]` segment claims every one-segment path. One that
        // names no locale (`/favicon.ico`, a typo) goes where an unclaimed
        // path goes: a public file, then the application's 404.
        out.push_str("    i18n.fall_through_to(axum::Router::new().fallback_service(\n");
        out.push_str(&fallback_service(not_found.is_some(), has_components, 2));
        out.push_str("    ));\n");
        // The routes it serves, so a sign-in target given on a request
        // without a locale segment is localized when only that form exists.
        out.push_str("    i18n.serves(&[\n");
        for (_, url) in ordered(entries) {
            out.push_str(&format!("        {url:?},\n"));
        }
        out.push_str("    ]);\n\n");
    }

    for (i, group) in groups.iter().enumerate() {
        let mut wrapping: Vec<&str> = group.chain.iter().map(|l| l.file.as_str()).collect();
        if let Some(boundary) = group.boundary {
            wrapping.push(boundary.file.as_str());
        }
        let label = if wrapping.is_empty() {
            "No layout, no error boundary.".to_string()
        } else {
            wrapping.join(" > ")
        };
        out.push_str(&format!(
            "    // {label}\n    let group_{i} = Router::new()\n"
        ));
        for line in &group.lines {
            out.push_str(&format!("        {line}\n"));
        }

        // Layers are emitted innermost first: a later `.layer` sits further
        // out, so this is the order a response climbs on its way back.
        let depth = group.boundary.map(|b| b.dirs.len());
        let layer_layout = |layout: &Entry| {
            if layout.metadata {
                format!(
                    "        .layer(axum::middleware::map_response(|res| \
                     ::rahti::apply_layout_metadata({}::layout, {}::metadata(), res)))\n",
                    layout.module, layout.module
                )
            } else {
                format!(
                    "        .layer(axum::middleware::map_response(|res| \
                     ::rahti::apply_layout({}::layout, res)))\n",
                    layout.module
                )
            }
        };

        // The outermost layout owns the document, so it is applied apart from
        // the rest: last of all, and with the identity the client navigation
        // compares. `nested` is everything below it.
        let (root, nested) = match group.chain.split_first() {
            Some((root, nested)) => (Some(*root), nested),
            None => (None, &[] as &[&Entry]),
        };

        if let Some(boundary) = group.boundary {
            // Closest to the handler, so a panic becomes a response the
            // boundary above can render instead of killing the connection.
            out.push_str(
                "        .layer(tower_http::catch_panic::CatchPanicLayer::custom(\
                 ::rahti::panic_response))\n",
            );
            // Layouts below the boundary belong to the subtree that failed,
            // so the error UI replaces them rather than sitting inside them.
            for layout in nested.iter().rev() {
                if layout.dirs.len() > depth.unwrap() {
                    out.push_str(&layer_layout(layout));
                }
            }
            out.push_str(&format!(
                "        .layer(axum::middleware::map_response(|res| \
                 ::rahti::apply_error({}::error, res)))\n",
                boundary.module
            ));
        }

        for layout in nested.iter().rev() {
            if depth.is_none_or(|d| layout.dirs.len() <= d) {
                out.push_str(&layer_layout(layout));
            }
        }

        // Outside the boundary even when the boundary sits above it in the
        // tree: an error page is still a page, and it needs the document.
        if let Some(root) = root {
            if root.metadata {
                out.push_str(&format!(
                    "        .layer(axum::middleware::map_response(|res| \
                     ::rahti::apply_root_layout_metadata({}::layout, {}::metadata(), res)))\n",
                    root.module, root.module
                ));
            } else {
                out.push_str(&format!(
                    "        .layer(axum::middleware::map_response(|res| \
                     ::rahti::apply_root_layout({}::layout, res)))\n",
                    root.module
                ));
            }
        }

        // The group's request layers, as one stack. The page cache is its
        // innermost member: outside page rendering, metadata, boundaries and
        // layouts so the cached value is the complete document, and inside
        // auth so the request session is available and authenticated renders
        // always bypass it.
        let mut layers = request_layers(config);
        if let Some(cache) = group.cache {
            layers.push(format!(
                "axum::middleware::from_fn_with_state({}::cache(), ::rahti::cache::page_middleware)",
                cache.module
            ));
        }
        out.push_str(&layer_stack(&layers));
        out.push_str("        ;\n\n");
    }

    // The rpcs of every page, in one layer-free router.
    //
    // A page's own URL answers POST as well as GET, and the two want opposite
    // treatment: the GET climbs out through its layouts, while the POST is
    // read by `fetch` and has to arrive as the JSON it was asked for. Axum
    // merges two routers on the same path as long as the methods differ, so
    // the wrapping stays with the page and the rpcs stay out of it.
    //
    // Every page is listed here, not only the ones with an `#[rpc]` of their
    // own: a component renders wherever it is called, the client posts to the
    // page it is on, and which pages call which components is not something
    // the file tree says. A page with none of either answers the 404 any
    // unknown name gets, never a 405 for its method.
    if !posting.is_empty() {
        out.push_str("    let rpc = Router::new()\n");
        for entry in &posting {
            let handler = if entry.rpcs.is_empty() {
                no_rpcs_handler(has_components).to_string()
            } else {
                format!("rpc_{}", entry.module)
            };
            for url in &entry.urls {
                out.push_str(&format!(
                    "        .route(\"{url}\", axum::routing::post({handler}))\n"
                ));
            }
        }
        // A panic under `fetch` still has to be JSON, so this is the rpc
        // counterpart of the boundary layer a page group carries.
        out.push_str(
            "        .layer(tower_http::catch_panic::CatchPanicLayer::custom(\
             ::rahti::rpc_panic_response))\n",
        );
        // The same stack as a page group: the rpcs need the session too, and
        // for two reasons — `#[rpc(auth)]` is a check against it, and
        // `auth::sign_in` is called from the rpc that verifies a password,
        // whose cookie the auth layer writes on the way back out. The
        // application chain handles RPC POSTs after authentication but
        // before body parsing and dispatch.
        //
        // Innermost of the stack is the body limit. An upload is larger than
        // axum's default, and the limit has to be raised where the body
        // arrives rather than where it is read. Called rather than a
        // constant because it is configurable: the deployment, not the
        // framework, knows how large an upload it is willing to take.
        let mut layers = request_layers(config);
        layers.push("axum::extract::DefaultBodyLimit::max(::rahti::max_upload())".to_string());
        out.push_str(&layer_stack(&layers));
        out.push_str("        ;\n\n");
    }

    out.push_str("    Router::new()\n");
    for i in 0..groups.len() {
        out.push_str(&format!("        .merge(group_{i})\n"));
    }
    if !posting.is_empty() {
        out.push_str("        .merge(rpc)\n");
    }

    // The socket endpoint, dispatching by name from the link-time registry.
    // Merged only when the app declares a `#[socket]` somewhere, so an app
    // without one never references the module.
    if !sockets.is_empty() {
        out.push_str(
            "        // If this line does not compile — \"could not find `ws` in \
             `rahti`\" —\n        // enable the feature: rahti = { …, features = \
             [\"ws\"] } in Cargo.toml.\n",
        );
        out.push_str("        .merge(::rahti::ws::routes())\n");
    }

    if config.mcp {
        out.push_str("        // Optional authenticated Streamable HTTP MCP endpoint.\n");
        out.push_str("        .merge(::rahti::mcp::http_routes(::rahti::app_url()))\n");
    }

    if config.a2a {
        out.push_str("        .merge(a2a_agent::routes())\n");
    }

    // Framework-owned probes are deliberately outside application route
    // groups, sessions, and the application request pipeline.
    out.push_str("        .merge(::rahti::observability::routes(observability))\n");

    // The client registry: every binding, handler and component script the
    // templates compiled. The browser runtime runs nothing else.
    out.push_str("        .merge(::rahti::client::routes())\n");

    // Public files and the registry again, under the version prefix
    // `rahti::asset` writes, where a browser may keep them for a year.
    out.push_str("        .merge(::rahti::asset_routes(::rahti::public_dir(PUBLIC_DIR)))\n");

    // Empty outside dev mode, so this costs a release build nothing.
    out.push_str("        .merge(::rahti::dev_routes(::rahti::public_dir(PUBLIC_DIR)))\n");

    out.push_str("        .fallback_service(\n");
    out.push_str(&fallback_service(not_found.is_some(), has_components, 3));
    out.push_str("        )\n");

    // The framework's own layers over the whole router, as one stack,
    // outermost first.
    let mut layers = vec![
        // Correlation and lifecycle timing cover early security refusals,
        // missing routes, probes, and public files. The layer suppresses
        // probe/public-file noise by policy while still issuing ids.
        "::rahti::observability::layer(observability)".to_string(),
        // Every response, including probes, needs the same browser security
        // policy.
        "::rahti::security_headers()".to_string(),
        // Brotli or gzip, by `Accept-Encoding`, over pages, rpc answers, the
        // client registry and public files alike. Outside the page cache,
        // which stores a document uncompressed and refuses one that is
        // already encoded.
        "::rahti::compression()".to_string(),
        // Outside application work and CSRF, but inside the security-header
        // layer so a 429 carries the same browser policy as every other
        // response. The public root lets the limiter exempt only files that
        // actually exist.
        "::rahti::rate_limit(::rahti::rate_limit_state(::rahti::public_dir(PUBLIC_DIR)))"
            .to_string(),
    ];
    // Outside every route, so the token is on its way to the browser before
    // any rpc can need it — and absent entirely from an app that has no rpc
    // to protect.
    if !posting.is_empty() {
        layers.push("::rahti::csrf()".to_string());
    }
    // Over the static files too, which is the point: without it a rebuilt
    // stylesheet loses to the browser's own heuristic cache. A no-op outside
    // dev mode.
    layers.push("::rahti::revalidate()".to_string());
    out.push_str(&layer_stack(&layers));

    out.push_str("}\n");
    // The shape of each struct the application renders, for `html!` to check
    // a server value's reads against. See `rahti::shape`.
    out.push_str("\n::rahti::shapes!();\n");
    out
}

/// Everything `.rahti/manifest.json` describes.
pub struct Manifest<'a> {
    pub entries: &'a [Entry],
    pub components: &'a [String],
    pub declared: &'a [crate::components::Component],
    pub component_rpcs: &'a [Rpc],
    pub sockets: &'a [Rpc],
    pub jobs: &'a [serde_json::Value],
    pub database: Option<&'a crate::db::Scan>,
    pub config: &'a Config,
    pub contracts: &'a serde_json::Value,
    pub rpc_types: &'a serde_json::Value,
    pub context: &'a serde_json::Value,
}

pub fn manifest_json(manifest: &Manifest) -> String {
    let Manifest {
        entries,
        components,
        declared,
        component_rpcs,
        sockets,
        jobs,
        database,
        config,
        contracts,
        rpc_types,
        context,
    } = *manifest;
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str("  \"generatedBy\": \"rahti-build\",\n");
    out.push_str(&format!("  \"appDir\": \"{}\",\n", config.app_dir));

    out.push_str("  \"routes\": [\n");
    let pairs = ordered(entries);
    for (i, (entry, url)) in pairs.iter().enumerate() {
        let methods = methods_of(entry, any_rpc(entries, component_rpcs))
            .iter()
            .map(|m| format!("\"{m}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let comma = if i + 1 == pairs.len() { "" } else { "," };
        let rpcs = entry
            .rpcs
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let auth_rpcs = entry
            .auth_rpcs
            .iter()
            .map(|name| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let native = match &entry.native {
            Some(target) => format!(", \"native\": \"{target}\""),
            None => String::new(),
        };
        out.push_str(&format!(
            "    {{ \"url\": \"{url}\", \"kind\": \"{}\", \"methods\": [{methods}], \"metadata\": {}, \"staticPaths\": {}, \"pageCache\": {}, \"rpcs\": [{rpcs}], \"authRpcs\": [{auth_rpcs}]{native}, \"file\": \"{}\" }}{comma}\n",
            entry.kind.label(),
            entry.metadata,
            entry.static_paths,
            entry.page_cache,
            entry.file
        ));
    }
    out.push_str("  ],\n");

    out.push_str("  \"layouts\": [\n");
    let layouts: Vec<&Entry> = entries.iter().filter(|e| e.kind == Kind::Layout).collect();
    for (i, layout) in layouts.iter().enumerate() {
        // What it actually wraps, not what it sits above: a layout above
        // another layout's document wraps nothing.
        let covered: Vec<&str> = entries
            .iter()
            .filter(|e| {
                layout_chain(e, entries)
                    .iter()
                    .any(|c| c.file == layout.file)
            })
            .flat_map(|e| e.urls.iter().map(|u| u.as_str()))
            .collect();
        let urls = covered
            .iter()
            .map(|u| format!("\"{u}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let comma = if i + 1 == layouts.len() { "" } else { "," };
        // `root`: the layout writes a document. The runtime compares the
        // root layout across a navigation, by its file, and loads a page
        // whose root differs rather than swapping it in.
        let root = entries
            .iter()
            .any(|e| root_layout(e, entries).is_some_and(|r| r.file == layout.file));
        out.push_str(&format!(
            "    {{ \"file\": \"{}\", \"root\": {root}, \"metadata\": {}, \"wraps\": [{urls}] }}{comma}\n",
            layout.file,
            layout.metadata
        ));
    }
    out.push_str("  ],\n");

    out.push_str("  \"errors\": [\n");
    let boundaries: Vec<&Entry> = entries.iter().filter(|e| e.kind == Kind::Error).collect();
    for (i, boundary) in boundaries.iter().enumerate() {
        let caught: Vec<&str> = entries
            .iter()
            .filter(|e| error_boundary(e, entries).is_some_and(|b| b.file == boundary.file))
            .flat_map(|e| e.urls.iter().map(|u| u.as_str()))
            .collect();
        let urls = caught
            .iter()
            .map(|u| format!("\"{u}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let comma = if i + 1 == boundaries.len() { "" } else { "," };
        out.push_str(&format!(
            "    {{ \"file\": \"{}\", \"catches\": [{urls}] }}{comma}\n",
            boundary.file
        ));
    }
    out.push_str("  ],\n");

    // Every `loading.rs`, with the folder path the browser matches it by.
    // Unlike a layout or a boundary, a loading region covers no fixed set of
    // routes: it answers for whatever path is below it, dynamic segments and
    // future pages included.
    out.push_str("  \"loading\": [\n");
    let regions = loading_regions(entries);
    for (i, (url, entry)) in regions.iter().enumerate() {
        let comma = if i + 1 == regions.len() { "" } else { "," };
        out.push_str(&format!(
            "    {{ \"file\": \"{}\", \"covers\": \"{url}\" }}{comma}\n",
            entry.file
        ));
    }
    out.push_str("  ],\n");

    // Each component file: the components it declares, each with its kind,
    // the tag it is written as and the key a runtime message names it by,
    // and the rpcs the file owns.
    out.push_str("  \"components\": [\n");
    for (i, file) in components.iter().enumerate() {
        let comma = if i + 1 == components.len() { "" } else { "," };
        // Name and module both: the generated router does not name a
        // component's rpc — it is found in the link-time registry — so the
        // manifest is the one place that says where one is written.
        let rpcs = component_rpcs
            .iter()
            .filter(|r| &r.file == file)
            .map(|r| {
                format!(
                    "{{ \"name\": \"{}\", \"module\": \"{}\", \"auth\": {} }}",
                    r.name, r.module, r.auth
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let declares = declared
            .iter()
            .filter(|component| &component.file == file)
            .map(|component| {
                serde_json::json!({
                    "name": component.name,
                    "kind": if component.client { "client" } else { "server" },
                    "tag": component.tag(),
                    "key": component.key(),
                })
                .to_string()
            })
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "    {{ \"file\": \"{file}\", \"declares\": [{declares}], \"rpcs\": [{rpcs}] }}{comma}\n"
        ));
    }
    out.push_str("  ],\n");

    // Every `#[socket]`, page and component alike: the names are one flat
    // namespace, so the manifest reports them as one flat list. Empty is the
    // ordinary shape — an app that opens no sockets — and an entry here is
    // also the record that the project needs rahti's `ws` feature.
    out.push_str("  \"sockets\": [\n");
    for (i, socket) in sockets.iter().enumerate() {
        let comma = if i + 1 == sockets.len() { "" } else { "," };
        out.push_str(&format!(
            "    {{ \"name\": \"{}\", \"file\": \"{}\", \"auth\": {} }}{comma}\n",
            socket.name, socket.file, socket.auth
        ));
    }
    out.push_str("  ],\n");

    // Every `#[job]`: what a coding agent reads to learn what work exists,
    // what it takes, and the call that enqueues it.
    out.push_str(&format!(
        "  \"jobs\": {},\n",
        serde_json::Value::from(jobs.to_vec())
    ));

    if let Some(i18n) = &config.i18n {
        let json_list = |values: &[String]| {
            values
                .iter()
                .map(|value| serde_json::to_string(value).unwrap())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let files = i18n
            .resources
            .iter()
            .map(|resource| resource.path.clone())
            .collect::<Vec<_>>();
        out.push_str("  \"i18n\": {\n");
        out.push_str(&format!(
            "    \"default\": {},\n",
            serde_json::to_string(&i18n.default).unwrap()
        ));
        out.push_str(&format!(
            "    \"locales\": [{}],\n",
            json_list(&i18n.locales)
        ));
        out.push_str(&format!("    \"catalogs\": [{}]\n", json_list(&files)));
        out.push_str("  },\n");
    } else {
        out.push_str("  \"i18n\": null,\n");
    }

    // What the project's database looks like from the outside: which backend,
    // which entities exist, and the migrations in the order they are applied.
    //
    // Here rather than left to be discovered because the manifest is what
    // tooling — and an agent asked to add a table — reads to learn the shape
    // of the project. A directory listing answers "what files are there"; this
    // answers "what is wired in", which is the question that has been wrong
    // before.
    match (database, config.db.as_ref()) {
        (Some(scan), Some(db)) => {
            let list = |files: &[String]| {
                files
                    .iter()
                    .map(|f| format!("\"{f}\""))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            out.push_str("  \"db\": {\n");
            out.push_str(&format!("    \"backend\": \"{}\",\n", db.backend.label()));
            out.push_str(&format!("    \"models\": [{}],\n", list(&scan.models)));
            out.push_str(&format!(
                "    \"migrations\": [{}],\n    \"catalog\": {}\n",
                list(&scan.migrations),
                scan.catalog
            ));
            out.push_str("  },\n");
        }
        _ => out.push_str("  \"db\": null,\n"),
    }

    // Whether other agents can reach this application, and through which
    // file. The skills themselves are declared in Rust and published on the
    // Agent Card at runtime.
    if config.a2a {
        out.push_str(
            "  \"a2a\": { \"file\": \"src/a2a_agent.rs\", \"endpoint\": \"/a2a\", \"agentCard\": \"/.well-known/agent-card.json\", \"protocolVersion\": \"1.0\" },\n",
        );
    } else {
        out.push_str("  \"a2a\": null,\n");
    }
    out.push_str(&format!("  \"context\": {context},\n"));
    out.push_str("  \"rpcContractVersion\": 1,\n");
    out.push_str(&format!("  \"rpcContracts\": {},\n", contracts));
    out.push_str(&format!("  \"rpcTypes\": {}\n", rpc_types));
    out.push_str("}\n");
    out
}
