//! Phase 3: make `src/components/` reachable without a mod file to maintain.
//!
//! Pages and layouts are wired up by their path — the router finds them. A
//! component is not routable, so it is reached by an ordinary `use`, and Rust
//! only sees a file that some `mod` declares. This walks the directory and
//! writes those declarations, so dropping `card.rs` into the tree is enough
//! to write `use crate::components::card::Card;` in a page.
//!
//! Unlike the app directory, the location is fixed: `src/lib.rs` says
//! `mod components;`, and that name is the crate path components are imported
//! through.

use std::fs;
use std::path::Path;

use crate::route::Kind;
use crate::scanner::{self, Entry};

pub const COMPONENTS_DIR: &str = "src/components";

#[cfg(test)]
#[path = "tests/components.rs"]
mod tests;

/// One `#[rpc]` written beside a component.
///
/// A component renders wherever it is called, so unlike a page's rpc this one
/// belongs to no URL. What it belongs to is the app: the dispatcher every page
/// falls through to, which is the only answer that matches where the client
/// actually calls from.
#[derive(Debug, Clone)]
pub struct Rpc {
    /// The name the browser calls, which is the function's own.
    pub name: String,
    /// Module path below `crate::components`: `forms::input`.
    pub module: String,
    /// The file it is written in, for messages and the manifest.
    pub file: String,
    /// Whether the generated shim refuses a caller without a session.
    pub auth: bool,
}

/// The generated module files, plus what the manifest and cargo need.
pub struct Scan {
    /// `(path, contents)` for one `mod.rs` per directory.
    pub modules: Vec<(String, String)>,
    /// Every component file found, crate-root-relative.
    pub files: Vec<String>,
    /// Every `#[component]` those files declare, in the order they are read.
    pub components: Vec<Component>,
    /// Every `#[rpc]` found in those files, in the order they are read.
    pub rpcs: Vec<Rpc>,
    /// Every `#[socket]` found in those files, in the order they are read.
    /// The same shape as an rpc — a name, a module, a file — because the
    /// same three facts are what the manifest and the collision check need.
    pub sockets: Vec<Rpc>,
    /// Directories and files cargo must watch — see `scanner::Scan::watched`
    /// for why a directory is not enough on its own.
    pub watched: Vec<String>,
}

pub fn scan(dir: &Path) -> Scan {
    let mut scan = Scan {
        modules: Vec::new(),
        files: Vec::new(),
        components: Vec::new(),
        rpcs: Vec::new(),
        sockets: Vec::new(),
        watched: vec![normalize(dir)],
    };

    // Created rather than reported missing: `mod components;` is unconditional
    // in `lib.rs`, so a project that has not written a component yet still
    // has to compile.
    if !dir.is_dir() {
        fs::create_dir_all(dir)
            .unwrap_or_else(|e| panic!("rahti: cannot create {}: {e}", dir.display()));
    }

    walk(dir, &mut Vec::new(), &mut scan);
    scan
}

/// Collect one directory into a `mod.rs`, then recurse.
///
/// `parents` is the module chain below the components root, so a file knows
/// the `crate::components::…` path generated code has to name it by.
fn walk(dir: &Path, parents: &mut Vec<String>, scan: &mut Scan) {
    let mut modules: Vec<String> = Vec::new();
    let mut children: Vec<std::path::PathBuf> = Vec::new();

    let entries =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("rahti: cannot read {}: {e}", dir.display()));

    for item in entries {
        let path = item.expect("rahti: unreadable directory entry").path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };

        // Editor droppings and `.git` are not modules.
        if name.starts_with('.') {
            continue;
        }

        if path.is_dir() {
            modules.push(check_module_name(name, &path));
            children.push(path);
        } else if name.ends_with(".rs") && name != "mod.rs" {
            let stem = &name[..name.len() - 3];
            modules.push(check_module_name(stem, &path));

            let file = normalize(&path);
            let module = module_path(parents, stem);
            for callable in scanner::rpc_callables(&file) {
                scan.rpcs.push(Rpc {
                    name: callable.name,
                    module: module.clone(),
                    file: file.clone(),
                    auth: callable.auth,
                });
            }
            for callable in scanner::socket_callables(&file) {
                scan.sockets.push(Rpc {
                    name: callable.name,
                    module: module.clone(),
                    file: file.clone(),
                    auth: callable.auth,
                });
            }
            scan.components.extend(declared(&file));
            scan.files.push(file.clone());
            scan.watched.push(file);
        }
    }

    // Deterministic output regardless of how the filesystem enumerates.
    modules.sort();
    for pair in modules.windows(2) {
        if pair[0] == pair[1] {
            let dup = &pair[0];
            panic!(
                "rahti: `{}` has both `{dup}.rs` and `{dup}/`, which would emit two `pub mod {dup};` items.\n  \
                 Keep either the file or the directory, not both.",
                normalize(dir)
            );
        }
    }
    children.sort();

    scan.modules
        .push((normalize(&dir.join("mod.rs")), mod_rs(dir, &modules)));

    for child in children {
        scan.watched.push(normalize(&child));
        let name = child
            .file_name()
            .and_then(|n| n.to_str())
            .expect("a directory that was named when it was collected")
            .to_string();
        parents.push(name);
        walk(&child, parents, scan);
        parents.pop();
    }
}

/// A `#[component]` as the manifest reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    /// The file it is declared in, crate-root-relative.
    pub file: String,
    /// The function: `DialogContent`.
    pub name: String,
    /// A client component is rendered in the browser from its definition;
    /// a server component renders inline, in Rust.
    pub client: bool,
}

impl Component {
    /// The tag it is written as: `x-dialog-content` for a client component,
    /// `DialogContent` for a server one.
    pub fn tag(&self) -> String {
        if self.client {
            rahti_js::template::component_tag(&self.name)
        } else {
            self.name.clone()
        }
    }

    /// The key its definition is sent under, and a runtime message names it
    /// by: `src/components/ui/dialog.rs#DialogContent`.
    pub fn key(&self) -> String {
        format!("{}#{}", self.file, self.name)
    }
}

/// Whether a `#[component]` function is a client component: its markup
/// holds a `<script>` or reads `pp.props`, as `#[component]` decides.
pub fn is_client(function: &syn::ItemFn) -> bool {
    use syn::visit::Visit;

    #[derive(Default)]
    struct Markup {
        client: bool,
    }
    impl<'ast> Visit<'ast> for Markup {
        fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
            let named_html = invocation
                .path
                .segments
                .last()
                .is_some_and(|segment| segment.ident == "html");
            if named_html
                && rahti_js::template::parse(invocation.tokens.clone())
                    .is_ok_and(|parsed| parsed.has_script || parsed.reads_props)
            {
                self.client = true;
            }
        }
    }

    let mut markup = Markup::default();
    markup.visit_block(&function.block);
    markup.client
}

/// Whether a function carries `#[component]`.
pub fn is_component(function: &syn::ItemFn) -> bool {
    function.attrs.iter().any(|attribute| {
        attribute
            .path()
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "component")
    })
}

/// Every `#[component]` a file declares, each with its kind.
pub fn declared(file: &str) -> Vec<Component> {
    use syn::visit::Visit;

    #[derive(Default)]
    struct Functions {
        found: Vec<(String, bool)>,
    }
    impl<'ast> Visit<'ast> for Functions {
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            if is_component(item) {
                self.found
                    .push((item.sig.ident.to_string(), is_client(item)));
            }
            syn::visit::visit_item_fn(self, item);
        }
    }

    let Ok(source) = fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(parsed) = syn::parse_file(source.trim_start_matches('\u{feff}')) else {
        return Vec::new();
    };
    let mut functions = Functions::default();
    functions.visit_file(&parsed);
    functions
        .found
        .into_iter()
        .map(|(name, client)| Component {
            file: file.to_string(),
            name,
            client,
        })
        .collect()
}

/// `crate::components::` plus this — `forms::input` for
/// `src/components/forms/input.rs`.
fn module_path(parents: &[String], stem: &str) -> String {
    let mut segments: Vec<&str> = parents.iter().map(String::as_str).collect();
    segments.push(stem);
    segments.join("::")
}

/// Hold the component rpcs against the ones the pages declare.
///
/// A component's rpc is reached by name from whatever page rendered it, so
/// the names are the app's rather than one file's: two components claiming
/// one name leaves nothing to pick between them, and a page claiming a name a
/// component already has would quietly win on that page and nowhere else.
/// Both are worth a build error over a confusing afternoon.
///
/// Each clash is returned as its message, which the build writes into the
/// generated router as a `compile_error!`: one error in the compiler's own
/// report, and a failed build that `cargo rahti restart` keeps the running
/// server through.
pub fn check_rpc_names(rpcs: &[Rpc], entries: &[Entry]) -> Vec<String> {
    let mut refusals = Vec::new();
    let mut seen: Vec<&Rpc> = Vec::new();
    for rpc in rpcs {
        if let Some(other) = seen.iter().find(|s| s.name == rpc.name) {
            refusals.push(format!(
                "rahti: two components declare an rpc named `{}`.\n  \
                 {}\n  {}\n  A component's rpcs are called by name from whatever \
                 page rendered it, so no two components may share one. Rename one \
                 of them.",
                rpc.name, other.file, rpc.file
            ));
            continue;
        }
        seen.push(rpc);
    }

    for entry in entries.iter().filter(|e| e.kind == Kind::Page) {
        for name in &entry.rpcs {
            if let Some(rpc) = rpcs.iter().find(|r| &r.name == name) {
                refusals.push(format!(
                    "rahti: `{name}` is declared both as a page rpc and as a \
                     component rpc.\n  \
                     {}\n  {}\n  The page would answer its own and the component's \
                     would be unreachable there. Rename one of them: a component rpc's \
                     name is the application's, while two pages may each declare one \
                     of the same name.",
                    entry.file, rpc.file
                ));
            }
        }
    }
    refusals
}

/// Hold every socket name against every other, wherever it was written.
///
/// Sockets connect to one endpoint and are dispatched by name alone, so the
/// namespace is flatter than the rpcs': a page's socket and a component's
/// live in the same one, and two pages cannot reuse a name the way two pages
/// reuse a page rpc. `all` is the app's full list — pages and components —
/// with the file each name came from.
///
/// Returned as messages, like [`check_rpc_names`].
pub fn check_socket_names(all: &[Rpc]) -> Vec<String> {
    let mut refusals = Vec::new();
    let mut seen: Vec<&Rpc> = Vec::new();
    for socket in all {
        if let Some(other) = seen.iter().find(|s| s.name == socket.name) {
            refusals.push(format!(
                "rahti: two sockets are named `{}`.\n  \
                 {}\n  {}\n  Every socket connects to one endpoint and is picked \
                 by name alone, so socket names are application-wide — page and \
                 component alike. Rename one of them.",
                socket.name, other.file, socket.file
            ));
            continue;
        }
        seen.push(socket);
    }
    refusals
}

fn mod_rs(dir: &Path, modules: &[String]) -> String {
    let mut out = String::new();
    out.push_str("// @generated by rahti-build — do not edit.\n");
    out.push_str(&format!(
        "// Regenerated on every build from {}/\n",
        normalize(dir)
    ));
    out.push_str("//\n");
    out.push_str("// Every `.rs` file here is declared as a module, so a component is in scope\n");
    out.push_str("// as `crate::components::<file>::<Component>` as soon as it is saved.\n");

    if modules.is_empty() {
        out.push_str(
            "\n// No components yet. Add `src/components/<name>.rs` with a `#[component]` fn.\n",
        );
        return out;
    }

    out.push('\n');
    for module in modules {
        out.push_str(&format!("pub mod {module};\n"));
    }
    out
}

/// Words rustc will not accept as a module name (all strict and reserved Rust keywords plus `_`).
const RESERVED: [&str; 53] = [
    "_", "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if",
    "impl", "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub",
    "ref", "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// A file name becomes a module name verbatim, so reject the ones that would
/// surface as a syntax error inside generated code instead.
fn check_module_name(name: &str, path: &Path) -> String {
    let valid = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');

    if !valid {
        panic!(
            "rahti: `{}` cannot be a module.\n  \
             Name component files in snake_case — letters, digits and `_` — so \
             `user_card.rs` holds `UserCard`.",
            normalize(path)
        );
    }
    // Legal, but rustc's `non_snake_case` would land on the `mod` line of the
    // generated `mod.rs`, a file the author cannot edit.
    if name.chars().any(|c| c.is_ascii_uppercase()) {
        panic!(
            "rahti: `{}` is not snake_case, and a component file's name is its module's.\n  \
             Rename it `{}.rs`; the component inside keeps its PascalCase name.",
            normalize(path),
            snake_case(name)
        );
    }
    if RESERVED.contains(&name) {
        panic!(
            "rahti: `{}` is named after a Rust keyword, so it cannot be a module.\n  \
             Rename it — `{name}_component.rs` would work.",
            normalize(path)
        );
    }
    name.to_string()
}

/// `NodeCard` as `node_card`, and `HTTPStatus` as `http_status`.
pub(crate) fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() && index > 0 {
            let before = chars[index - 1];
            let next_is_lower = chars.get(index + 1).is_some_and(|n| n.is_ascii_lowercase());
            let starts_word = before.is_ascii_lowercase()
                || before.is_ascii_digit()
                || (before.is_ascii_uppercase() && next_is_lower);
            if starts_word && before != '_' {
                out.push('_');
            }
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// Crate-root-relative path with forward slashes, so generated code and the
/// manifest read the same on every platform.
fn normalize(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
