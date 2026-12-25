//! The router and the manifest the scan turns into.
//!
//! The generated file is ordinary Rust the compiler reads next, so these
//! tests assert the lines it has to contain and the order the layers go on —
//! everything a reader of `src/routes.rs` would check by eye.

use super::*;
use crate::Engine;
use crate::route::Kind;
use crate::scanner::Entry;
use crate::{Css, DEFAULT_TAILWIND, I18n, I18nResource};

fn config() -> Config {
    Config {
        app_dir: "src/app".to_string(),
        public_dir: "public".to_string(),
        host: "0.0.0.0".to_string(),
        port: 3000,
        mcp: false,
        a2a: false,
        i18n: None,
        // The router is the same with a database and without one — the
        // connection is reached from a page, not routed to.
        db: None,
        // Codegen never reads this: the stylesheet is compiled beside the
        // router, not written into it.
        css: Css {
            entry: "src/app/globals.css".to_string(),
            output: "public/css/styles.css".to_string(),
            version: DEFAULT_TAILWIND.to_string(),
            download: false,
            minify: false,
            sha256: None,
            engine: Engine::Tailwind,
        },
    }
}

#[test]
fn mcp_is_merged_only_when_configured() {
    let mut enabled = config();
    enabled.mcp = true;
    let with_mcp = gen_routes(&app(), &[], &enabled);
    assert!(
        with_mcp.contains(".merge(::rahti::mcp::http_routes(::rahti::app_url()))"),
        "{with_mcp}"
    );

    let without_mcp = gen_routes(&app(), &[], &config());
    assert!(!without_mcp.contains("rahti::mcp"), "{without_mcp}");
}

#[test]
fn a2a_uses_the_application_skill_only_when_configured() {
    let mut enabled = config();
    assert!(!gen_routes(&app(), &[], &enabled).contains("a2a_agent"));
    enabled.a2a = true;
    let generated = gen_routes(&app(), &[], &enabled);
    assert!(generated.contains("#[path = \"a2a_agent.rs\"]"));
    assert!(generated.contains(".merge(a2a_agent::routes())"));
    assert!(!generated.contains("rahti::mcp"));
}

#[test]
fn localization_catalogs_and_layers_are_generated_only_when_configured() {
    let mut enabled = config();
    enabled.i18n = Some(I18n {
        default: "en".into(),
        locales: vec!["en".into(), "es".into()],
        fallbacks: vec![("es".into(), vec!["en".into()])],
        dir: "lang".into(),
        resources: vec![I18nResource {
            locale: "en".into(),
            path: "lang/en/app.ftl".into(),
            source: "hello = Hello".into(),
        }],
    });
    let generated = gen_routes(&app(), &[], &enabled);
    assert!(
        generated.contains("let i18n = ::rahti::i18n::state"),
        "{generated}"
    );
    assert!(
        generated.contains("ResourceSource { locale: \"en\", source: \"hello = Hello\" }"),
        "{generated}"
    );
    assert!(
        generated.contains("::rahti::i18n::middleware"),
        "{generated}"
    );
    // A first segment that names no locale is not the locale route's to
    // refuse; it reaches the same public files as any unclaimed path.
    assert!(
        generated.contains("i18n.fall_through_to(axum::Router::new().fallback_service("),
        "{generated}"
    );
    // The routes it serves, which decide whether a sign-in target given on
    // a request without a locale segment is localized.
    let serves = generated
        .split("i18n.serves(&[")
        .nth(1)
        .and_then(|rest| rest.split("]);").next())
        .expect("the served routes");
    assert!(serves.contains("\"/\","), "{serves}");
    let routed = generated.matches(".route(\"").count();
    assert!(
        serves.matches(',').count() > 0 && serves.matches(',').count() <= routed,
        "{serves}"
    );

    let plain = gen_routes(&app(), &[], &config());
    assert!(!plain.contains("::rahti::i18n"), "{plain}");
}

/// Build the entries a scan of these files would produce.
fn entries(files: &[(Kind, &str, &[&str])]) -> Vec<Entry> {
    let mut used = Vec::new();
    files
        .iter()
        .map(|(kind, file, methods)| {
            let dirs: Vec<String> = file
                .trim_start_matches("src/app/")
                .split('/')
                .map(str::to_string)
                .filter(|s| !s.ends_with(".rs"))
                .collect();
            let urls = if kind.is_routable() {
                route::to_urls(&dirs)
            } else {
                Vec::new()
            };
            Entry {
                kind: *kind,
                file: (*file).to_string(),
                module: route::module_name(*kind, &dirs, &mut used),
                methods: methods.iter().map(|m| (*m).to_string()).collect(),
                rpcs: Vec::new(),
                auth_rpcs: Vec::new(),
                sockets: Vec::new(),
                auth_sockets: Vec::new(),
                metadata: false,
                static_paths: false,
                page_cache: false,
                // What the scan derives: `app/layout.rs` is a document root
                // because nothing sits above it. A layout that declares
                // itself one is built with `as_root`.
                root: *kind == Kind::Layout && dirs.is_empty(),
                declares_root: false,
                native: None,
                dirs,
                urls,
            }
        })
        .collect()
}

/// The same entries, with one layout declaring itself a document root.
fn as_root(mut entries: Vec<Entry>, file: &str) -> Vec<Entry> {
    let entry = entries
        .iter_mut()
        .find(|e| e.file == file)
        .unwrap_or_else(|| panic!("no entry for {file}"));
    entry.root = true;
    entry.declares_root = true;
    entries
}

/// The same entries, with `#[rpc]` functions hung on one page.
fn with_rpcs(mut entries: Vec<Entry>, file: &str, rpcs: &[&str]) -> Vec<Entry> {
    let entry = entries
        .iter_mut()
        .find(|e| e.file == file)
        .unwrap_or_else(|| panic!("no entry for {file}"));
    entry.rpcs = rpcs.iter().map(|name| (*name).to_string()).collect();
    entries
}

fn with_metadata(mut entries: Vec<Entry>, files: &[&str]) -> Vec<Entry> {
    for file in files {
        entries
            .iter_mut()
            .find(|entry| entry.file == *file)
            .unwrap_or_else(|| panic!("no entry for {file}"))
            .metadata = true;
    }
    entries
}

/// Most of these tests have no sockets — the ordinary app — so the socket
/// list is threaded in only where it is the subject.
fn gen_routes(entries: &[Entry], component_rpcs: &[Rpc], config: &Config) -> String {
    routes_rs(entries, component_rpcs, &[], config)
}

fn gen_manifest(
    entries: &[Entry],
    components: &[String],
    component_rpcs: &[Rpc],
    database: Option<&crate::db::Scan>,
    config: &Config,
) -> String {
    manifest_json(&Manifest {
        entries,
        components,
        declared: &[],
        component_rpcs,
        sockets: &[],
        jobs: &[],
        database,
        config,
        contracts: &serde_json::json!([]),
        context: &serde_json::json!({}),
        rpc_types: &serde_json::json!({}),
    })
}

/// One `#[socket]` list, the shape `socket_list` produces.
fn sockets(names: &[(&str, &str)]) -> Vec<Rpc> {
    names
        .iter()
        .map(|(name, file)| Rpc {
            name: (*name).to_string(),
            module: "socket_module".to_string(),
            file: (*file).to_string(),
            auth: false,
        })
        .collect()
}

const PAGE: Kind = Kind::Page;
const LAYOUT: Kind = Kind::Layout;
const ERROR: Kind = Kind::Error;
const ROUTE: Kind = Kind::Route;
const NOT_FOUND: Kind = Kind::NotFound;
const LOADING: Kind = Kind::Loading;

/// The shape of the app in this repository: a root layout, a nested group, a
/// nested error boundary, an API route and a 404.
fn app() -> Vec<Entry> {
    entries(&[
        (LAYOUT, "src/app/layout.rs", &[]),
        (PAGE, "src/app/page.rs", &[]),
        (PAGE, "src/app/users/page.rs", &[]),
        (LAYOUT, "src/app/(marketing)/layout.rs", &[]),
        (PAGE, "src/app/(marketing)/adds/page.rs", &[]),
        (ERROR, "src/app/error.rs", &[]),
        (ERROR, "src/app/customers/error.rs", &[]),
        (PAGE, "src/app/customers/page.rs", &[]),
        (PAGE, "src/app/customers/[id]/page.rs", &[]),
        (ROUTE, "src/app/api/health/route.rs", &["get", "post"]),
        (NOT_FOUND, "src/app/not-found.rs", &[]),
    ])
}

/// The position of `needle`, or a failure naming what was generated.
fn at(out: &str, needle: &str) -> usize {
    out.find(needle)
        .unwrap_or_else(|| panic!("`{needle}` is missing from:\n{out}"))
}

/// The `.route(..)` line for one URL.
///
/// Matched on the call rather than on the URL alone: the doc comment above
/// `router` lists every URL too.
fn route_line_for<'a>(out: &'a str, url: &str) -> &'a str {
    let call = format!(".route(\"{url}\",");
    out.lines()
        .find(|l| l.contains(&call))
        .unwrap_or_else(|| panic!("nothing mounts `{url}`:\n{out}"))
}

/// The sub-router that mounts `url`, layers included.
fn group_for<'a>(out: &'a str, url: &str) -> &'a str {
    let call = format!(".route(\"{url}\",");
    out.split("let group_")
        .skip(1)
        .find(|g| g.contains(&call))
        .unwrap_or_else(|| panic!("no group mounts `{url}`:\n{out}"))
}

// ------------------------------------------------------------------ modules

/// `#[path]` resolves relative to `src/`, so the crate-root-relative path
/// loses its prefix.
#[test]
fn every_wired_file_gets_a_module() {
    let out = gen_routes(&app(), &[], &config());
    assert!(out.contains("#[path = \"app/page.rs\"]"), "{out}");
    assert!(
        out.contains("#[path = \"app/api/health/route.rs\"]"),
        "{out}"
    );
    assert!(out.contains("#[path = \"app/not-found.rs\"]"), "{out}");
}

/// A layout nothing inherits, and a boundary nothing routes through, would
/// only be dead code in the generated file.
#[test]
fn an_unused_layout_is_left_out() {
    let out = gen_routes(
        &entries(&[
            (PAGE, "src/app/page.rs", &[]),
            (LAYOUT, "src/app/orphan/layout.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert!(!out.contains("orphan"), "{out}");
}

#[test]
#[should_panic(expected = "lives outside `src/`")]
fn a_file_outside_src_cannot_be_reached() {
    gen_routes(&entries(&[(PAGE, "pages/page.rs", &[])]), &[], &config());
}

// ----------------------------------------------------------------- routing

#[test]
fn configuration_reaches_the_generated_file() {
    let out = gen_routes(&app(), &[], &config());
    assert!(out.contains("pub const HOST: &str = \"0.0.0.0\";"), "{out}");
    assert!(out.contains("pub const PORT: u16 = 3000;"), "{out}");
    assert!(
        out.contains("pub const PUBLIC_DIR: &str = \"public\";"),
        "{out}"
    );
}

#[test]
fn a_page_is_mounted_as_a_get() {
    let out = gen_routes(&app(), &[], &config());
    assert!(
        out.contains(".route(\"/users\", ::rahti::convention::page("),
        "{out}"
    );
    assert!(
        out.contains(".route(\"/customers/{id}\", ::rahti::convention::page("),
        "{out}"
    );
}

/// Every method a `route.rs` exports is chained onto one entry.
#[test]
fn a_route_mounts_each_method_it_exports() {
    let out = gen_routes(&app(), &[], &config());
    let line = route_line_for(&out, "/api/health");
    assert!(
        line.contains("axum::routing::MethodFilter::GET, "),
        "{line}"
    );
    assert!(
        line.contains(".merge(::rahti::convention::route("),
        "{line}"
    );
    assert!(
        line.contains("axum::routing::MethodFilter::POST, "),
        "{line}"
    );
    // Any other method is answered in the format the client asked for.
    assert!(
        line.contains(".fallback(::rahti::method_not_allowed)"),
        "{line}"
    );
}

/// Cosmetic — axum ranks matches itself — but the file is read by people.
#[test]
fn static_routes_are_listed_before_dynamic_ones() {
    let out = gen_routes(&app(), &[], &config());
    assert!(
        at(&out, ".route(\"/users\"") < at(&out, ".route(\"/customers/{id}\""),
        "{out}"
    );
}

#[test]
fn an_optional_catch_all_is_mounted_twice() {
    let out = gen_routes(
        &entries(&[(PAGE, "src/app/docs/[[...slug]]/page.rs", &[])]),
        &[],
        &config(),
    );
    assert!(out.contains(".route(\"/docs\","), "{out}");
    assert!(out.contains(".route(\"/docs/{*slug}\","), "{out}");
}

// ----------------------------------------------------------------- layouts

#[test]
fn a_page_is_wrapped_in_the_layouts_above_it() {
    let out = gen_routes(&app(), &[], &config());
    // The outermost layout owns the document, so it is applied by its own
    // call: the one that writes the document and the route's description.
    assert!(
        out.contains("::rahti::apply_root_layout(l_root::layout, res)"),
        "{out}"
    );
    assert!(
        out.contains("::rahti::apply_layout(l_marketing::layout, res)"),
        "{out}"
    );
}

/// A later `.layer` sits further out, so the deepest layout is emitted first
/// and the response climbs out through the root.
#[test]
fn layouts_are_layered_innermost_first() {
    let out = gen_routes(
        &entries(&[
            (LAYOUT, "src/app/layout.rs", &[]),
            (LAYOUT, "src/app/(marketing)/layout.rs", &[]),
            (PAGE, "src/app/(marketing)/adds/page.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert!(
        at(&out, "l_marketing::layout") < at(&out, "l_root::layout"),
        "{out}"
    );
}

#[test]
fn metadata_is_layered_from_root_to_page() {
    let entries = with_metadata(
        entries(&[
            (LAYOUT, "src/app/layout.rs", &[]),
            (LAYOUT, "src/app/docs/layout.rs", &[]),
            (PAGE, "src/app/docs/page.rs", &[]),
        ]),
        &[
            "src/app/layout.rs",
            "src/app/docs/layout.rs",
            "src/app/docs/page.rs",
        ],
    );
    let out = gen_routes(&entries, &[], &config());
    let group = group_for(&out, "/docs");

    assert!(
        group.contains("apply_metadata(p_docs::metadata(), res)"),
        "{group}"
    );
    assert!(
        group.contains("apply_layout_metadata(l_docs::layout, l_docs::metadata(), res)"),
        "{group}"
    );
    assert!(
        group.contains("apply_root_layout_metadata(l_root::layout, l_root::metadata(), res)"),
        "{group}"
    );
    assert!(
        at(group, "apply_metadata") < at(group, "apply_layout_metadata"),
        "the page metadata is inside the layouts: {group}"
    );
    assert!(
        at(group, "apply_layout_metadata") < at(group, "apply_root_layout_metadata"),
        "the root metadata merges last as a parent: {group}"
    );
}

#[test]
fn metadata_is_reported_in_the_manifest() {
    let entries = with_metadata(app(), &["src/app/layout.rs", "src/app/page.rs"]);
    let out = gen_manifest(&entries, &[], &[], None, &config());
    let page = out
        .lines()
        .find(|line| line.contains("src/app/page.rs"))
        .unwrap();
    let layout = out
        .lines()
        .find(|line| line.contains("src/app/layout.rs"))
        .unwrap();
    assert!(page.contains("\"metadata\": true"), "{page}");
    assert!(layout.contains("\"metadata\": true"), "{layout}");
}

#[test]
fn page_caching_is_reported_in_the_manifest() {
    let mut entries = app();
    entries
        .iter_mut()
        .find(|entry| entry.file == "src/app/page.rs")
        .unwrap()
        .page_cache = true;
    let out = gen_manifest(&entries, &[], &[], None, &config());
    let page = out
        .lines()
        .find(|line| line.contains("src/app/page.rs"))
        .unwrap();
    assert!(page.contains("\"pageCache\": true"), "{page}");
}

#[test]
fn static_export_lists_fixed_and_declared_dynamic_pages() {
    let mut entries = entries(&[
        (PAGE, "src/app/page.rs", &[]),
        (PAGE, "src/app/posts/[id]/page.rs", &[]),
        (PAGE, "src/app/docs/[...slug]/page.rs", &[]),
        (ROUTE, "src/app/api/route.rs", &["get"]),
    ]);
    entries
        .iter_mut()
        .find(|entry| entry.file == "src/app/posts/[id]/page.rs")
        .unwrap()
        .static_paths = true;
    let out = gen_routes(&entries, &[], &config());

    assert!(out.contains("pub async fn static_routes()"), "{out}");
    assert!(out.contains("StaticRoute::fixed(\"/\")"), "{out}");
    assert!(
        out.contains("StaticRoute::dynamic(&[\"/posts/{id}\"], p_posts_id::static_paths().await)"),
        "{out}"
    );
    assert!(
        out.contains("StaticRoute::undeclared(&[\"/docs/{*slug}\"]"),
        "{out}"
    );
    assert!(!out.contains("StaticRoute::fixed(\"/api\")"), "{out}");
}

#[test]
fn a_cached_page_gets_its_own_complete_document_layer() {
    let mut entries = entries(&[
        (LAYOUT, "src/app/layout.rs", &[]),
        (PAGE, "src/app/page.rs", &[]),
        (PAGE, "src/app/news/page.rs", &[]),
    ]);
    entries
        .iter_mut()
        .find(|entry| entry.file == "src/app/news/page.rs")
        .unwrap()
        .page_cache = true;
    let out = gen_routes(&entries, &[], &config());

    assert_eq!(out.matches("let group_").count(), 2, "{out}");
    let cached = group_for(&out, "/news");
    let root = cached.find("apply_root_layout").unwrap();
    let cache = cached.find("p_news::cache()").unwrap();
    let auth = cached.find("auth_guard").unwrap();
    // The layouts are layered first, so they are inside the stack; the
    // stack is written outermost first, so auth encloses the cache.
    assert!(root < auth && auth < cache, "{cached}");
    assert!(
        cached.contains("::rahti::cache::page_middleware"),
        "{cached}"
    );
}

/// Routes with the same wrapping share a sub-router, because a layout is a
/// layer and a layer covers a whole router.
#[test]
fn routes_sharing_a_chain_share_a_router() {
    let out = gen_routes(
        &entries(&[
            (LAYOUT, "src/app/layout.rs", &[]),
            (PAGE, "src/app/page.rs", &[]),
            (PAGE, "src/app/users/page.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert_eq!(out.matches("let group_").count(), 1, "{out}");
    assert_eq!(
        out.matches("apply_root_layout(l_root::layout").count(),
        1,
        "{out}"
    );
}

/// `route.rs` answers with JSON or a redirect, so it inherits no layout —
/// Next.js does not wrap those either.
#[test]
fn an_api_route_inherits_no_layout() {
    let out = gen_routes(
        &entries(&[
            (LAYOUT, "src/app/layout.rs", &[]),
            (PAGE, "src/app/page.rs", &[]),
            (ROUTE, "src/app/api/route.rs", &["get"]),
        ]),
        &[],
        &config(),
    );
    let group = group_for(&out, "/api");
    assert!(!group.contains("apply_layout"), "{group}");
}

// -------------------------------------------------------- error boundaries

/// The nearest boundary above a page wins.
#[test]
fn the_deepest_boundary_catches_a_page() {
    let out = gen_routes(&app(), &[], &config());
    let group = group_for(&out, "/customers");
    assert!(group.contains("apply_error(e_customers::error"), "{group}");
    assert!(!group.contains("apply_error(e_root::error"), "{group}");
}

/// A panic has to become a response the boundary above can render, rather
/// than killing the connection — so it is caught closest to the handler.
#[test]
fn panics_are_caught_below_the_boundary() {
    let out = gen_routes(&app(), &[], &config());
    let group = group_for(&out, "/customers/{id}");
    assert!(
        at(group, "CatchPanicLayer") < at(group, "apply_error"),
        "{group}"
    );
}

/// Layouts below the boundary belong to the subtree that failed, so the error
/// UI replaces them rather than sitting inside them — while the layouts above
/// still wrap it.
#[test]
fn the_error_ui_replaces_the_layouts_below_its_boundary() {
    let out = gen_routes(
        &entries(&[
            (LAYOUT, "src/app/layout.rs", &[]),
            (ERROR, "src/app/layout_test_boundary.rs", &[]),
            (LAYOUT, "src/app/shop/layout.rs", &[]),
            (ERROR, "src/app/error.rs", &[]),
            (PAGE, "src/app/shop/page.rs", &[]),
        ]),
        &[],
        &config(),
    );
    // The root boundary sits above the shop layout, so the shop layout is
    // applied below it and the root layout above it.
    assert!(
        at(&out, "apply_layout(l_shop::layout") < at(&out, "apply_error("),
        "{out}"
    );
    assert!(
        at(&out, "apply_error(") < at(&out, "apply_root_layout(l_root::layout"),
        "{out}"
    );
}

/// A root layout is applied outside the boundary even when the boundary sits
/// above it in the tree: an error page is still a page, and without the
/// document it would come back as a bare fragment.
#[test]
fn the_error_ui_stays_inside_its_root_layout() {
    let out = gen_routes(
        &as_root(
            entries(&[
                (ERROR, "src/app/error.rs", &[]),
                (LAYOUT, "src/app/(portal)/layout.rs", &[]),
                (PAGE, "src/app/(portal)/page.rs", &[]),
            ]),
            "src/app/(portal)/layout.rs",
        ),
        &[],
        &config(),
    );
    assert!(
        at(&out, "apply_error(") < at(&out, "apply_root_layout(l_portal::layout"),
        "{out}"
    );
}

// ------------------------------------------------------ multiple root layouts

/// Each root layout writes the documents of its own pages: a navigation
/// between two of them loads the page in full, which the runtime decides by
/// the root layout each description names first.
#[test]
fn each_root_layout_writes_the_documents_of_its_own_pages() {
    let out = gen_routes(
        &as_root(
            entries(&[
                (LAYOUT, "src/app/layout.rs", &[]),
                (PAGE, "src/app/page.rs", &[]),
                (LAYOUT, "src/app/(portal)/layout.rs", &[]),
                (PAGE, "src/app/(portal)/portal/page.rs", &[]),
            ]),
            "src/app/(portal)/layout.rs",
        ),
        &[],
        &config(),
    );

    assert!(
        out.contains("apply_root_layout(l_root::layout, res)"),
        "{out}"
    );
    assert!(
        out.contains("apply_root_layout(l_portal::layout, res)"),
        "{out}"
    );
}

/// A layout that owns a document ends the inheritance. Applying `app/layout.rs`
/// above it would put a second `<html>` around the first.
#[test]
fn a_root_layout_is_not_wrapped_in_the_layout_above_it() {
    let out = gen_routes(
        &as_root(
            entries(&[
                (LAYOUT, "src/app/layout.rs", &[]),
                (LAYOUT, "src/app/(portal)/layout.rs", &[]),
                (PAGE, "src/app/(portal)/portal/page.rs", &[]),
            ]),
            "src/app/(portal)/layout.rs",
        ),
        &[],
        &config(),
    );
    // Nothing else is under `app/layout.rs`, so it is now inherited by no
    // page at all — module included.
    assert!(!out.contains("l_root"), "{out}");
    assert!(out.contains("apply_root_layout(l_portal::layout"), "{out}");
    // The marker is read as text, so the router names it: rustc's dead-code
    // lint stays on for the application and does not report the constant.
    assert!(
        out.contains("const _: bool = l_portal::ROOT_LAYOUT;"),
        "{out}"
    );
}

/// The router is where every page and layout is declared, so an `allow` at its
/// top would silence the dead-code lint for the whole of `app/`.
#[test]
fn the_router_leaves_the_dead_code_lint_on() {
    let out = gen_routes(
        &entries(&[
            (LAYOUT, "src/app/layout.rs", &[]),
            (PAGE, "src/app/page.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert!(!out.contains("allow("), "{out}");
    assert!(!out.contains("ROOT_LAYOUT"), "{out}");
}

/// Next.js's shape: no `app/layout.rs`, and each top-level group brings its
/// own. The outermost layout of a chain is the root whether it says so or not.
#[test]
fn the_outermost_layout_is_the_root_without_a_marker() {
    let out = gen_routes(
        &entries(&[
            (LAYOUT, "src/app/(shop)/layout.rs", &[]),
            (PAGE, "src/app/(shop)/cart/page.rs", &[]),
            (LAYOUT, "src/app/(admin)/layout.rs", &[]),
            (PAGE, "src/app/(admin)/users/page.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert!(out.contains("apply_root_layout(l_shop::layout"), "{out}");
    assert!(out.contains("apply_root_layout(l_admin::layout"), "{out}");
    assert!(!out.contains("::rahti::apply_layout("), "{out}");
}

#[test]
fn a_page_without_a_boundary_gets_no_panic_layer() {
    let out = gen_routes(&entries(&[(PAGE, "src/app/page.rs", &[])]), &[], &config());
    assert!(!out.contains("CatchPanicLayer"), "{out}");
}

// ------------------------------------------------------------------- 404

#[test]
fn the_not_found_page_is_wrapped_and_served_as_a_fallback() {
    let out = gen_routes(&app(), &[], &config());
    assert!(out.contains("async fn not_found()"), "{out}");
    assert!(out.contains("axum::http::StatusCode::NOT_FOUND"), "{out}");
    assert!(out.contains("nf_root::not_found().await"), "{out}");
    assert!(
        out.contains("axum::routing::any(not_found).layer(::rahti::auth_guard())"),
        "{out}"
    );
}

/// The 404 renders below the static-file fallback, with no layers to build
/// its route, so the generated handler names it: each layout rendered with
/// its slot, root first, then the 404 page.
#[test]
fn the_not_found_page_is_its_route() {
    let out = gen_routes(&app(), &[], &config());
    assert!(
        out.contains(
            "::rahti::root_document_metadata(vec![l_root::layout(::rahti::slot()), nf_root::not_found().await], "
        ),
        "{out}"
    );
}

/// The 404 renders the root layout, whose components post to the unclaimed
/// URL: with component rpcs, that POST reaches their dispatcher through the
/// pipeline, and `ServeDir`'s plain fallback keeps the rpc's own status.
#[test]
fn the_not_found_fallback_answers_component_rpcs() {
    let out = gen_routes(
        &app(),
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );
    assert!(
        out.contains(".call_fallback_on_method_not_allowed(true)"),
        "{out}"
    );
    assert!(
        out.contains("axum::routing::post(rpc_components).layer("),
        "{out}"
    );
    assert!(out.contains(".fallback(not_found)"), "{out}");
    assert!(out.contains("async fn rpc_components("), "{out}");
    assert!(!out.contains("not_found_service"), "{out}");

    // Without component rpcs there is nothing to dispatch.
    let out = gen_routes(&app(), &[], &config());
    assert!(
        !out.contains("call_fallback_on_method_not_allowed"),
        "{out}"
    );
}

#[test]
fn without_a_not_found_file_the_static_service_answers() {
    let out = gen_routes(&entries(&[(PAGE, "src/app/page.rs", &[])]), &[], &config());
    assert!(!out.contains("not_found_service"), "{out}");
    assert!(out.contains("fallback_service"), "{out}");
}

/// A 404 file below the app root answers nothing: only the root one is wired.
#[test]
fn only_the_root_not_found_is_wired() {
    let out = gen_routes(
        &entries(&[
            (PAGE, "src/app/page.rs", &[]),
            (NOT_FOUND, "src/app/deep/not-found.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert!(!out.contains("not_found_service"), "{out}");
}

// ---------------------------------------------------------------- loading

fn with_loading() -> Vec<Entry> {
    entries(&[
        (LAYOUT, "src/app/layout.rs", &[]),
        (PAGE, "src/app/page.rs", &[]),
        (LOADING, "src/app/loading.rs", &[]),
        (PAGE, "src/app/slow/page.rs", &[]),
        (LOADING, "src/app/slow/loading.rs", &[]),
    ])
}

/// Every region is installed once, before the router is assembled: a loading
/// region takes no arguments, so it cannot differ between two requests.
#[test]
fn every_loading_region_is_installed_with_the_url_it_covers() {
    let out = gen_routes(&with_loading(), &[], &config());
    assert!(out.contains("::rahti::install_loading(&["), "{out}");
    assert!(
        out.contains("(\"/\", ld_root::loading as fn() -> ::rahti::Html)"),
        "{out}"
    );
    assert!(
        out.contains("(\"/slow\", ld_slow::loading as fn() -> ::rahti::Html)"),
        "{out}"
    );
}

#[test]
fn a_loading_region_gets_a_module_of_its_own() {
    let out = gen_routes(&with_loading(), &[], &config());
    assert!(out.contains("#[path = \"app/slow/loading.rs\"]"), "{out}");
}

/// A region belongs to no route group. It is picked in the browser, from the
/// path the reader is on, so the wrapping a page inherits has nothing to say
/// about it — and it is never a layer.
#[test]
fn a_loading_region_is_not_a_layer() {
    let out = gen_routes(&with_loading(), &[], &config());
    assert!(!out.contains("ld_root::loading,"), "{out}");
    assert!(
        !out.contains("map_response(|res| ::rahti::apply_loading"),
        "{out}"
    );
}

#[test]
fn the_install_call_comes_before_the_routes() {
    let out = gen_routes(&with_loading(), &[], &config());
    assert!(
        at(&out, "::rahti::install_loading") < at(&out, "let group_0"),
        "{out}"
    );
}

#[test]
fn an_app_without_a_loading_file_installs_nothing() {
    let out = gen_routes(&app(), &[], &config());
    assert!(!out.contains("install_loading"), "{out}");
}

/// A group adds no URL segment, so the region inside it answers for the
/// group's parent path.
#[test]
fn a_region_inside_a_group_covers_the_groups_parent_path() {
    let out = gen_routes(
        &entries(&[
            (PAGE, "src/app/(marketing)/adds/page.rs", &[]),
            (LOADING, "src/app/(marketing)/loading.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert!(out.contains("(\"/\", ld_marketing::loading"), "{out}");
}

/// A region under a dynamic segment is listed by its folder, as the runtime
/// matches it: `[id]` is any one segment.
#[test]
fn a_region_under_a_dynamic_segment_is_listed_by_its_folder() {
    let out = gen_routes(
        &entries(&[
            (PAGE, "src/app/customers/[id]/page.rs", &[]),
            (LOADING, "src/app/(shop)/customers/[id]/loading.rs", &[]),
        ]),
        &[],
        &config(),
    );
    assert!(out.contains("(\"/customers/[id]\", "), "{out}");
}

#[test]
fn the_manifest_records_what_each_region_covers() {
    let out = gen_manifest(&with_loading(), &[], &[], None, &config());
    assert!(
        out.contains("{ \"file\": \"src/app/slow/loading.rs\", \"covers\": \"/slow\" }"),
        "{out}"
    );
    assert!(out.contains("\"covers\": \"/slow\""), "{out}");
}

// -------------------------------------------------------------- the router

#[test]
fn every_group_is_merged_into_one_router() {
    let out = gen_routes(&app(), &[], &config());
    let groups = out.matches("let group_").count();
    assert!(groups > 1, "this app has several distinct wrappings: {out}");
    assert_eq!(out.matches(".merge(group_").count(), groups, "{out}");
}

/// Empty outside dev mode, so wiring it in unconditionally costs a release
/// build nothing.
#[test]
fn the_dev_routes_are_always_wired() {
    let out = gen_routes(&app(), &[], &config());
    assert!(out.contains(".merge(::rahti::dev_routes("), "{out}");
}

#[test]
fn anything_unclaimed_falls_through_to_public() {
    let out = gen_routes(&app(), &[], &config());
    assert!(
        out.contains("ServeDir::new(::rahti::public_dir(PUBLIC_DIR))"),
        "{out}"
    );
    // A path known to be missing skips the file server for the same 404.
    assert!(out.contains("::rahti::public_files("), "{out}");
    assert!(
        out.contains(
            "\n                axum::routing::any(not_found).layer(::rahti::auth_guard()),\n"
        ),
        "{out}"
    );
}

/// The file is checked in and read by people, so it says where it came from.
#[test]
fn the_output_says_it_is_generated() {
    let out = gen_routes(&app(), &[], &config());
    assert!(out.starts_with("// @generated by rahti-build"), "{out}");
    assert!(out.contains("src/app/"), "{out}");
    // The doc comment above `router` lists what answers what.
    assert!(
        out.contains("/// - `/users` [GET] — src/app/users/page.rs"),
        "{out}"
    );
    assert!(out.contains("[GET, POST]"), "{out}");
    assert!(out.contains("layouts: src/app/layout.rs"), "{out}");
    assert!(out.contains("errors: src/app/customers/error.rs"), "{out}");
}

// ------------------------------------------------------------------ manifest

#[test]
fn the_manifest_lists_every_url() {
    let out = gen_manifest(&app(), &[], &[], None, &config());
    assert!(out.contains("\"url\": \"/users\""), "{out}");
    assert!(out.contains("\"url\": \"/customers/{id}\""), "{out}");
    assert!(out.contains("\"methods\": [\"GET\", \"POST\"]"), "{out}");
    assert!(out.contains("\"appDir\": \"src/app\""), "{out}");
    assert!(out.contains("\"authRpcs\": []"), "{out}");
}

#[test]
fn the_manifest_marks_authenticated_page_rpcs() {
    let mut entries = with_rpcs(app(), "src/app/users/page.rs", &["read", "write"]);
    entries
        .iter_mut()
        .find(|entry| entry.file == "src/app/users/page.rs")
        .unwrap()
        .auth_rpcs = vec!["write".to_string()];

    let out = gen_manifest(&entries, &[], &[], None, &config());
    assert!(
        out.contains("\"rpcs\": [\"read\", \"write\"], \"authRpcs\": [\"write\"]"),
        "{out}"
    );
}

/// A route file is named by its path, which is also what the runtime names
/// it by: the manifest writes no other name for it.
#[test]
fn a_route_file_is_named_by_its_path_alone() {
    let out = gen_manifest(&app(), &[], &[], None, &config());
    assert!(out.contains("\"file\": \"src/app/users/page.rs\""), "{out}");
    assert!(!out.contains("\"component\""), "{out}");
}

/// Each component file lists what it declares: a client component with the
/// tag it is written as and the key its definition is sent under, a server
/// component under its own name.
#[test]
fn the_manifest_reports_each_component_with_its_kind_tag_and_key() {
    let file = "src/components/dialog.rs".to_string();
    let declared = [
        crate::components::Component {
            file: file.clone(),
            name: "DialogContent".into(),
            client: true,
        },
        crate::components::Component {
            file: file.clone(),
            name: "Sizes".into(),
            client: false,
        },
    ];
    let out = manifest_json(&Manifest {
        entries: &app(),
        components: std::slice::from_ref(&file),
        declared: &declared,
        component_rpcs: &[],
        sockets: &[],
        jobs: &[],
        database: None,
        config: &config(),
        contracts: &serde_json::json!([]),
        context: &serde_json::json!({}),
        rpc_types: &serde_json::json!({}),
    });
    let manifest: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        manifest["components"][0]["declares"],
        serde_json::json!([
            {
                "name": "DialogContent",
                "kind": "client",
                "tag": "x-dialog-content",
                "key": "src/components/dialog.rs#DialogContent",
            },
            {
                "name": "Sizes",
                "kind": "server",
                "tag": "Sizes",
                "key": "src/components/dialog.rs#Sizes",
            },
        ])
    );
}

#[test]
fn the_manifest_says_what_each_layout_wraps() {
    let out = gen_manifest(&app(), &[], &[], None, &config());
    let layouts = out
        .split("\"layouts\"")
        .nth(1)
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        layouts.contains("src/app/(marketing)/layout.rs"),
        "{layouts}"
    );
    assert!(layouts.contains("\"wraps\": [\"/adds\"]"), "{layouts}");
}

#[test]
fn the_manifest_says_what_each_boundary_catches() {
    let out = gen_manifest(&app(), &[], &[], None, &config());
    let errors = out
        .split("\"errors\"")
        .nth(1)
        .unwrap_or_else(|| panic!("{out}"));
    assert!(errors.contains("src/app/customers/error.rs"), "{errors}");
    assert!(errors.contains("\"/customers\""), "{errors}");
    assert!(errors.contains("\"/customers/{id}\""), "{errors}");
}

#[test]
fn the_manifest_lists_the_component_files() {
    let components = vec![
        "src/components/button.rs".to_string(),
        "src/components/user_card.rs".to_string(),
    ];
    let out = gen_manifest(&app(), &components, &[], None, &config());
    assert!(
        out.contains(
            "{ \"file\": \"src/components/user_card.rs\", \"declares\": [], \"rpcs\": [] }"
        ),
        "{out}"
    );
}

/// Tooling reads this, so it has to parse: every list is comma-separated with
/// nothing trailing, and the braces balance.
#[test]
fn the_manifest_is_well_formed() {
    let out = gen_manifest(
        &app(),
        &["src/components/button.rs".to_string()],
        &[],
        None,
        &config(),
    );
    assert!(
        !out.contains(",\n  ]"),
        "a trailing comma before a close: {out}"
    );
    assert!(
        !out.contains(",\n]"),
        "a trailing comma before the end: {out}"
    );
    assert_eq!(out.matches('{').count(), out.matches('}').count(), "{out}");
    assert_eq!(out.matches('[').count(), out.matches(']').count(), "{out}");
    assert!(out.trim_end().ends_with('}'), "{out}");
}

#[test]
fn an_empty_app_still_produces_a_manifest() {
    let out = gen_manifest(&[], &[], &[], None, &config());
    assert!(out.contains("\"routes\": ["), "{out}");
    assert_eq!(out.matches('{').count(), out.matches('}').count(), "{out}");
}

// --------------------------------------------------------------------- rpc

/// The dispatcher is the whole of the runtime lookup: a `match` on the name
/// the client sent, written out here so the compiler resolves it.
#[test]
fn a_page_with_rpcs_gets_a_dispatcher() {
    let entries = with_rpcs(app(), "src/app/users/page.rs", &["greet", "divide"]);
    let out = gen_routes(&entries, &[], &config());
    assert!(
        out.contains("async fn rpc_p_users(req: axum::extract::Request)"),
        "{out}"
    );
    assert!(
        out.contains("\"greet\" => p_users::__rahti_rpc_greet(req).await"),
        "{out}"
    );
    assert!(
        out.contains("\"divide\" => p_users::__rahti_rpc_divide(req).await"),
        "{out}"
    );
    assert!(
        out.contains("other => ::rahti::rpc_unknown(other)"),
        "{out}"
    );
}

/// POST on the page's own URL, which is where the client sends it.
#[test]
fn the_rpcs_answer_the_pages_own_url() {
    let entries = with_rpcs(app(), "src/app/users/page.rs", &["greet"]);
    let out = gen_routes(&entries, &[], &config());
    assert!(
        out.contains(".route(\"/users\", axum::routing::post(rpc_p_users))"),
        "{out}"
    );
    // And the page is still a GET.
    assert!(
        out.contains("::rahti::convention::page(\"src/app/users/page.rs\", p_users::page)"),
        "{out}"
    );
}

/// A layout would wrap the JSON in a document, and an error boundary would
/// replace it with one. The rpc router carries neither.
#[test]
fn the_rpcs_are_not_wrapped_in_the_pages_layers() {
    let entries = with_rpcs(app(), "src/app/users/page.rs", &["greet"]);
    let out = gen_routes(&entries, &[], &config());
    let rpc = out
        .split("let rpc = Router::new()")
        .nth(1)
        .unwrap_or_else(|| panic!("{out}"));
    let rpc = rpc.split(";").next().unwrap();
    assert!(!rpc.contains("apply_layout"), "{rpc}");
    assert!(!rpc.contains("apply_error"), "{rpc}");
    // A panic still has to come back as JSON.
    assert!(rpc.contains("::rahti::rpc_panic_response"), "{rpc}");
}

/// The token the client sends back is set on the page it is called from, so
/// the layer sits outside everything.
#[test]
fn an_app_with_rpcs_issues_csrf_tokens() {
    let out = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["greet"]),
        &[],
        &config(),
    );
    assert!(out.contains("            ::rahti::csrf(),\n"), "{out}");
}

#[test]
fn security_headers_wrap_the_complete_router() {
    let with_rpc = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["greet"]),
        &[],
        &config(),
    );
    let without_rpc = gen_routes(&app(), &[], &config());
    let security = "::rahti::security_headers(),";
    let rate = "::rahti::rate_limit_state(::rahti::public_dir(PUBLIC_DIR))";
    let observability = "::rahti::observability::layer(observability),";
    let probes = "::rahti::observability::routes(observability)";

    for out in [&with_rpc, &without_rpc] {
        assert_eq!(out.matches(security).count(), 1, "{out}");
        assert_eq!(out.matches(rate).count(), 1, "{out}");
        assert_eq!(out.matches(observability).count(), 1, "{out}");
        assert_eq!(out.matches(probes).count(), 1, "{out}");
    }

    // One stack, written outermost first.
    let csrf = with_rpc.rfind("::rahti::csrf").unwrap();
    let rate = with_rpc.rfind("::rahti::rate_limit(").unwrap();
    let compression = with_rpc.rfind("::rahti::compression(),").unwrap();
    let security = with_rpc.rfind("::rahti::security_headers").unwrap();
    let observability = with_rpc.rfind(observability).unwrap();
    assert!(
        observability < security && security < compression && compression < rate && rate < csrf,
        "{with_rpc}"
    );
}

/// The framework's layers go on in one `layer` call. Axum boxes a router's
/// routes again for every call, and each box copies the chain inside it on
/// every request.
#[test]
fn the_framework_layers_are_one_stack() {
    let out = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["greet"]),
        &[],
        &config(),
    );
    let complete_router = out.split("    Router::new()\n").last().unwrap();
    // The root 404 carries the auth guard on its own service, inside the
    // fallback; the router itself takes one stack.
    let guarded_404 = "axum::routing::any(not_found).layer(::rahti::auth_guard())";
    assert!(complete_router.contains(guarded_404), "{out}");
    let router_layers = complete_router.replace(guarded_404, "");
    assert_eq!(router_layers.matches(".layer(").count(), 1, "{out}");
    assert!(
        complete_router.contains(
            "        .layer((\n            ::rahti::observability::layer(observability),\n"
        ),
        "{out}"
    );
    assert!(
        complete_router.contains("            ::rahti::revalidate(),\n        ))\n}"),
        "{out}"
    );
}

/// A tuple is a layer up to sixteen members, so a longer stack continues in
/// a tuple that is its sixteenth.
#[test]
fn a_long_stack_continues_in_a_nested_tuple() {
    let layers: Vec<String> = (0..18).map(|n| format!("layer_{n}()")).collect();
    let out = layer_stack(&layers);

    let (head, nested) = out.split_once("            (\n").expect("a nested tuple");
    assert_eq!(head.matches("layer_").count(), 15, "{out}");
    assert_eq!(nested.matches("layer_").count(), 3, "{out}");
    assert!(
        nested.contains("                layer_17(),\n            ),\n        ))\n"),
        "{out}"
    );

    assert_eq!(layer_stack(&[]), "");
    assert_eq!(layer_stack(&layers[..1]), "        .layer(layer_0())\n");
}

/// Compression is one layer over the whole router, outside every route group
/// and so outside a page cache, which stores documents uncompressed.
#[test]
fn compression_wraps_the_complete_router_once() {
    let out = gen_routes(&app(), &[], &config());
    let compression = "::rahti::compression(),";

    assert_eq!(out.matches(compression).count(), 1, "{out}");
    assert!(
        out.rfind("ServeDir::new").unwrap() < out.rfind(compression).unwrap(),
        "{out}"
    );
}

/// The asset version and the entry's imports are read once, before the
/// router is assembled, and the versioned prefix has one route.
#[test]
fn the_router_installs_assets_from_the_public_directory() {
    let out = gen_routes(&app(), &[], &config());
    let install = "::rahti::install_assets(&::rahti::public_dir(PUBLIC_DIR));";
    let routes = ".merge(::rahti::asset_routes(::rahti::public_dir(PUBLIC_DIR)))";
    assert_eq!(out.matches(routes).count(), 1, "{out}");

    assert_eq!(out.matches(install).count(), 1, "{out}");
    assert!(
        out.find(install).unwrap() < out.find("Router::new()").unwrap(),
        "{out}"
    );
}

/// The auth layer goes over every page group, so a private route is refused
/// before its handler runs — and over the rpc router, so `#[rpc(auth)]` has a
/// session to check and `auth::sign_in` has somewhere to write its cookie.
#[test]
fn every_group_and_the_rpc_router_carry_the_auth_layer() {
    let out = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["greet"]),
        &[],
        &config(),
    );

    let layer = "::rahti::auth_guard(),";
    let groups = out.matches("let group_").count();
    // One per group, plus the rpc router.
    assert_eq!(out.matches(layer).count(), groups + 1, "{out}");

    // Outermost of a group's layers, so a redirect is not wrapped in the
    // document the page would have rendered in: the group's last `layer`
    // call is its stack, and the stack is written outermost first.
    let group = out
        .split("let group_0 = Router::new()")
        .nth(1)
        .and_then(|rest| rest.split(";").next())
        .unwrap_or_else(|| panic!("{out}"));
    let stack = group.rsplit(".layer(").next().unwrap();
    assert!(
        stack
            .trim_start_matches('(')
            .trim_start()
            .starts_with(layer),
        "{group}"
    );
}

#[test]
fn every_dynamic_router_carries_the_application_pipeline_inside_auth() {
    let out = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["greet"]),
        &[],
        &config(),
    );
    let pipeline = "::rahti::request_pipeline::layer(";
    let auth = "::rahti::auth_guard";
    let groups = out.matches("let group_").count();

    // Once per page/API group, plus the separate RPC router.
    assert_eq!(out.matches(pipeline).count(), groups + 1, "{out}");

    for dynamic in out
        .split("let group_")
        .skip(1)
        .take(groups)
        .chain(out.split("let rpc = Router::new()").nth(1))
    {
        let dynamic = dynamic.split(';').next().unwrap();
        let pipeline_at = dynamic
            .find(pipeline)
            .unwrap_or_else(|| panic!("{dynamic}"));
        let auth_at = dynamic.find(auth).unwrap_or_else(|| panic!("{dynamic}"));
        // A stack is written outermost first, so source order here means
        // auth encloses and cannot be bypassed by the application chain.
        assert!(auth_at < pipeline_at, "{dynamic}");
    }

    // Framework fallbacks and endpoints are merged outside the dynamic groups.
    let complete_router = out.split("    Router::new()\n").last().unwrap();
    assert!(!complete_router.contains(pipeline), "{complete_router}");
}

/// Unlike the CSRF layer, which exists only when there is an rpc to protect:
/// an app with no rpcs can still have a page behind a login.
#[test]
fn an_app_without_rpcs_still_carries_the_auth_layer() {
    let out = gen_routes(&app(), &[], &config());
    assert!(out.contains("::rahti::auth_guard(),"), "{out}");
}

/// Nothing to protect, nothing to pay: an app without an `#[rpc]` gets no
/// dispatcher, no extra router and no cookie.
#[test]
fn an_app_without_rpcs_carries_none_of_it() {
    let out = gen_routes(&app(), &[], &config());
    assert!(!out.contains("rpc"), "{out}");
}

#[test]
fn the_doc_comment_names_the_rpcs_a_page_answers() {
    let out = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["greet"]),
        &[],
        &config(),
    );
    assert!(out.contains("rpc: greet"), "{out}");
}

/// An optional catch-all answers two URLs, and both of them are the page.
#[test]
fn every_url_of_a_page_answers_its_rpcs() {
    let entries = with_rpcs(
        entries(&[(PAGE, "src/app/docs/[[...slug]]/page.rs", &[])]),
        "src/app/docs/[[...slug]]/page.rs",
        &["search"],
    );
    let out = gen_routes(&entries, &[], &config());
    assert!(
        out.contains(".route(\"/docs\", axum::routing::post(rpc_p_docs_slug))"),
        "{out}"
    );
    assert!(
        out.contains(".route(\"/docs/{*slug}\", axum::routing::post(rpc_p_docs_slug))"),
        "{out}"
    );
}

#[test]
fn the_manifest_lists_the_rpcs_of_a_page() {
    let entries = with_rpcs(app(), "src/app/users/page.rs", &["greet", "divide"]);
    let out = gen_manifest(&entries, &[], &[], None, &config());
    let line = out
        .lines()
        .find(|line| line.contains("src/app/users/page.rs"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("\"rpcs\": [\"greet\", \"divide\"]"), "{line}");
    assert!(line.contains("\"methods\": [\"GET\", \"POST\"]"), "{line}");
}

/// An upload is larger than axum's default body limit, and a limit has to be
/// raised where the body arrives rather than where it is read.
#[test]
fn the_rpc_router_accepts_an_upload_sized_body() {
    let out = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["receive"]),
        &[],
        &config(),
    );
    assert!(
        out.contains("axum::extract::DefaultBodyLimit::max(::rahti::max_upload()),"),
        "{out}"
    );
}

// -------------------------------------------------------- rpc in a component

/// The rpcs a `src/components/` file declares.
fn component_rpcs(rpcs: &[(&str, &str)]) -> Vec<Rpc> {
    rpcs.iter()
        .map(|(module, name)| Rpc {
            name: (*name).to_string(),
            module: (*module).to_string(),
            file: format!("src/components/{}.rs", module.replace("::", "/")),
            auth: false,
        })
        .collect()
}

/// A component has no URL of its own, so every page falls through to one
/// dispatcher — which asks the link-time registry rather than a generated
/// `match`, because there is no single page for such a `match` to sit on.
#[test]
fn a_component_rpc_gets_a_dispatcher_of_its_own() {
    let out = gen_routes(
        &app(),
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );

    assert!(
        out.contains("async fn component_rpc(name: &str, req: axum::extract::Request)"),
        "{out}"
    );
    assert!(
        out.contains("::rahti::dispatch_registered(name, PAGE_RPCS, req).await"),
        "{out}"
    );
}

/// A page's rpcs are in the registry too, so the fallback is handed the list
/// to refuse: without it any page could answer any other page's rpc.
#[test]
fn the_page_rpcs_are_withheld_from_the_fallback() {
    let entries = with_rpcs(app(), "src/app/users/page.rs", &["greet", "hello"]);
    let out = gen_routes(
        &entries,
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );

    assert!(out.contains("const PAGE_RPCS: &[&str] = &["), "{out}");
    for name in ["greet", "hello"] {
        assert!(
            out.contains(&format!("    \"{name}\",")),
            "{name} missing from PAGE_RPCS:\n{out}"
        );
    }
    assert!(
        !out.contains("    \"like\","),
        "a component rpc belongs to no URL, so it is not withheld:\n{out}"
    );
}

/// A binary can only be checked for clashing names once everything is linked
/// into it, which is the first thing the router does.
#[test]
fn the_router_checks_the_rpc_names_at_startup() {
    let out = gen_routes(
        &app(),
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );
    assert!(
        out.contains("::rahti::check_rpc_names(PAGE_RPCS);"),
        "{out}"
    );
}

/// The client posts to the page it is on, and the page cannot know which
/// components it rendered — so a name it does not have falls through rather
/// than being refused.
#[test]
fn a_page_falls_through_to_the_components() {
    let entries = with_rpcs(app(), "src/app/users/page.rs", &["greet"]);
    let out = gen_routes(
        &entries,
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );

    let dispatcher = out
        .split("async fn rpc_p_users")
        .nth(1)
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        dispatcher.contains("\"greet\" => p_users::__rahti_rpc_greet(req).await"),
        "{out}"
    );
    assert!(
        dispatcher.contains("_ => component_rpc(&name, req).await"),
        "{out}"
    );
}

/// A page with no `#[rpc]` of its own still renders components, so its URL
/// answers POST with nothing but the fallthrough.
#[test]
fn a_page_without_rpcs_still_answers_post_for_them() {
    let out = gen_routes(
        &app(),
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );

    assert!(
        out.contains("async fn rpc_components(req: axum::extract::Request)"),
        "{out}"
    );
    assert!(
        out.contains(".route(\"/users\", axum::routing::post(rpc_components))"),
        "{out}"
    );
    assert!(
        out.contains(".route(\"/\", axum::routing::post(rpc_components))"),
        "{out}"
    );
}

/// In an app whose components declare no rpc, a page without one of its own
/// still answers POST once any page has an rpc: a call to it names no rpc
/// there, which is the 404 any unknown name gets, never a 405.
#[test]
fn a_page_without_rpcs_answers_an_unknown_name_with_404() {
    let out = gen_routes(
        &with_rpcs(app(), "src/app/users/page.rs", &["greet"]),
        &[],
        &config(),
    );
    assert!(
        out.contains("async fn rpc_none(req: axum::extract::Request)"),
        "{out}"
    );
    assert!(out.contains("::rahti::rpc_unknown(&name)"), "{out}");
    assert!(
        out.contains(".route(\"/\", axum::routing::post(rpc_none))"),
        "{out}"
    );
    assert!(!out.contains("rpc_components"), "{out}");
    assert!(
        out.contains("/// - `/customers` [GET, POST] — src/app/customers/page.rs"),
        "{out}"
    );
}

/// When every page declares an rpc, nothing falls back for a page without
/// one, and no such handler is written for rustc to call dead.
#[test]
fn no_fallback_handler_is_written_when_every_page_has_rpcs() {
    let pages = entries(&[
        (PAGE, "src/app/page.rs", &[]),
        (PAGE, "src/app/cart/page.rs", &[]),
    ]);
    let pages = with_rpcs(pages, "src/app/page.rs", &["load"]);
    let pages = with_rpcs(pages, "src/app/cart/page.rs", &["add"]);
    for components in [component_rpcs(&[("like_button", "like")]), Vec::new()] {
        let out = gen_routes(&pages, &components, &config());
        assert!(!out.contains("rpc_components"), "{out}");
        assert!(!out.contains("rpc_none"), "{out}");
    }
}

/// A mistake only the build can see is written into the router as a
/// `compile_error!`, below the header, so rustc reports it as one error.
#[test]
fn a_refusal_is_a_compile_error_in_the_router() {
    let routes = gen_routes(&app(), &[], &config());
    assert_eq!(refused(&[], routes.clone()), routes);
    let out = refused(
        &["rahti: two components declare an rpc named `like`.\n  a.rs\n  b.rs".to_string()],
        routes,
    );
    assert!(out.starts_with("// @generated by rahti-build"), "{out}");
    assert!(
        out.contains(
            "\n\ncompile_error!(\"rahti: two components declare an rpc named `like`.\\n  a.rs\\n  b.rs\");\n"
        ),
        "{out}"
    );
    assert!(out.contains("pub fn router() -> Router"), "{out}");
}

/// A `route.rs` answers its own methods and renders no component, so it is
/// left alone.
#[test]
fn a_route_handler_is_not_given_a_component_dispatcher() {
    let out = gen_routes(
        &app(),
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );
    assert!(
        !out.contains(".route(\"/api/health\", axum::routing::post(rpc_components))"),
        "{out}"
    );
}

/// The cookie the client reads back is what makes the call possible, and a
/// component rpc needs it as much as a page's.
#[test]
fn a_component_rpc_alone_still_issues_csrf_tokens() {
    let out = gen_routes(
        &app(),
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );
    assert!(out.contains("            ::rahti::csrf(),\n"), "{out}");
    assert!(out.contains("::rahti::rpc_panic_response"), "{out}");
}

#[test]
fn the_doc_comment_names_the_component_rpcs() {
    let out = gen_routes(
        &app(),
        &component_rpcs(&[("like_button", "like")]),
        &config(),
    );
    assert!(out.contains("also answers the component rpcs"), "{out}");
    assert!(
        out.contains("/// - `/users` [GET, POST] — src/app/users/page.rs"),
        "{out}"
    );
}

#[test]
fn the_manifest_lists_the_rpcs_of_a_component() {
    let out = gen_manifest(
        &app(),
        &["src/components/like_button.rs".to_string()],
        &component_rpcs(&[("like_button", "like")]),
        None,
        &config(),
    );

    assert!(
        out.contains(
            "{ \"file\": \"src/components/like_button.rs\", \"declares\": [], \"rpcs\": [{ \"name\": \"like\", \"module\": \"like_button\", \"auth\": false }] }"
        ),
        "{out}"
    );
    let page = out
        .lines()
        .find(|line| line.contains("src/app/users/page.rs"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(page.contains("\"methods\": [\"GET\", \"POST\"]"), "{page}");
}

// ----------------------------------------------------------------- sockets

/// The endpoint is merged only when a `#[socket]` exists to answer on it —
/// an app without one must never reference `rahti::ws`, because the module
/// only exists behind the `ws` feature.
#[test]
fn sockets_merge_the_endpoint() {
    let out = routes_rs(
        &app(),
        &[],
        &sockets(&[("chat", "src/app/page.rs")]),
        &config(),
    );
    assert!(out.contains(".merge(::rahti::ws::routes())"), "{out}");
    // The hint sits beside the line the missing feature would break.
    assert!(out.contains("features = [\"ws\"]"), "{out}");
    // And the doc comment names what connects where.
    assert!(out.contains("/// - `chat` — src/app/page.rs"), "{out}");
}

#[test]
fn no_sockets_means_no_endpoint() {
    let out = gen_routes(&app(), &[], &config());
    assert!(!out.contains("rahti::ws"), "{out}");
}

#[test]
fn the_manifest_lists_the_sockets() {
    let out = manifest_json(&Manifest {
        entries: &app(),
        components: &[],
        declared: &[],
        component_rpcs: &[],
        sockets: &sockets(&[
            ("chat", "src/app/page.rs"),
            ("feed", "src/components/ticker.rs"),
        ]),
        jobs: &[],
        database: None,
        config: &config(),
        contracts: &serde_json::json!([]),
        context: &serde_json::json!({}),
        rpc_types: &serde_json::json!({}),
    });
    assert!(
        out.contains("{ \"name\": \"chat\", \"file\": \"src/app/page.rs\", \"auth\": false },"),
        "{out}"
    );
    assert!(
        out.contains(
            "{ \"name\": \"feed\", \"file\": \"src/components/ticker.rs\", \"auth\": false }"
        ),
        "{out}"
    );
}

#[test]
fn the_manifest_says_whether_other_agents_can_reach_the_application() {
    let manifest = |config: &Config| {
        let out = manifest_json(&Manifest {
            entries: &app(),
            components: &[],
            declared: &[],
            component_rpcs: &[],
            sockets: &[],
            jobs: &[],
            database: None,
            config,
            contracts: &serde_json::json!([]),
            context: &serde_json::json!({}),
            rpc_types: &serde_json::json!({}),
        });
        serde_json::from_str::<serde_json::Value>(&out).expect("a JSON manifest")
    };
    let mut config = config();
    assert!(manifest(&config)["a2a"].is_null());
    config.a2a = true;
    let a2a = &manifest(&config)["a2a"];
    assert_eq!(a2a["file"], "src/a2a_agent.rs");
    assert_eq!(a2a["endpoint"], "/a2a");
    assert_eq!(a2a["agentCard"], "/.well-known/agent-card.json");
    assert_eq!(a2a["protocolVersion"], "1.0");
}

#[test]
fn the_manifest_marks_authenticated_sockets() {
    let mut guarded = sockets(&[("private_feed", "src/app/account/page.rs")]);
    guarded[0].auth = true;
    let out = manifest_json(&Manifest {
        entries: &app(),
        components: &[],
        declared: &[],
        component_rpcs: &[],
        sockets: &guarded,
        jobs: &[],
        database: None,
        config: &config(),
        contracts: &serde_json::json!([]),
        context: &serde_json::json!({}),
        rpc_types: &serde_json::json!({}),
    });
    assert!(
        out.contains(
            "{ \"name\": \"private_feed\", \"file\": \"src/app/account/page.rs\", \"auth\": true }"
        ),
        "{out}"
    );
}

#[test]
fn an_app_without_sockets_still_says_so() {
    let out = gen_manifest(&app(), &[], &[], None, &config());
    assert!(out.contains("\"sockets\": [\n  ],"), "{out}");
}
