//! Walking `app/`: what is found, what is watched, and what is refused.

use super::*;
use crate::tree::Tree;

/// A walked tree, with entries looked up by their path below its root.
struct Scanned {
    root: String,
    scan: Scan,
}

fn walk_tree(tree: &Tree) -> Scanned {
    Scanned {
        root: tree.path().to_string_lossy().replace('\\', "/"),
        scan: scan(tree.path()),
    }
}

impl Scanned {
    /// The entry for `relative`, a path below the app root.
    fn entry(&self, relative: &str) -> &Entry {
        let wanted = format!("{}/{relative}", self.root);
        self.scan
            .entries
            .iter()
            .find(|e| e.file == wanted)
            .unwrap_or_else(|| {
                panic!(
                    "no entry for {relative}; found {:?}",
                    self.scan
                        .entries
                        .iter()
                        .map(|e| &e.file)
                        .collect::<Vec<_>>()
                )
            })
    }

    fn urls(&self, relative: &str) -> Vec<String> {
        self.entry(relative).urls.clone()
    }

    fn entries(&self) -> &[Entry] {
        &self.scan.entries
    }

    fn watched(&self) -> &[String] {
        &self.scan.watched
    }
}

// ------------------------------------------------------------------ finding

#[test]
fn every_convention_file_is_found() {
    let tree = Tree::new("finds");
    tree.page("page.rs")
        .layout("layout.rs")
        .error("error.rs")
        .file(
            "not-found.rs",
            "pub async fn not_found() -> Html { todo!() }",
        )
        .loading("loading.rs")
        .file("api/health/route.rs", "pub async fn get() {}");

    let scanned = walk_tree(&tree);
    assert_eq!(scanned.entries().len(), 6);
    assert_eq!(scanned.entry("page.rs").kind, Kind::Page);
    assert_eq!(scanned.entry("layout.rs").kind, Kind::Layout);
    assert_eq!(scanned.entry("error.rs").kind, Kind::Error);
    assert_eq!(scanned.entry("not-found.rs").kind, Kind::NotFound);
    assert_eq!(scanned.entry("loading.rs").kind, Kind::Loading);
    assert_eq!(scanned.entry("api/health/route.rs").kind, Kind::Route);
}

#[test]
fn ordinary_code_beside_a_page_is_ignored() {
    let tree = Tree::new("ignores");
    tree.page("page.rs")
        .file("helpers.rs", "pub fn help() {}")
        .file("README.md", "hello");

    assert_eq!(walk_tree(&tree).entries().len(), 1);
}

/// `_folder` is colocated code — never routed, and never walked.
#[test]
fn an_underscored_directory_is_private() {
    let tree = Tree::new("private");
    tree.page("page.rs").page("_lib/page.rs");

    let scanned = walk_tree(&tree);
    assert_eq!(scanned.entries().len(), 1);
    assert!(!scanned.watched().iter().any(|w| w.contains("_lib")));
}

/// The filesystem enumerates in whatever order it likes; the scan must not.
#[test]
fn the_scan_is_ordered() {
    let tree = Tree::new("ordered");
    tree.page("zebra/page.rs")
        .page("alpha/page.rs")
        .page("page.rs");

    let scanned = walk_tree(&tree);
    let files: Vec<&str> = scanned.entries().iter().map(|e| e.file.as_str()).collect();
    let mut sorted = files.clone();
    sorted.sort();
    assert_eq!(files, sorted);
}

// --------------------------------------------------------------------- urls

#[test]
fn a_page_answers_the_url_its_directory_spells() {
    let tree = Tree::new("urls");
    tree.page("page.rs")
        .page("users/page.rs")
        .page("customers/[id]/page.rs")
        .page("posts/[...id]/page.rs")
        .page("docs/[[...slug]]/page.rs")
        .page("(marketing)/adds/page.rs");

    let scanned = walk_tree(&tree);
    assert_eq!(scanned.urls("page.rs"), vec!["/"]);
    assert_eq!(scanned.urls("users/page.rs"), vec!["/users"]);
    assert_eq!(
        scanned.urls("customers/[id]/page.rs"),
        vec!["/customers/{id}"]
    );
    assert_eq!(scanned.urls("posts/[...id]/page.rs"), vec!["/posts/{*id}"]);
    assert_eq!(
        scanned.urls("docs/[[...slug]]/page.rs"),
        vec!["/docs", "/docs/{*slug}"]
    );
    assert_eq!(scanned.urls("(marketing)/adds/page.rs"), vec!["/adds"]);
}

/// A layout wraps pages, an error boundary catches them; neither is reachable
/// on its own, so neither claims a URL.
#[test]
fn layouts_and_boundaries_claim_no_url() {
    let tree = Tree::new("nourls");
    tree.page("page.rs").layout("layout.rs").error("error.rs");

    let scanned = walk_tree(&tree);
    assert!(scanned.entry("layout.rs").urls.is_empty());
    assert!(scanned.entry("error.rs").urls.is_empty());
}

#[test]
fn pages_and_layouts_report_static_metadata() {
    let tree = Tree::new("metadata");
    tree.file(
        "layout.rs",
        "pub fn metadata() -> Metadata { todo!() }\npub fn layout(children: Html) -> Html { children }",
    )
    .file(
        "page.rs",
        "pub fn metadata() -> Metadata { todo!() }\npub async fn page() -> Html { todo!() }",
    )
    .file(
        "plain/page.rs",
        "/// `pub fn metadata()` is only an example.\npub async fn page() -> Html { todo!() }",
    );

    let scanned = walk_tree(&tree);
    assert!(scanned.entry("layout.rs").metadata);
    assert!(scanned.entry("page.rs").metadata);
    assert!(!scanned.entry("plain/page.rs").metadata);
}

#[test]
fn a_dynamic_page_reports_its_static_paths_provider() {
    let tree = Tree::new("static-paths");
    tree.file(
        "posts/[id]/page.rs",
        "pub async fn static_paths() -> Vec<&'static str> { vec![\"/posts/1\"] }\npub async fn page() -> Html { todo!() }",
    );
    assert!(walk_tree(&tree).entry("posts/[id]/page.rs").static_paths);
}

#[test]
#[should_panic(expected = "not a dynamic page")]
fn a_static_page_does_not_take_static_paths() {
    let tree = Tree::new("unneeded-static-paths");
    tree.file(
        "about/page.rs",
        "pub async fn static_paths() -> Vec<&'static str> { vec![] }\npub async fn page() -> Html { todo!() }",
    );
    scan(tree.path());
}

#[test]
fn a_page_can_declare_its_cache_policy() {
    let tree = Tree::new("page-cache");
    tree.file(
        "news/page.rs",
        "pub fn cache() -> PageCache { PageCache::seconds(60) }\npub async fn page() -> Html { todo!() }",
    );
    assert!(walk_tree(&tree).entry("news/page.rs").page_cache);
}

#[test]
#[should_panic(expected = "page caching belongs only")]
fn a_layout_cannot_declare_a_page_cache() {
    let tree = Tree::new("layout-cache");
    tree.file(
        "layout.rs",
        "pub fn cache() -> PageCache { PageCache::seconds(60) }\npub fn layout(children: Html) -> Html { children }",
    )
    .file("page.rs", "pub async fn page() -> Html { todo!() }");
    scan(tree.path());
}

// ------------------------------------------------------------------ methods

#[test]
fn a_route_reports_the_methods_it_exports() {
    let tree = Tree::new("methods");
    tree.file(
        "api/route.rs",
        "pub async fn get() {}\npub async fn post() {}\npub async fn delete<T>() {}\npub async fn options() {}",
    );

    assert_eq!(
        walk_tree(&tree).entry("api/route.rs").methods,
        vec!["get", "post", "delete", "options"]
    );
}

/// A `route.rs` with nothing to call is a file the generated router would
/// fail to compile against.
#[test]
#[should_panic(expected = "exports no handlers")]
fn a_route_without_handlers_is_refused() {
    let tree = Tree::new("nomethods");
    tree.file("api/route.rs", "pub async fn handler() {}");
    scan(tree.path());
}

// ------------------------------------------------------------------ exports

#[test]
#[should_panic(expected = "exports no layout")]
fn a_layout_without_its_function_is_refused() {
    let tree = Tree::new("nolayout");
    tree.page("page.rs")
        .file("layout.rs", "// nothing here yet");
    scan(tree.path());
}

#[test]
#[should_panic(expected = "exports no error")]
fn an_error_boundary_without_its_function_is_refused() {
    let tree = Tree::new("noerror");
    tree.page("page.rs").file("error.rs", "// nothing here yet");
    scan(tree.path());
}

#[test]
#[should_panic(expected = "exports no loading")]
fn a_loading_region_without_its_function_is_refused() {
    let tree = Tree::new("noloading");
    tree.page("page.rs")
        .file("loading.rs", "// nothing here yet");
    scan(tree.path());
}

// ------------------------------------------------------------------ loading

/// The runtime matches a region's folder against the path being opened,
/// `[id]` taking any one segment, so a region may sit under a dynamic
/// segment or a catch-all.
#[test]
fn a_loading_region_under_a_dynamic_segment_is_kept() {
    let tree = Tree::new("dynloading");
    tree.page("customers/[id]/page.rs")
        .loading("customers/[id]/loading.rs")
        .page("posts/[...id]/page.rs")
        .loading("posts/[...id]/loading.rs");
    let scanned = walk_tree(&tree);
    assert_eq!(
        scanned.entry("customers/[id]/loading.rs").kind,
        Kind::Loading
    );
    assert_eq!(
        scanned.entry("posts/[...id]/loading.rs").kind,
        Kind::Loading
    );
}

/// An optional catch-all answers for its parent path too, so a region on it
/// and one on the parent cover `/docs` alike.
#[test]
#[should_panic(expected = "two `loading.rs` files cover the same path `/docs`")]
fn a_region_on_an_optional_catch_all_and_its_parent_are_refused() {
    let tree = Tree::new("optloading");
    tree.page("docs/[[...slug]]/page.rs")
        .loading("docs/[[...slug]]/loading.rs")
        .loading("docs/loading.rs");
    scan(tree.path());
}

/// A group contributes no URL segment, so a region inside one covers the
/// group's parent path.
#[test]
fn a_loading_region_inside_a_route_group_is_kept() {
    let tree = Tree::new("grouploading");
    tree.page("(marketing)/adds/page.rs")
        .loading("(marketing)/loading.rs");
    let scanned = walk_tree(&tree);
    assert_eq!(scanned.entry("(marketing)/loading.rs").kind, Kind::Loading);
}

// --------------------------------------------------------------- components

// ----------------------------------------------------------------- watching

/// Cargo compares a directory's own mtime, and deleting `app/(marketing)/x/`
/// bumps `(marketing)` while leaving `app` untouched. Watching only the root
/// would leave the generated router pointing at a deleted file.
#[test]
fn every_directory_and_file_is_watched() {
    let tree = Tree::new("watched");
    tree.page("page.rs").page("(marketing)/adds/page.rs");

    let scanned = walk_tree(&tree);
    for expected in [
        "/(marketing)",
        "/(marketing)/adds",
        "/(marketing)/adds/page.rs",
        "/page.rs",
    ] {
        assert!(
            scanned.watched().iter().any(|w| w.ends_with(expected)),
            "{expected} is not watched: {:?}",
            scanned.watched()
        );
    }
    assert!(scanned.watched().contains(&scanned.root));
}

// --------------------------------------------------------------- validation

#[test]
#[should_panic(expected = "cannot define both UI and an API handler")]
fn a_segment_cannot_be_both_ui_and_an_api() {
    let tree = Tree::new("both");
    tree.page("api/page.rs")
        .file("api/route.rs", "pub async fn get() {}");
    scan(tree.path());
}

/// A group and an optional catch-all both claim their parent path.
#[test]
#[should_panic(expected = "resolve to the same URL")]
fn two_files_cannot_answer_one_url() {
    let tree = Tree::new("dupurl");
    tree.page("page.rs").page("(marketing)/page.rs");
    scan(tree.path());
}

#[test]
#[should_panic(expected = "app directory not found")]
fn a_missing_app_directory_is_reported() {
    let tree = Tree::new("missing");
    scan(&tree.path().join("nowhere"));
}

/// An app with no pages yet still has to build.
#[test]
fn an_empty_app_directory_scans_to_nothing() {
    let tree = Tree::new("empty");
    let scanned = walk_tree(&tree);
    assert!(scanned.entries().is_empty());
    assert_eq!(
        scanned.watched().len(),
        1,
        "the root itself is still watched"
    );
}

// --------------------------------------------------------------------- rpc

/// The dispatcher is written from this list, so the order is the order the
/// arms are generated in and the names have to be the functions' own.
#[test]
fn a_page_records_its_rpc_functions() {
    let tree = Tree::new("rpcs");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n\
         #[rpc]\n\
         pub async fn greet(name: String) -> Greeting { todo!() }\n\
         #[rpc]\n\
         async fn divide(a: f64, b: f64) -> Result<f64> { todo!() }\n",
    );

    let scanned = walk_tree(&tree);
    assert_eq!(scanned.entry("page.rs").rpcs, vec!["greet", "divide"]);
}

/// `#[rpc(auth)]` is the same rpc with a session check inside the shim, so the
/// dispatcher still has to know its name. A scan that only matched the bare
/// attribute would leave the function compiled and unreachable.
#[test]
fn a_guarded_rpc_is_recorded_like_any_other() {
    let tree = Tree::new("rpc-auth");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n\
         #[rpc]\n\
         pub async fn read() -> Report { todo!() }\n\
         #[rpc(auth)]\n\
         pub async fn write(name: String) -> Report { todo!() }\n",
    );

    let scanned = walk_tree(&tree);
    assert_eq!(scanned.entry("page.rs").rpcs, vec!["read", "write"]);
    assert_eq!(scanned.entry("page.rs").auth_rpcs, vec!["write"]);
}

/// The arguments are the macro's to validate, against real tokens — but a line
/// that merely starts with the letters is not the attribute.
#[test]
fn something_that_only_looks_like_the_attribute_is_not_one() {
    let tree = Tree::new("rpc-lookalike");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n\
         #[rpcs]\n\
         pub async fn nope() -> Report { todo!() }\n\
         #[rpc_auth]\n\
         pub async fn also_nope() -> Report { todo!() }\n",
    );
    assert!(walk_tree(&tree).entry("page.rs").rpcs.is_empty());
}

#[test]
fn a_page_without_rpcs_records_none() {
    let tree = Tree::new("no-rpcs");
    tree.page("page.rs");
    assert!(walk_tree(&tree).entry("page.rs").rpcs.is_empty());
}

/// The scan is a text scan, so the attribute counts where it is written as
/// one: on a line of its own, not inside the prose above a function.
#[test]
fn an_rpc_named_in_a_doc_comment_is_not_one() {
    let tree = Tree::new("rpc-doc");
    tree.file(
        "page.rs",
        "/// Mentions `#[rpc]` in passing.\n\
         pub async fn page() -> Html { todo!() }\n",
    );
    assert!(walk_tree(&tree).entry("page.rs").rpcs.is_empty());
}

/// A documentation page shows an rpc as a sample, held in a string whose
/// lines are lines of the file. Only the rpc written as code is one.
#[test]
fn an_rpc_shown_in_a_string_is_not_one() {
    let tree = Tree::new("rpc-in-string");
    tree.file(
        "page.rs",
        r##"const SAMPLE: &str = "
#[rpc]
pub async fn sign_in(email: String) -> rahti::Result<()> { todo!() }
";
const RAW: &str = r#"
#[rpc(auth)]
pub async fn quoted(name: String) -> String { format!("\"{name}\"") }
"#;
const BYTES: &[u8] = br"
#[rpc]
pub async fn bytes() -> u8 { 0 }
";
pub async fn page() -> Html { todo!() }
#[rpc]
pub async fn save(name: String) -> String { todo!() }
"##,
    );
    let scanned = walk_tree(&tree);
    assert_eq!(scanned.entry("page.rs").rpcs, vec!["save"]);
    assert!(scanned.entry("page.rs").auth_rpcs.is_empty());
}

/// Code commented out with `/* … */`, nested or not, declares nothing.
#[test]
fn an_rpc_in_a_block_comment_is_not_one() {
    let tree = Tree::new("rpc-in-comment");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n\
         /* old version /* kept */\n\
         #[rpc]\n\
         pub async fn retired() -> u32 { 0 }\n\
         */\n\
         #[rpc]\n\
         pub async fn current() -> u32 { 1 }\n",
    );
    assert_eq!(walk_tree(&tree).entry("page.rs").rpcs, vec!["current"]);
}

/// Quotes that open no string — a char literal, a byte char, a lifetime, a raw
/// identifier — leave the code after them read as code.
#[test]
fn quotes_that_open_no_string_leave_later_rpcs_found() {
    let tree = Tree::new("rpc-after-quotes");
    tree.file(
        "page.rs",
        "const QUOTE: char = '\"';\n\
         const BYTE: u8 = b'\"';\n\
         const ESCAPED: char = '\\'';\n\
         fn first<'a>(text: &'a str) -> &'a str { text }\n\
         pub async fn page() -> Html { todo!() }\n\
         #[rpc]\n\
         pub async fn label(r#type: String) -> String { r#type }\n",
    );
    assert_eq!(walk_tree(&tree).entry("page.rs").rpcs, vec!["label"]);
}

/// Blanking keeps every line where it was, so what the scan reports still
/// points at the file as written.
#[test]
fn code_only_blanks_literals_and_keeps_lines() {
    let src = "let a = \"x\n#[rpc]\"; // note\nlet b = r#\"\"q\"\"#; /* c */ 'z'\n";
    let code = code_only(src);
    assert_eq!(code.lines().count(), src.lines().count());
    assert_eq!(code.len(), src.len());
    assert!(!code.contains("#[rpc]") && !code.contains("note") && !code.contains('z'));
    assert!(code.contains("let b = r#\"") && code.contains("\"#;"));
}

/// The client POSTs to the URL the page is on, so a `route.rs` has no page
/// for the call to come from — the shim would be written and never reached.
#[test]
#[should_panic(expected = "under `app/` an `#[rpc]` belongs in a `page.rs`")]
fn an_rpc_outside_a_page_is_refused() {
    let tree = Tree::new("rpc-route");
    tree.file(
        "api/route.rs",
        "pub async fn get() -> String { todo!() }\n\
         #[rpc]\n\
         pub async fn greet(name: String) -> String { todo!() }\n",
    );
    walk_tree(&tree);
}

#[test]
#[should_panic(expected = "two rpcs named `greet`")]
fn two_rpcs_of_one_name_are_refused() {
    let tree = Tree::new("rpc-clash");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n\
         #[rpc]\n\
         pub async fn greet(name: String) -> String { todo!() }\n\
         #[rpc]\n\
         pub async fn greet(other: String) -> String { todo!() }\n",
    );
    walk_tree(&tree);
}

#[test]
#[should_panic(expected = "with no function under it")]
fn an_rpc_over_nothing_is_refused() {
    let tree = Tree::new("rpc-dangling");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n#[rpc]\n",
    );
    walk_tree(&tree);
}

// ----------------------------------------------------------------- sockets

/// A socket is found the way an rpc is: as the attribute, on a line of its
/// own, in a `page.rs` — and `#[socket(auth)]` records the same name.
#[test]
fn a_page_records_its_socket_functions() {
    let tree = Tree::new("sockets");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n\
         #[socket]\n\
         pub async fn chat(room: String, mut socket: Socket) { todo!() }\n\
         #[socket(auth)]\n\
         pub async fn feed(mut socket: Socket) { todo!() }\n",
    );

    let scanned = walk_tree(&tree);
    assert_eq!(scanned.entry("page.rs").sockets, vec!["chat", "feed"]);
    assert_eq!(scanned.entry("page.rs").auth_sockets, vec!["feed"]);
    assert!(scanned.entry("page.rs").rpcs.is_empty());
}

#[test]
#[should_panic(expected = "under `app/` a `#[socket]` belongs in a `page.rs`")]
fn a_socket_outside_a_page_is_refused() {
    let tree = Tree::new("socket-layout");
    tree.file(
        "layout.rs",
        "pub fn layout(children: Html) -> Html { todo!() }\n\
         #[socket]\n\
         pub async fn chat(mut socket: Socket) { todo!() }\n",
    );
    walk_tree(&tree);
}

#[test]
#[should_panic(expected = "two sockets named `chat`")]
fn two_sockets_of_one_name_in_one_file_are_refused() {
    let tree = Tree::new("socket-clash");
    tree.file(
        "page.rs",
        "pub async fn page() -> Html { todo!() }\n\
         #[socket]\n\
         pub async fn chat(mut socket: Socket) { todo!() }\n\
         #[socket]\n\
         pub async fn chat(other: String, mut socket: Socket) { todo!() }\n",
    );
    walk_tree(&tree);
}

// ------------------------------------------------------ multiple root layouts

/// `app/layout.rs` has nothing above it, so it owns the document whether or
/// not it says so. A layout below it does not, unless it declares itself one.
#[test]
fn only_the_app_root_layout_is_a_document_root_by_default() {
    let tree = Tree::new("root-implicit");
    tree.page("page.rs")
        .layout("layout.rs")
        .layout("(marketing)/layout.rs")
        .page("(marketing)/adds/page.rs");

    let scanned = walk_tree(&tree);
    assert!(scanned.entry("layout.rs").root);
    assert!(!scanned.entry("(marketing)/layout.rs").root);
}

/// The marker is what a second root layout is written with.
#[test]
fn a_layout_can_declare_itself_a_document_root() {
    let tree = Tree::new("root-declared");
    tree.page("page.rs").layout("layout.rs").file(
        "(portal)/layout.rs",
        "pub const ROOT_LAYOUT: bool = true;\n\
         pub fn layout(children: Html) -> Html { children }\n",
    );
    tree.page("(portal)/portal/page.rs");

    let scanned = walk_tree(&tree);
    let portal = scanned.entry("(portal)/portal/page.rs");

    assert!(scanned.entry("(portal)/layout.rs").root);
    // The chain stops there: `app/layout.rs` renders a document of its own,
    // and two documents cannot nest.
    assert_eq!(
        layout_chain(portal, scanned.entries())
            .iter()
            .map(|l| l.file.clone())
            .collect::<Vec<_>>(),
        vec![format!("{}/(portal)/layout.rs", scanned.root)]
    );
    assert_eq!(
        root_layout(scanned.entry("page.rs"), scanned.entries()).map(|l| l.file.clone()),
        Some(format!("{}/layout.rs", scanned.root))
    );
}

/// With no `app/layout.rs`, the outermost layout of each group is the root —
/// the shape Next.js asks for.
#[test]
fn top_level_group_layouts_are_roots_of_their_own() {
    let tree = Tree::new("root-groups");
    tree.layout("(shop)/layout.rs")
        .page("(shop)/cart/page.rs")
        .layout("(admin)/layout.rs")
        .page("(admin)/users/page.rs");

    let scanned = walk_tree(&tree);
    let shop = root_layout(scanned.entry("(shop)/cart/page.rs"), scanned.entries());
    let admin = root_layout(scanned.entry("(admin)/users/page.rs"), scanned.entries());

    assert_eq!(
        shop.map(|l| l.file.clone()),
        Some(format!("{}/(shop)/layout.rs", scanned.root))
    );
    assert_eq!(
        admin.map(|l| l.file.clone()),
        Some(format!("{}/(admin)/layout.rs", scanned.root))
    );
}

/// A root layout that renders its children some other way than
/// `@{children}` gives the route no place to mount, so the page shows
/// nothing below the layout. Only the build knows the layout is a root, so
/// only the build can refuse it.
#[test]
fn a_root_layout_without_children_is_refused() {
    let tree = Tree::new("root-nochildren");
    tree.page("page.rs").file(
        "layout.rs",
        "pub fn layout(children: Html) -> Html {\n\
         \x20   html! {r##\"<html><body>@{Html::concat([children])}</body></html>\"##}\n\
         }\n",
    );
    // Reported with the rest of the compile, not by failing the build script,
    // and named by the file and line of the layout's template.
    let scanned = scan(tree.path());
    let [refusal] = scanned.refusals.as_slice() else {
        panic!("one refusal: {:?}", scanned.refusals);
    };
    assert!(
        refusal.starts_with("rahti[RAHTI_ROOT_LAYOUT_CHILDREN]: the root layout at "),
        "{refusal}"
    );
    assert!(
        refusal.contains("layout.rs:2 has no `@{children}`"),
        "{refusal}"
    );
    assert_eq!(scanned.entries.len(), 2, "the routes are still scanned");
}

/// `{pp.props.children}` is refused by `html!` where it is written, so the
/// build adds no second error for the same line.
#[test]
fn a_root_layout_reading_children_as_a_prop_is_left_to_the_macro() {
    let tree = Tree::new("root-prop-children");
    tree.page("page.rs").file(
        "layout.rs",
        "pub fn layout(children: Html) -> Html {\n\
         \x20   html! { <html><body>{pp.props.children}</body></html> }\n\
         }\n",
    );
    assert_eq!(scan(tree.path()).refusals, Vec::<String>::new());
}

#[test]
fn a_root_layout_placing_its_children_is_kept() {
    let tree = Tree::new("root-children");
    tree.page("page.rs").file(
        "layout.rs",
        "pub fn layout(children: Html) -> Html {\n\
         \x20   html! {r##\"<html><body>@{children}</body></html>\"##}\n\
         }\n",
    );

    assert!(walk_tree(&tree).entry("layout.rs").root);
}

/// A `@{children}` named in a comment is prose, not markup — it satisfies
/// nothing.
#[test]
fn children_in_a_comment_do_not_count() {
    let tree = Tree::new("root-comment-children");
    tree.page("page.rs").file(
        "layout.rs",
        "// The page renders at `@{children}` below.\n\
         pub fn layout(children: Html) -> Html {\n\
         \x20   html! {r##\"<html><body>@{Html::concat([children])}</body></html>\"##}\n\
         }\n",
    );
    assert_eq!(scan(tree.path()).refusals.len(), 1);
}

/// A page with no document of its own, in an app that has two: navigating to
/// it would swap its markup into whichever shell happened to be on screen.
#[test]
#[should_panic(expected = "every page needs one")]
fn a_page_outside_every_root_layout_is_refused() {
    let tree = Tree::new("root-orphan");
    tree.layout("(shop)/layout.rs")
        .page("(shop)/cart/page.rs")
        .layout("(admin)/layout.rs")
        .page("(admin)/users/page.rs")
        .page("stray/page.rs");

    walk_tree(&tree);
}

/// One root layout is the ordinary case, and a page outside it is a fragment
/// the author chose. Nothing to compare, so nothing to refuse.
#[test]
fn a_page_outside_the_only_root_layout_is_allowed() {
    let tree = Tree::new("root-single");
    tree.layout("(shop)/layout.rs")
        .page("(shop)/cart/page.rs")
        .page("stray/page.rs");

    let scanned = walk_tree(&tree);
    assert!(root_layout(scanned.entry("stray/page.rs"), scanned.entries()).is_none());
}

// ------------------------------------------------------- export spellings

/// rustfmt breaks a long signature across lines, and must never be what
/// turns an export off.
#[test]
fn an_export_broken_across_lines_is_still_read() {
    let tree = Tree::new("wrapped-exports");
    tree.file(
        "posts/[id]/page.rs",
        "pub fn metadata(\n) -> Metadata {\n    todo!()\n}\n\npub fn cache()\n-> PageCache {\n    todo!()\n}\n\npub async fn static_paths(\n) -> Vec<String> {\n    vec![]\n}\n\npub async fn page() -> Html { todo!() }",
    );
    let scanned = walk_tree(&tree);
    let page = scanned.entry("posts/[id]/page.rs");
    assert!(page.metadata);
    assert!(page.page_cache);
    assert!(page.static_paths);
}

/// A comment on the line above, or after the item before, is not part of the
/// signature.
#[test]
fn an_export_after_a_comment_or_an_attribute_is_read() {
    let tree = Tree::new("commented-exports");
    tree.file(
        "page.rs",
        "const TITLE: &str = \"Home\"; // shown in the tab\n#[allow(dead_code)]\npub fn metadata() -> Metadata { todo!() }\n/// How long the page is kept.\npub fn cache() -> PageCache { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    let scanned = walk_tree(&tree);
    assert!(scanned.entry("page.rs").metadata);
    assert!(scanned.entry("page.rs").page_cache);
}

#[test]
#[should_panic(expected = "Write it as `pub fn metadata() -> Metadata`")]
fn an_async_metadata_export_is_refused() {
    let tree = Tree::new("async-metadata");
    tree.file(
        "page.rs",
        "pub async fn metadata() -> Metadata { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    scan(tree.path());
}

#[test]
#[should_panic(expected = "declares `pub(crate) fn metadata() -> Metadata`")]
fn a_crate_visible_metadata_export_is_refused() {
    let tree = Tree::new("crate-metadata");
    tree.file(
        "layout.rs",
        "pub(crate) fn metadata() -> Metadata { todo!() }\npub fn layout(children: Html) -> Html { children }",
    );
    scan(tree.path());
}

#[test]
#[should_panic(expected = "Write it as `pub fn metadata() -> Metadata`")]
fn a_private_metadata_export_is_refused() {
    let tree = Tree::new("private-metadata");
    tree.file(
        "page.rs",
        "fn metadata() -> Metadata { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    scan(tree.path());
}

#[test]
#[should_panic(expected = "Write it as `pub fn cache() -> PageCache`")]
fn a_cache_export_with_another_return_spelling_is_refused() {
    let tree = Tree::new("cache-path");
    tree.file(
        "page.rs",
        "pub fn cache() -> cache::PageCache { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    scan(tree.path());
}

#[test]
#[should_panic(expected = "Write it as `pub async fn static_paths() -> Vec<String>`")]
fn a_static_paths_export_that_is_not_async_is_refused() {
    let tree = Tree::new("sync-static-paths");
    tree.file(
        "posts/[id]/page.rs",
        "pub fn static_paths() -> Vec<String> { vec![] }\npub async fn page() -> Html { todo!() }",
    );
    scan(tree.path());
}

/// A private helper that only shares the name is ordinary code, and so is a
/// method of the same name on a type the page declares.
#[test]
fn a_helper_that_shares_an_export_name_is_left_alone() {
    let tree = Tree::new("export-helpers");
    tree.file(
        "page.rs",
        "fn cache(key: &str) -> String { key.to_string() }\nfn metadata(row: &Row) -> String { todo!() }\nimpl Store {\n    pub fn cache(&self) -> u8 { 0 }\n    pub async fn metadata(&self) -> u8 { 0 }\n}\npub async fn page() -> Html { todo!() }",
    );
    let scanned = walk_tree(&tree);
    assert!(!scanned.entry("page.rs").metadata);
    assert!(!scanned.entry("page.rs").page_cache);
}

#[test]
#[should_panic(expected = "has no document head")]
fn metadata_on_an_api_route_is_refused() {
    let tree = Tree::new("route-metadata");
    tree.file(
        "api/route.rs",
        "pub fn metadata() -> Metadata { todo!() }\npub async fn get() {}",
    );
    scan(tree.path());
}

#[test]
#[should_panic(expected = "no `layout.rs` at the app root")]
fn not_found_metadata_without_a_root_layout_is_refused() {
    let tree = Tree::new("notfound-metadata");
    tree.page("page.rs").file(
        "not-found.rs",
        "pub fn metadata() -> Metadata { todo!() }\npub async fn not_found() -> Html { todo!() }",
    );
    scan(tree.path());
}

#[test]
fn not_found_metadata_under_a_root_layout_is_kept() {
    let tree = Tree::new("notfound-metadata-ok");
    tree.page("page.rs").layout("layout.rs").file(
        "not-found.rs",
        "pub fn metadata() -> Metadata { todo!() }\npub async fn not_found() -> Html { todo!() }",
    );
    assert!(walk_tree(&tree).entry("not-found.rs").metadata);
}

// ------------------------------------------------------- private handlers

/// The generated router calls a handler from another module, so a private
/// function named after a method is a helper, not a handler.
#[test]
fn a_private_function_named_after_a_method_is_not_a_handler() {
    let tree = Tree::new("private-method");
    tree.file(
        "api/route.rs",
        "fn get(id: u64) -> u64 { id }\npub async fn post() {}\npub(crate) async fn put() {}",
    );
    assert_eq!(
        walk_tree(&tree).entry("api/route.rs").methods,
        vec!["post", "put"]
    );
}

#[test]
fn a_handler_broken_across_lines_is_read() {
    let tree = Tree::new("wrapped-method");
    tree.file(
        "api/route.rs",
        "pub async fn get(\n    Path(id): Path<u64>,\n) -> String {\n    todo!()\n}",
    );
    assert_eq!(walk_tree(&tree).entry("api/route.rs").methods, vec!["get"]);
}

#[test]
#[should_panic(expected = "`fn get` is not `pub`")]
fn a_route_with_only_private_handlers_says_so() {
    let tree = Tree::new("only-private-method");
    tree.file("api/route.rs", "async fn get() {}");
    scan(tree.path());
}

// ------------------------------------------------- locale-only static paths

#[test]
#[should_panic(expected = "its only dynamic segment is the locale")]
fn a_locale_only_page_does_not_take_static_paths() {
    let tree = Tree::new("locale-static-paths");
    tree.file(
        "[locale]/about/page.rs",
        "pub async fn static_paths() -> Vec<String> { vec![] }\npub async fn page() -> Html { todo!() }",
    );
    check_static_paths(&scan(tree.path()).entries, true);
}

/// A second dynamic segment is the application's to enumerate, and without
/// localization `[locale]` is an ordinary parameter.
#[test]
fn static_paths_stay_where_the_build_calls_them() {
    let tree = Tree::new("locale-static-paths-ok");
    tree.file(
        "[locale]/products/[id]/page.rs",
        "pub async fn static_paths() -> Vec<String> { vec![] }\npub async fn page() -> Html { todo!() }",
    )
    .file(
        "[locale]/about/page.rs",
        "pub async fn page() -> Html { todo!() }",
    );
    check_static_paths(&scan(tree.path()).entries, true);

    let plain = Tree::new("unlocalized-static-paths");
    plain.file(
        "[locale]/about/page.rs",
        "pub async fn static_paths() -> Vec<String> { vec![] }\npub async fn page() -> Html { todo!() }",
    );
    check_static_paths(&scan(plain.path()).entries, false);
}

// ------------------------------------------------- duplicate loading regions

#[test]
#[should_panic(expected = "two `loading.rs` files cover the same path `/`")]
fn two_loading_regions_cannot_cover_one_path() {
    let tree = Tree::new("duplicate-loading");
    tree.page("page.rs")
        .loading("loading.rs")
        .loading("(marketing)/loading.rs");
    scan(tree.path());
}

#[test]
fn loading_regions_for_different_paths_are_kept() {
    let tree = Tree::new("distinct-loading");
    tree.page("page.rs")
        .loading("loading.rs")
        .loading("(marketing)/reports/loading.rs");
    assert_eq!(walk_tree(&tree).entries().len(), 3);
}

#[test]
#[should_panic(expected = "rahti[RAHTI_PAGE_FORM]: ")]
fn a_page_without_its_function_is_refused() {
    let tree = Tree::new("nopage");
    tree.file("page.rs", "pub async fn index() -> Html { todo!() }");
    scan(tree.path());
}

/// A file of another encoding is said to be one, not to lack its function.
#[test]
#[should_panic(expected = "page.rs:2 is not UTF-8 text")]
fn a_page_of_another_encoding_is_named() {
    let tree = Tree::new("latin1page");
    tree.file("page.rs", "");
    let mut source = b"// one\n// caf".to_vec();
    source.extend(b"\xe9\npub async fn page() -> Html { todo!() }");
    std::fs::write(tree.path().join("page.rs"), source).unwrap();
    scan(tree.path());
}

#[test]
#[should_panic(
    expected = "declares `async fn page() -> Html`, which the generated router cannot call: it is private"
)]
fn a_private_page_is_refused() {
    let tree = Tree::new("privatepage");
    tree.file("page.rs", "async fn page() -> Html { todo!() }");
    scan(tree.path());
}

#[test]
#[should_panic(expected = "the router awaits it, and it is not `async`")]
fn a_page_that_is_not_async_is_refused() {
    let tree = Tree::new("syncpage");
    tree.file("page.rs", "pub fn page() -> Html { todo!() }");
    scan(tree.path());
}

#[test]
#[should_panic(expected = "rahti[RAHTI_CONVENTION_FUNCTION]: ")]
fn an_async_layout_is_refused() {
    let tree = Tree::new("asynclayout");
    tree.page("page.rs").file(
        "layout.rs",
        "pub async fn layout(children: Html) -> Html { children }",
    );
    scan(tree.path());
}

#[test]
#[should_panic(expected = "run: cargo rahti explain RAHTI_CONVENTION_FUNCTION")]
fn a_not_found_page_that_is_not_async_is_refused() {
    let tree = Tree::new("syncnotfound");
    tree.page("page.rs")
        .file("not-found.rs", "pub fn not_found() -> Html { todo!() }");
    scan(tree.path());
}

/// A function brought in from another module is the compiler's to check.
#[test]
fn a_reexported_page_is_let_through() {
    let tree = Tree::new("reexported");
    tree.file("page.rs", "pub use crate::shared::page;");
    scan(tree.path());
}

// ------------------------------------------------------------ native trees

#[test]
fn native_trees_mount_under_reserved_prefix_without_colliding_with_app_routes() {
    let base = std::env::temp_dir().join(format!("rahti-build-native-tree-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let app = base.join("src/app");
    let native = base.join("src/native");
    fs::create_dir_all(app.join("android")).unwrap();
    fs::create_dir_all(native.join("android/orders")).unwrap();
    fs::create_dir_all(native.join("desktop")).unwrap();

    fs::write(
        app.join("layout.rs"),
        "pub fn layout(children: Html) -> Html { html! { <html><body>@{children}</body></html> } }",
    )
    .unwrap();
    fs::write(
        app.join("page.rs"),
        "pub async fn page() -> Html { todo!() }",
    )
    .unwrap();
    fs::write(
        app.join("android/page.rs"),
        "pub async fn page() -> Html { todo!() }",
    )
    .unwrap();
    fs::write(
        native.join("android/layout.rs"),
        "pub fn layout(children: Html) -> Html { html! { <html><body>@{children}</body></html> } }",
    )
    .unwrap();
    fs::write(
        native.join("android/page.rs"),
        "pub async fn page() -> Html { todo!() }",
    )
    .unwrap();
    fs::write(
        native.join("android/orders/page.rs"),
        "pub async fn page() -> Html { todo!() }",
    )
    .unwrap();
    fs::write(
        native.join("desktop/layout.rs"),
        "pub fn layout(children: Html) -> Html { html! { <html><body>@{children}</body></html> } }",
    )
    .unwrap();
    fs::write(
        native.join("desktop/page.rs"),
        "pub async fn page() -> Html { todo!() }",
    )
    .unwrap();

    let scanned = scan(&app);
    let web_android = scanned
        .entries
        .iter()
        .find(|e| e.file.ends_with("src/app/android/page.rs"))
        .expect("website /android page");
    assert_eq!(web_android.urls, vec!["/android"]);
    assert_eq!(web_android.native, None);

    let native_android = scanned
        .entries
        .iter()
        .find(|e| e.file.ends_with("src/native/android/page.rs"))
        .expect("native android home");
    assert_eq!(native_android.urls, vec!["/_native/android"]);
    assert_eq!(native_android.native.as_deref(), Some("android"));
    assert_ne!(web_android.module, native_android.module);

    let native_orders = scanned
        .entries
        .iter()
        .find(|e| e.file.ends_with("src/native/android/orders/page.rs"))
        .expect("native android orders");
    assert_eq!(native_orders.urls, vec!["/_native/android/orders"]);

    // `src/native/android/layout.rs` is automatically a root layout, and
    // native pages never inherit `src/app/layout.rs`.
    let chain = layout_chain(native_orders, &scanned.entries);
    assert_eq!(chain.len(), 1);
    assert!(chain[0].file.ends_with("src/native/android/layout.rs"));
    assert!(chain[0].root);

    let _ = fs::remove_dir_all(&base);
}

/// A native tree's top layout is a root with or without the marker. The
/// router names the constant only where there is one, so the first has no
/// unused constant and the second still compiles.
#[test]
fn a_native_root_layout_is_named_only_when_it_declares_itself() {
    let base =
        std::env::temp_dir().join(format!("rahti-build-native-marker-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let app = base.join("src/app");
    let native = base.join("src/native");
    fs::create_dir_all(&app).unwrap();
    let layout =
        "pub fn layout(children: Html) -> Html { html! { <html><body>@{children}</body></html> } }";
    for (target, marker) in [("android", ROOT_MARKER), ("desktop", "")] {
        let tree = native.join(target);
        fs::create_dir_all(&tree).unwrap();
        fs::write(tree.join("layout.rs"), format!("{marker}\n{layout}")).unwrap();
        fs::write(
            tree.join("page.rs"),
            "pub async fn page() -> Html { todo!() }",
        )
        .unwrap();
    }

    let entries = scan(&app).entries;
    let _ = fs::remove_dir_all(&base);
    let declares = |target: &str| {
        let layout = entries
            .iter()
            .find(|e| e.file.ends_with(&format!("{target}/layout.rs")))
            .expect("the layout");
        assert!(layout.root, "{target}");
        layout.declares_root
    };
    assert!(declares("android"));
    assert!(!declares("desktop"));
}

#[test]
#[should_panic(expected = "Put native screens under a target folder")]
fn a_convention_file_directly_under_native_is_refused() {
    let base =
        std::env::temp_dir().join(format!("rahti-build-native-stray-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let app = base.join("src/app");
    let native = base.join("src/native");
    fs::create_dir_all(&app).unwrap();
    fs::create_dir_all(&native).unwrap();
    fs::write(
        app.join("page.rs"),
        "pub async fn page() -> Html { todo!() }",
    )
    .unwrap();
    fs::write(
        native.join("page.rs"),
        "pub async fn page() -> Html { todo!() }",
    )
    .unwrap();

    let result = std::panic::catch_unwind(|| scan(&app));
    let _ = fs::remove_dir_all(&base);
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}

/// `#[rahti::rpc]` compiles like `#[rpc]`, so it is one: left out of the scan
/// it would have no route and answer 404. `auth` survives the path.
#[test]
fn an_attribute_written_by_its_path_is_found_with_its_auth() {
    let tree = Tree::new("attribute-paths");
    tree.file(
        "page.rs",
        "#[rahti::rpc]\npub async fn open_one() {}\n\
         #[crate::rahti::rpc(auth)]\npub async fn private_one() {}\n\
         #[::rahti::socket(auth)] pub async fn room(socket: Socket) {}\n\
         #[crate::rahti::socket]\npub async fn hall(socket: Socket) {}\n\
         #[other::rpc]\npub async fn not_ours() {}\n",
    );
    let file = tree.path().join("page.rs").to_string_lossy().into_owned();
    let found = |callables: Vec<Callable>| -> Vec<(String, bool)> {
        callables.into_iter().map(|c| (c.name, c.auth)).collect()
    };
    assert_eq!(
        found(rpc_callables(&file)),
        [("open_one".into(), false), ("private_one".into(), true)]
    );
    assert_eq!(
        found(socket_callables(&file)),
        [("room".into(), true), ("hall".into(), false)]
    );
}

#[test]
fn an_attribute_of_another_crate_is_not_ours() {
    let is = |source: &str, name: &str| {
        let function: syn::ItemFn = syn::parse_str(&format!("{source} fn f() {{}}")).unwrap();
        is_attribute(&function.attrs[0], name)
    };
    assert!(is("#[rpc(auth)]", "rpc"));
    assert!(is("#[rahti::job(attempts = 3)]", "job"));
    assert!(is("#[crate::rahti::component]", "component"));
    assert!(!is("#[other::rpc]", "rpc"));
    assert!(!is("#[rahti::rpc]", "socket"));
}
