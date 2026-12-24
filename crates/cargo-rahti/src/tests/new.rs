//! The scaffold: what it writes, and what it records having written.

use super::*;

/// A directory that removes itself, so a failed assertion does not leave a
/// project behind for the next run to trip over.
struct Tree(PathBuf);

impl Tree {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("cargo-rahti-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("a temporary directory");
        Tree(path)
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scaffold(tree: &Tree, tailwind: bool) -> Ledger {
    scaffold_with(tree, tailwind, None)
}

fn scaffold_with(tree: &Tree, tailwind: bool, db: Option<Backend>) -> Ledger {
    scaffold_full(tree, tailwind, db, false)
}

fn scaffold_full(tree: &Tree, tailwind: bool, db: Option<Backend>, ws: bool) -> Ledger {
    scaffold_features(tree, tailwind, db, ws, false)
}

fn scaffold_features(
    tree: &Tree,
    tailwind: bool,
    db: Option<Backend>,
    ws: bool,
    mcp: bool,
) -> Ledger {
    let options = Options {
        name: "demo".to_string(),
        tailwind,
        db,
        ws,
        mcp,
        a2a: false,
        local: None,
    };
    let mut ledger = Ledger::new();
    write_project(&tree.0, &options, &mut ledger).expect("a written project");
    write_config(&tree.0, tailwind, db, ws, mcp, options.a2a, &ledger).expect("a written config");
    ledger
}

// -------------------------------------------------------------------- names

/// The name becomes a cargo package and a directory, so what one of those
/// would refuse later is refused here, where the message can say why.
#[test]
fn a_usable_name_is_accepted() {
    assert!(check_name("my-app").is_ok());
    assert!(check_name("my_app").is_ok());
    assert!(check_name("app2").is_ok());
}

#[test]
fn an_unusable_name_is_refused() {
    assert!(check_name("").is_err());
    assert!(
        check_name("my app").is_err(),
        "a space is not a package name"
    );
    assert!(
        check_name("my/app").is_err(),
        "a separator would escape the directory"
    );
    assert!(
        check_name("2fast").is_err(),
        "cargo will not take a leading digit"
    );
}

// ------------------------------------------------------------------ options

/// A flag adds a feature. There is no flag that removes one, so the whole of
/// the command line is what to add.
#[test]
fn the_engine_flag_is_read() {
    assert!(Options::parse(&["app", "--tailwind"]).unwrap().tailwind);
}

/// Leaving the flag out is how you say no — and the only way, which is the
/// point. An interactive run still asks; nothing else does.
#[test]
fn no_flag_is_the_way_to_say_no() {
    let options = Options::parse(&["app"]).unwrap();
    assert!(!options.tailwind);
    assert!(options.db.is_none());
    assert!(!options.mcp);
}

#[test]
fn the_mcp_flag_is_read() {
    assert!(Options::parse(&["app", "--mcp"]).unwrap().mcp);
}

#[test]
fn a_missing_name_is_reported() {
    assert!(Options::parse(&["--tailwind"]).is_err());
}

#[test]
fn an_unknown_option_is_reported() {
    assert!(Options::parse(&["app", "--turbo"]).is_err());
}

#[test]
fn local_takes_the_path_after_it() {
    let options = Options::parse(&["app", "--local", "/checkout"]).unwrap();
    assert_eq!(options.local.as_deref(), Some("/checkout"));
    assert!(
        Options::parse(&["app", "--local"]).is_err(),
        "the path is not optional"
    );
}

// ------------------------------------------------------------------- ledger

/// Every hash recorded has to describe the bytes actually on disk, because a
/// later comparison has nothing else to go on.
#[test]
fn the_ledger_matches_what_was_written() {
    let tree = Tree::new("ledger");
    let ledger = scaffold(&tree, false);

    assert!(!ledger.is_empty());
    for (path, hash) in &ledger {
        let bytes = fs::read(tree.0.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert_eq!(
            &sha256::hex(&bytes),
            hash,
            "{path} does not match its ledger entry"
        );
    }
}

/// The build owns the compiled stylesheet from the first compile onward, so a
/// hash taken at scaffold time would be wrong before anyone could read it —
/// and an upgrade would take that for an edit the author made.
#[test]
fn a_file_the_build_owns_is_not_in_the_ledger() {
    let tree = Tree::new("untracked");
    let ledger = scaffold(&tree, true);

    assert!(!ledger.contains_key("public/css/styles.css"));
    assert!(
        tree.0.join("public/css/styles.css").is_file(),
        "it still has to exist for the first build to overwrite"
    );
}

/// What an application stores and serves has a folder, which Git keeps empty
/// and the development server does not reload a page for.
#[test]
fn a_project_has_a_folder_for_the_files_it_stores() {
    let tree = Tree::new("uploads");
    let ledger = scaffold(&tree, true);

    assert!(ledger.contains_key(UPLOADS_IGNORE));
    let rules: Vec<String> = tree
        .read(UPLOADS_IGNORE)
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(str::to_string)
        .collect();
    assert_eq!(rules, ["*", "!.gitignore"]);
}

#[test]
fn the_config_records_the_ledger_and_the_choice() {
    let tree = Tree::new("config");
    scaffold(&tree, false);

    let config = tree.read("rahti.config.json");
    assert!(config.contains("\"schema\": 1"), "{config}");
    assert!(config.contains("\"createdWith\""), "{config}");
    assert!(config.contains("\"engine\": \"plain\""), "{config}");
    assert!(
        config.contains("\"src/app/page.rs\""),
        "the ledger is written:\n{config}"
    );
}

// ---------------------------------------------------------------------- MCP

#[test]
fn mcp_is_absent_until_the_project_opts_in() {
    let tree = Tree::new("no-mcp");
    let ledger = scaffold(&tree, false);

    assert!(!ledger.contains_key(".mcp.json"));
    assert!(!tree.0.join(".mcp.json").exists());
    assert!(!tree.read("rahti.config.json").contains("\"mcp\""));
}

#[test]
fn an_mcp_project_gets_a_recorded_client_configuration() {
    let tree = Tree::new("mcp");
    let ledger = scaffold_features(&tree, false, None, false, true);

    assert!(ledger.contains_key(".mcp.json"));
    let client = tree.read(".mcp.json");
    assert!(client.contains("\"command\": \"rahti-mcp\""), "{client}");
    assert!(client.contains("\"--project\", \".\""), "{client}");
    assert!(tree.read("rahti.config.json").contains("\"mcp\": true"));
    assert!(
        tree.read("Cargo.toml").contains("features = [\"mcp\"]"),
        "the application dependency must compile the HTTP endpoint"
    );
    assert!(ledger.contains_key("public/llms.txt"));
    assert!(
        tree.read("public/llms.txt")
            .contains("/.well-known/mcp.json")
    );
    let env = tree.read(".env");
    assert!(env.contains("\nRAHTI_MCP_TOKEN="), "{env}");
    assert!(env.contains("# RAHTI_MCP_ALLOWED_ORIGINS="), "{env}");
    // The host the endpoint answers to is APP_URL's, stated once.
    assert!(!env.contains("ALLOWED_HOSTS"), "{env}");
    assert_eq!(env.matches("APP_URL=").count(), 1, "{env}");
}

#[test]
fn mcp_and_websockets_share_the_rahti_feature_list() {
    let manifest = t::cargo_toml("demo", "\"0.0.7\"", None, true, true, false);
    assert!(
        manifest.contains("features = [\"mcp\", \"ws\"]")
            || manifest.contains("features = [\"ws\", \"mcp\"]"),
        "{manifest}"
    );
}

// ------------------------------------------------------------------ engines

/// A project that chose plain CSS should carry no trace of the other choice —
/// that is the whole promise of the question being asked.
#[test]
fn a_plain_project_carries_nothing_of_tailwind() {
    let tree = Tree::new("plain");
    let ledger = scaffold(&tree, false);

    assert!(!ledger.contains_key("public/js/tailwind-merge.mjs"));
    assert!(!tree.0.join("public/js/tailwind-merge.mjs").exists());

    let main_js = tree.read("public/js/main.js");
    assert!(!main_js.contains("twMerge"), "{main_js}");
    // The application's own imports have a file of their own, which the
    // entry loads before it mounts.
    assert!(main_js.contains("import \"./app.js\";"), "{main_js}");
    assert!(
        main_js.find("./app.js").unwrap() < main_js.find("pp?.mount").unwrap(),
        "{main_js}"
    );
    assert!(ledger.contains_key("public/js/app.js"));
    let app_js = tree.read("public/js/app.js");
    assert!(
        app_js.lines().all(|line| line.starts_with("//")),
        "the starter imports nothing:\n{app_js}"
    );

    let globals = tree.read("src/app/globals.css");
    assert!(!globals.contains("tailwindcss"), "{globals}");

    let config = tree.read("rahti.config.json");
    assert!(
        !config.contains("\"download\""),
        "no compiler to fetch:\n{config}"
    );
}

#[test]
fn a_tailwind_project_carries_the_helper_and_the_directives() {
    let tree = Tree::new("tw");
    let ledger = scaffold(&tree, true);

    assert!(ledger.contains_key("public/js/tailwind-merge.mjs"));
    assert!(tree.read("public/js/main.js").contains("twMerge"));
    // A rule outside every layer beats every class: `bg-white` on `<body>`
    // would do nothing for a reader whose system is dark.
    let globals = tree.read("src/app/globals.css");
    assert!(globals.contains("@layer base {\n  body {"), "{globals}");
    assert!(!globals.contains("\nbody {"), "{globals}");
    assert!(
        tree.read("src/app/globals.css")
            .contains("@import \"tailwindcss\"")
    );
    assert!(
        tree.read("rahti.config.json")
            .contains("\"engine\": \"tailwind\"")
    );
}

/// The compiler a Tailwind project downloads on its first build is verified
/// against a pinned hash for every platform Tailwind publishes, not run on
/// trust with its hash printed afterwards.
#[test]
fn a_tailwind_project_pins_the_compiler_it_downloads() {
    let tree = Tree::new("tw-pinned");
    scaffold(&tree, true);
    let config: serde_json::Value =
        serde_json::from_str(&tree.read("rahti.config.json")).expect("valid JSON");
    let css = &config["css"];
    assert_eq!(css["version"], t::TAILWIND_VERSION);
    for (platform, hash) in t::TAILWIND_SHA256 {
        assert_eq!(css["sha256"][platform], hash, "{platform}");
        assert_eq!(hash.len(), 64);
    }

    let plain = Tree::new("plain-unpinned");
    scaffold(&plain, false);
    assert!(!plain.read("rahti.config.json").contains("sha256"));
}

/// The layout's single parent element is `<html>`, which is no place for a
/// `pp-component`: the client runtime would treat the whole document as a
/// component and re-render it, taking `<head>` and `<body>` with it — a blank
/// page from a freshly scaffolded project. `html!` handles that itself by
/// naming the `<template>` it injects around `@{children}`, so the scaffolded file
/// writes neither.
#[test]
fn the_layout_leaves_the_component_marker_to_the_macro() {
    let tree = Tree::new("layout");
    scaffold(&tree, true);

    let layout = tree.read("src/app/layout.rs");
    let markup: String = layout
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    assert!(
        !markup.contains("pp-component"),
        "the marker is injected, not written:\n{layout}"
    );
    assert!(
        markup.contains("@{children}"),
        "`@{{children}}` is where it goes:\n{layout}"
    );
}

#[test]
fn a_new_project_has_managed_metadata_and_leaves_the_head_to_the_runtime() {
    let tree = Tree::new("metadata-project");
    scaffold(&tree, true);
    let layout = tree.read("src/app/layout.rs");
    let client = tree.read("public/js/main.js");

    assert!(layout.contains("pub fn metadata() -> Metadata"), "{layout}");
    assert!(layout.contains(".title_template("), "{layout}");
    assert!(!layout.contains("<title>"), "{layout}");
    // The runtime follows the head on navigation; the client entry only
    // mounts it.
    assert!(!client.contains("rahti-metadata"), "{client}");
    assert!(client.contains("pp?.mount?.()"), "{client}");
}

/// Each starter stylesheet hides a component's markup until the runtime has
/// defined its tag, with either CSS engine.
#[test]
fn a_new_stylesheet_hides_undefined_components() {
    for tailwind in [true, false] {
        let tree = Tree::new(if tailwind {
            "defined-tailwind"
        } else {
            "defined-plain"
        });
        scaffold(&tree, tailwind);
        let globals = tree.read("src/app/globals.css");
        assert!(
            globals.contains(":not(:defined) {\n  visibility: hidden;\n}"),
            "{globals}"
        );
    }
}

/// The page and the browser's own colours turn dark together, with either CSS
/// engine: links, form fields and scrollbars are drawn for a light page until
/// a stylesheet names the scheme. The line is in the dark block and nowhere
/// else, so that an application which removes the block is light throughout.
#[test]
fn a_new_stylesheet_names_the_dark_scheme_where_it_turns_dark() {
    for tailwind in [true, false] {
        let tree = Tree::new(if tailwind {
            "scheme-tailwind"
        } else {
            "scheme-plain"
        });
        scaffold(&tree, tailwind);
        let globals = tree.read("src/app/globals.css");
        let (before, dark) = globals
            .split_once("@media (prefers-color-scheme: dark) {\n")
            .expect("the starter follows the system");
        let (dark, after) = dark.split_once("\n}\n").unwrap();
        assert!(dark.contains("    color-scheme: dark;\n"), "{globals}");
        assert!(dark.contains("--background: #0a0a0a;"), "{globals}");
        assert!(!before.contains("color-scheme:"), "{globals}");
        assert!(!after.contains("color-scheme:"), "{globals}");
    }
}

/// Both engines produce the same project but for the files that must differ.
#[test]
fn the_engines_differ_only_where_they_must() {
    let plain = Tree::new("same-plain");
    let tailwind = Tree::new("same-tw");
    let a = scaffold(&plain, false);
    let b = scaffold(&tailwind, true);

    let differ = [
        "src/app/globals.css",
        "src/app/page.rs",
        "src/app/error.rs",
        "src/app/not-found.rs",
        "public/js/main.js",
    ];
    for path in a.keys().filter(|p| b.contains_key(*p)) {
        let same = a[path] == b[path];
        if differ.contains(&path.as_str()) {
            assert!(!same, "{path} should differ between engines");
        } else {
            assert!(same, "{path} should be identical between engines");
        }
    }
}

// ----------------------------------------------------------------- database

#[test]
fn the_database_flag_is_read() {
    let db = |args: &[&str]| Options::parse(args).unwrap().db;

    assert_eq!(db(&["app", "--db", "postgres"]), Some(Backend::Postgres));
    assert_eq!(db(&["app", "--db", "mysql"]), Some(Backend::MySql));
    assert_eq!(db(&["app", "--db", "sqlite"]), Some(Backend::Sqlite));
}

/// The backend that needs no server running is the one worth having as the
/// short form.
#[test]
fn a_bare_db_flag_is_sqlite() {
    assert_eq!(
        Options::parse(&["app", "--db"]).unwrap().db,
        Some(Backend::Sqlite)
    );

    let both = Options::parse(&["app", "--db", "--tailwind"]).unwrap();
    assert_eq!(
        both.db,
        Some(Backend::Sqlite),
        "a flag after --db is a flag"
    );
    assert!(both.tailwind, "and it still counts as itself");
}

#[test]
fn a_misspelled_backend_is_refused() {
    assert!(Options::parse(&["app", "--db", "postgress"]).is_err());
}

/// A project with no database is a project with no database: no directories,
/// no dependency, no mention of it anywhere.
#[test]
fn a_project_without_a_database_carries_nothing_of_one() {
    let tree = Tree::new("no-db");
    let ledger = scaffold_with(&tree, true, None);

    for path in ledger.keys() {
        assert!(!path.starts_with("src/models"), "{path}");
        assert!(!path.starts_with("src/migrations"), "{path}");
        assert!(path != "src/db.rs", "{path}");
    }

    assert!(!tree.read("Cargo.toml").contains("sea-orm"));
    assert!(!tree.read("src/main.rs").contains("mod db;"));
    assert!(!tree.read("rahti.config.json").contains("\"db\""));

    // `.env` still exists, and it is not a database file: AUTH_SECRET lives
    // there whether or not the project has a database, and a `.env` that only
    // appeared once you chose SQLite would be a trap.
    let env = tree.read(".env");
    assert!(!env.contains("DATABASE_URL"), "{env}");
    assert!(env.contains("AUTH_SECRET="), "{env}");
    assert!(tree.read(".gitignore").contains("/.env"));
    assert!(tree.read(".gitignore").contains("/dist"));
}

#[test]
fn a_database_project_gets_the_files_that_wire_one_up() {
    let tree = Tree::new("with-db");
    scaffold_with(&tree, true, Some(Backend::Sqlite));

    // The database starts with no tables: the scaffold writes no entity and
    // no migration, so nothing has to be deleted before the first real one.
    assert!(!tree.0.join("src/models").exists());
    assert!(!tree.0.join("src/migrations").exists());
    // The connection, reached the only way a stateless handler can reach one.
    assert!(tree.read("src/db.rs").contains("OnceLock"));

    // Wired from `src/lib.rs`, not `src/main.rs`: startup is shared with the
    // optional native package, which has no `main` to call.
    let lib = tree.read("src/lib.rs");
    assert!(lib.contains("db::connect_if_configured()"), "{lib}");
    assert!(lib.contains("pub mod models;"), "{lib}");
    assert!(lib.contains("initialize_application"), "{lib}");

    // And the binary is the thin half that only knows an address.
    let main = tree.read("src/main.rs");
    assert!(main.contains("initialize_application()"), "{main}");
    assert!(main.contains("static_output()"), "{main}");
    assert!(main.contains("routes::static_routes().await"), "{main}");
    assert!(!main.contains("db::connect"), "{main}");
}

/// `src/lib.rs` must not call into a file the scaffold did not write.
///
/// The failure this catches happened: the template called
/// `auth::settings()`, and `cargo rahti new` does not write an `src/auth.rs`
/// — a project adds one when it wants private routes. Every scaffolded
/// project failed to compile, and nothing in the suite noticed, because no
/// test compiles a generated project.
#[test]
fn the_library_only_names_modules_it_declares() {
    for (label, db) in [("mods-none", None), ("mods-db", Some(Backend::Sqlite))] {
        let tree = Tree::new(label);
        scaffold_with(&tree, false, db);
        let lib = tree.read("src/lib.rs");

        // What it declares — and where a `#[path]` attribute says a module
        // actually lives, because `mod app_tests;` is `src/tests/mod.rs`.
        let mut declared: Vec<&str> = Vec::new();
        let mut redirected: std::collections::HashMap<&str, &str> =
            std::collections::HashMap::new();
        let mut pending_path: Option<&str> = None;
        for line in lib.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("#[path = \"") {
                pending_path = rest.strip_suffix("\"]");
                continue;
            }
            if line.starts_with("#[") {
                continue;
            }
            if let Some(name) = line
                .strip_prefix("pub mod ")
                .or_else(|| line.strip_prefix("mod "))
                .and_then(|rest| rest.strip_suffix(';'))
            {
                declared.push(name);
                if let Some(path) = pending_path.take() {
                    redirected.insert(name, path);
                }
            }
        }

        // What it calls. A path at the start of a statement is either a module
        // of this crate or a dependency, and the dependencies are known.
        const CRATES: &[&str] = &["rahti", "std", "axum", "tokio", "serde", "self", "crate"];

        for line in lib.lines() {
            let code = line.trim();
            if code.starts_with("//") || code.starts_with("///") {
                continue;
            }
            let Some((head, _)) = code.split_once("::") else {
                continue;
            };
            let ident: String = head
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();

            // A module path is lowercase; anything capitalised is a type or an
            // enum, and `StartupError::new` needs no `mod`.
            let lowercase = ident.starts_with(|c: char| c.is_ascii_lowercase());
            if ident.is_empty() || !lowercase || CRATES.contains(&ident.as_str()) {
                continue;
            }
            assert!(
                declared.contains(&ident.as_str()),
                "{label}: src/lib.rs calls `{ident}::…` and declares no `mod {ident};` — \
                 the generated project would not compile.\nline: {code}"
            );
        }

        // And every module it declares is a file somebody writes: the
        // scaffold, or `rahti-build` on the first cargo build.
        const GENERATED: &[&str] = &["components", "routes", "models", "migrations"];

        for module in declared {
            if GENERATED.contains(&module) {
                continue;
            }
            let candidates = match redirected.get(module) {
                // `#[path]` is relative to the file that carries it, and the
                // carrier is `src/lib.rs`.
                Some(path) => vec![tree.0.join("src").join(path)],
                None => vec![
                    tree.0.join(format!("src/{module}.rs")),
                    tree.0.join(format!("src/{module}/mod.rs")),
                ],
            };
            assert!(
                candidates.iter().any(|p| p.exists()),
                "{label}: src/lib.rs declares `mod {module};`, and neither the scaffold nor \
                 rahti-build writes it"
            );
        }
    }
}

/// The binary calls into the library by the name cargo gave it.
#[test]
fn the_binary_names_the_library_target() {
    let tree = Tree::new("lib-name");
    scaffold(&tree, false);

    // Cargo turns a hyphen in a package name into an underscore in the crate
    // name, and the manifest writes both out so neither is a guess.
    let manifest = tree.read("Cargo.toml");
    assert!(manifest.contains("[lib]"), "{manifest}");
    assert!(manifest.contains("path = \"src/lib.rs\""), "{manifest}");
    // Native packaging is opt-in, and this is what keeps it that way for a
    // project that never asks: a web build cannot resolve a Tauri dependency
    // it has excluded.
    assert!(manifest.contains("exclude = [\"native\"]"), "{manifest}");

    assert!(
        tree.read("src/main.rs").contains("initialize_application"),
        "the binary does not call into the library"
    );
}

/// The feature is the one thing about a backend that is not interchangeable,
/// so the manifest has to name the right one.
#[test]
fn the_manifest_names_the_backend_feature() {
    for (backend, feature) in [
        (Backend::Sqlite, "sqlx-sqlite"),
        (Backend::Postgres, "sqlx-postgres"),
        (Backend::MySql, "sqlx-mysql"),
    ] {
        let tree = Tree::new(&format!("feature-{feature}"));
        scaffold_with(&tree, true, Some(backend));

        let manifest = tree.read("Cargo.toml");
        assert!(manifest.contains(feature), "{backend:?}:\n{manifest}");
        assert!(manifest.contains("sea-orm-migration"), "{manifest}");
    }
}

/// The tests run on a SQLite file whatever the backend, so a project on a
/// database server gets SQLite's driver for test builds only, and a SQLite
/// project needs nothing more.
#[test]
fn a_server_backend_tests_on_sqlite_without_shipping_it() {
    for backend in [Backend::Postgres, Backend::MySql] {
        let tree = Tree::new(&format!("test-driver-{backend:?}"));
        scaffold_with(&tree, true, Some(backend));
        let manifest = tree.read("Cargo.toml");
        let (shipped, tests) = manifest
            .split_once("[dev-dependencies]")
            .expect("a dev-dependencies table");
        let tests = tests
            .split("[build-dependencies]")
            .next()
            .unwrap_or_default();
        assert!(!shipped.contains("sqlx-sqlite"), "{backend:?}:\n{manifest}");
        assert!(
            tests.contains("sea-orm = { version = \"2\", default-features = false, features = [\"sqlx-sqlite\"] }"),
            "{backend:?}:\n{manifest}"
        );
        assert!(
            tests.contains("sea-orm-migration = {"),
            "{backend:?}:\n{manifest}"
        );
    }
    let tree = Tree::new("test-driver-sqlite");
    scaffold_with(&tree, true, Some(Backend::Sqlite));
    let manifest = tree.read("Cargo.toml");
    assert_eq!(manifest.matches("sqlx-sqlite").count(), 2, "{manifest}");
}

/// The config records which backend, and deliberately not how to reach it.
#[test]
fn the_config_records_the_backend_and_not_the_credential() {
    let tree = Tree::new("db-config");
    scaffold_with(&tree, true, Some(Backend::Postgres));

    let config = tree.read("rahti.config.json");
    assert!(config.contains("\"backend\": \"postgres\""), "{config}");
    assert!(config.contains("\"models\": \"src/models\""), "{config}");
    assert!(
        !config.contains("DATABASE_URL") && !config.contains("password"),
        "a connection string is a credential and this file is committed:\n{config}"
    );
}

/// `.env` holds the credentials, so it is written once and never tracked —
/// tracking it would have `upgrade` compare a hash against somebody's
/// password, and would make it a file the scaffold believes it may rewrite.
#[test]
fn the_env_file_is_written_once_and_not_tracked() {
    let tree = Tree::new("db-env");
    let ledger = scaffold_with(&tree, true, Some(Backend::Sqlite));

    assert!(tree.read(".env").contains("DATABASE_URL="));
    assert!(
        !ledger.contains_key(".env"),
        "the credential is not the scaffold's"
    );
    assert!(tree.read(".gitignore").contains("/.env"));
}

// ------------------------------------------------------- generated secrets

/// The whole point of generating them: two projects made on one machine do not
/// share a signing key or a cookie name.
#[test]
fn two_projects_get_different_secrets() {
    let one = Tree::new("secret-one");
    let other = Tree::new("secret-two");
    scaffold_with(&one, true, Some(Backend::Sqlite));
    scaffold_with(&other, true, Some(Backend::Sqlite));

    let value = |tree: &Tree, key: &str| {
        tree.read(".env")
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
            .map(|v| v.trim_matches('"').to_string())
            .unwrap_or_else(|| panic!("{key} is not in .env"))
    };

    assert_ne!(value(&one, "AUTH_SECRET"), value(&other, "AUTH_SECRET"));
    assert_ne!(
        value(&one, "AUTH_COOKIE_NAME"),
        value(&other, "AUTH_COOKIE_NAME")
    );
}

/// The real key goes in the ignored file, and it is a key — not one of the
/// words `rahti::auth` refuses to start a release build on.
#[test]
fn the_env_file_carries_a_real_key() {
    let tree = Tree::new("secret-real");
    scaffold_with(&tree, true, Some(Backend::Sqlite));

    let secret = tree
        .read(".env")
        .lines()
        .find_map(|line| line.strip_prefix("AUTH_SECRET="))
        .expect("a secret")
        .trim_matches('"')
        .to_string();

    assert!(secret.len() >= 32, "a real key: {secret}");
    for placeholder in ["change-me", "changeme", "secret", "replace-me"] {
        assert_ne!(secret.to_lowercase(), placeholder, "{secret}");
    }
}

/// The cookie name is not a credential — it is the project's identity under a
/// shared parent domain — so it is generated rather than fixed, and has to be
/// a name a `Cookie` header can carry unquoted.
#[test]
fn the_cookie_name_is_a_legal_token() {
    let tree = Tree::new("cookie-name");
    scaffold_with(&tree, true, Some(Backend::Sqlite));

    let name = tree
        .read(".env")
        .lines()
        .find_map(|line| line.strip_prefix("AUTH_COOKIE_NAME="))
        .map(|v| v.trim_matches('"').to_string())
        .expect("a cookie name");

    // Hex, and long enough not to collide.
    assert_eq!(name.len(), 16, "{name}");
    assert!(name.chars().all(|c| c.is_ascii_hexdigit()), "{name}");
}

/// All three, under the names `rahti::auth` reads.
#[test]
fn the_env_file_names_the_three_auth_variables() {
    let tree = Tree::new("auth-vars");
    scaffold_with(&tree, true, None);
    let env = tree.read(".env");

    for key in ["AUTH_SECRET", "AUTH_COOKIE_NAME", "SESSION_LIFETIME_HOURS"] {
        assert!(env.contains(&format!("{key}=")), "{key} missing:\n{env}");
    }
}

#[test]
fn the_env_file_makes_the_application_timezone_explicit() {
    let tree = Tree::new("app-timezone");
    scaffold_with(&tree, true, None);
    let env = tree.read(".env");

    assert!(env.contains("APP_TIMEZONE=\"UTC\""), "{env}");
}

#[test]
fn the_env_file_lists_every_optional_application_override() {
    let tree = Tree::new("optional-env-vars");
    scaffold_with(&tree, true, None);
    let env = tree.read(".env");

    for key in [
        "APP_URL",
        "HOST",
        "PORT",
        "RAHTI_PUBLIC_DIR",
        "RAHTI_MAX_JSON",
        "RAHTI_MAX_SOCKET",
        "RAHTI_MAX_UPLOAD",
        "RAHTI_MAX_FILE",
        "RAHTI_MAX_FILE_COUNT",
        "RAHTI_SPILL_THRESHOLD",
        "RAHTI_SPILL_DIR",
        "RAHTI_DEV",
    ] {
        assert!(env.contains(&format!("# {key}=")), "{key} missing:\n{env}");
    }
}

/// `RAHTI_TAILWIND` is read by the build script from the process
/// environment. Nothing reads it from `.env`, so the file does not offer it.
#[test]
fn the_env_file_offers_only_what_dot_env_can_set() {
    let tree = Tree::new("env-build-vars");
    scaffold_with(&tree, true, None);
    let env = tree.read(".env");

    assert!(!env.contains("RAHTI_TAILWIND"), "{env}");
}

/// The comment says what the framework default is and what this file sets.
#[test]
fn the_env_file_says_which_session_lifetime_is_the_default() {
    let tree = Tree::new("env-lifetime");
    scaffold_with(&tree, true, None);
    let env = tree.read(".env").replace('\r', "");

    assert!(
        env.contains(
            "the framework default\n# is 1; this project sets 8.\nSESSION_LIFETIME_HOURS=\"8\""
        ),
        "{env}"
    );
}

/// Adding a database changes the files it has to change and no others.
#[test]
fn a_database_changes_only_what_it_must() {
    let without = Tree::new("diff-none");
    let with = Tree::new("diff-db");
    let a = scaffold_with(&without, true, None);
    let b = scaffold_with(&with, true, Some(Backend::Sqlite));

    assert!(
        with.read("README.md")
            .contains("`DATABASE_URL` in `.env` names the database")
    );

    // The guide is one of them: a database project's `AGENTS.md` carries the
    // database rules and the `database.md` table row. The README describes
    // the database setup.
    //
    // `src/lib.rs` rather than `src/main.rs`, because that is where startup
    // is: the binary only knows an address, and an address does not change
    // when a database appears.
    //
    // The test suite differs too: a database project's `setup()` connects a
    // real SQLite file and runs the migrations, and the suite gains the
    // entity round-trip test.
    let differ = [
        "Cargo.toml",
        "src/lib.rs",
        "src/tests/mod.rs",
        "src/tests/support.rs",
        ".gitignore",
        "README.md",
        "AGENTS.md",
        "docs/conventions/rules.md",
    ];
    for path in a.keys().filter(|p| b.contains_key(*p)) {
        let same = a[path] == b[path];
        if differ.contains(&path.as_str()) {
            assert!(!same, "{path} should differ once there is a database");
        } else {
            assert!(same, "{path} should be identical either way");
        }
    }
}

// ------------------------------------------------------------------ testing

/// Every project is born with a passing suite: the harness, the first tests,
/// the module wiring that includes them, and the dev-dependencies that drive
/// the router in-process. A scaffold with no tests teaches that tests are
/// someone else's problem.
#[test]
fn every_project_starts_with_a_test_suite() {
    let tree = Tree::new("suite");
    let ledger = scaffold(&tree, false);

    for path in [
        "src/tests/mod.rs",
        "src/tests/support.rs",
        "src/tests/pages.rs",
        "src/tests/rpc.rs",
        "src/tests/browser.rs",
    ] {
        assert!(ledger.contains_key(path), "{path} is not scaffold-owned");
    }

    let collector = tree.read("src/tests/mod.rs");
    assert!(collector.contains("mod support;"), "{collector}");
    assert!(collector.contains("mod pages;"), "{collector}");
    assert!(collector.contains("mod rpc;"), "{collector}");

    let support = tree.read("src/tests/support.rs");
    assert!(
        support.contains("rahti::testing::Client"),
        "a browser that keeps cookies and the CSRF token: {support}"
    );
    assert!(
        support.contains("rahti::auth::configure"),
        "the setup hook names where the policy goes: {support}"
    );

    assert!(
        tree.read("src/tests/pages.rs")
            .contains("the_home_page_renders")
    );
    assert!(
        tree.read("src/tests/rpc.rs")
            .contains("the_hello_rpc_answers")
    );

    // What only a browser shows has a test from the start too. It is about
    // nothing the starter page says, so it still holds in a project whose
    // pages are its own — which is where `upgrade` adds it.
    assert!(collector.contains("mod browser;"), "{collector}");
    assert!(
        support.contains("pub(super) async fn open(url: &str) -> Option<rahti::browser::Browser>"),
        "{support}"
    );
    assert!(
        support.ends_with(
            "    Some(browser)
}
"
        ),
        "{support}"
    );
    let browser = tree.read("src/tests/browser.rs");
    assert!(
        browser.contains("async fn the_home_page_runs_in_a_browser()"),
        "{browser}"
    );
    assert!(
        browser.contains("browser.expect_no_errors().await.unwrap()"),
        "{browser}"
    );
    for starter in ["#greeting", "Hello from Rust", "\"button\""] {
        assert!(
            !browser.contains(starter),
            "{starter} is the starter page's"
        );
    }
    let manifest = tree.read("Cargo.toml");
    let dev = manifest
        .split("[dev-dependencies]")
        .nth(1)
        .and_then(|rest| rest.split("[build-dependencies]").next())
        .expect("a dev-dependencies table");
    assert!(
        dev.contains("rahti = ") && dev.contains("features = [\"browser-test\"]"),
        "the browser driver is a test-only feature: {dev}"
    );

    let lib = tree.read("src/lib.rs");
    assert!(lib.contains("#[path = \"tests/mod.rs\"]"), "{lib}");
    assert!(lib.contains("mod app_tests;"), "{lib}");

    let manifest = tree.read("Cargo.toml");
    assert!(manifest.contains("[dev-dependencies]"), "{manifest}");
    // `rahti::testing` drives the router, so the suite needs no HTTP crate.
    assert!(!manifest.contains("http-body-util"), "{manifest}");
    assert!(!manifest.contains("tower = "), "{manifest}");
}

/// The suite follows the database: a project that chose one tests against a
/// real SQLite file with its migrations run, and one that did not carries no
/// trace of a database in its tests.
#[test]
fn the_suite_tests_against_the_database_only_when_there_is_one() {
    let with = Tree::new("suite-db");
    scaffold_with(&with, false, Some(Backend::Sqlite));
    let support = with.read("src/tests/support.rs");
    assert!(support.contains("crate::db::connect_to"), "{support}");
    assert!(support.contains("crate::db::migrate"), "{support}");
    assert!(
        support.contains("mode=rwc"),
        "a file, not :memory:: {support}"
    );
    assert!(with.read("src/tests/mod.rs").contains("mod database;"));
    assert!(
        with.read("src/tests/database.rs")
            .contains("the_database_connects_and_migrates")
    );

    let without = Tree::new("suite-no-db");
    scaffold_with(&without, false, None);
    let support = without.read("src/tests/support.rs");
    assert!(!support.contains("crate::db"), "{support}");
    assert!(!support.contains("crate::models"), "{support}");
    assert!(!without.read("src/tests/mod.rs").contains("mod database;"));
    assert!(!without.0.join("src/tests/database.rs").exists());
}

// ------------------------------------------------------------ documentation

#[test]
fn shipped_pulsepoint_assets_match_the_embedded_assets() {
    let tree = Tree::new("pulsepoint-assets");
    scaffold(&tree, false);
    let application = tree.0.join("public/js");
    assert_eq!(
        fs::read(application.join("pp-reactive-v2.min.js")).unwrap(),
        t::PP_RUNTIME,
        "the generated application must ship the embedded PulsePoint bundle"
    );
    assert_eq!(
        fs::read(application.join("pp.d.ts")).unwrap(),
        t::PP_TYPES.as_bytes(),
        "the generated application must ship the embedded PulsePoint declarations"
    );
}

/// Rahti is not in anyone's training data, so a project that leaves the
/// scaffold without its documentation gives the next coding agent nothing to
/// read. The guide and the convention documents are scaffold files like any
/// other: written, ledgered, and refreshed by `upgrade` until edited.
#[test]
fn every_project_carries_its_own_documentation() {
    let tree = Tree::new("docs");
    let ledger = scaffold(&tree, false);

    assert!(ledger.contains_key("README.md"));
    let readme = tree.read("README.md");
    assert!(readme.starts_with("# demo\n"));
    assert!(readme.contains("cargo run"));
    assert!(readme.contains("cargo test"));
    assert!(!readme.contains("docs/conventions/database.md"));
    assert!(ledger.contains_key("AGENTS.md"));
    let guide = tree.read("AGENTS.md");
    assert!(guide.contains("## Application design recommendations (optional)"));
    assert!(guide.contains("docs/conventions/application-design.md"));
    assert!(ledger.contains_key("docs/conventions/application-design.md"));
    assert!(ledger.contains_key("CLAUDE.md"));
    assert_eq!(tree.read("CLAUDE.md"), "@AGENTS.md\n");

    for (doc, _) in t::CORE_DOCS {
        let path = format!("docs/conventions/{doc}");
        assert!(ledger.contains_key(&path), "{path} is not in the ledger");
        assert!(tree.0.join(&path).is_file(), "{path} was not written");
    }
}

#[test]
fn the_home_page_passes_the_script_check_before_the_first_rust_build() {
    let tree = Tree::new("starter-script");
    scaffold(&tree, false);
    if rahti_build::script_check::find_tsc(&tree.0).is_none() {
        return;
    }

    let report = rahti_build::script_check::run(&tree.0);
    assert_eq!(report["templateScripts"], 1, "{report}");
    assert_eq!(report["status"], "passed", "{report}");
}

#[test]
fn route_hooks_are_checked_at_their_rust_source_before_a_build() {
    let tree = Tree::new("route-hooks");
    scaffold(&tree, false);
    if rahti_build::script_check::find_tsc(&tree.0).is_none() {
        return;
    }
    let file = "src/app/teams/[team]/[[...parts]]/page.rs";
    let path = tree.0.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r###"pub async fn page() -> Html {
    html! {
        <main><script>r##"
            const params = pp.params();
            const query = pp.searchParams();
            params.team.toUpperCase();
            params.parts?.join("/");
            query.getAll("tag").join(",");
            params.teem;
            params.team = "x";
            params.parts.join("/");
            params.parts?.push("bad");
            query.set("a", "b");
            query.get("q").trim();
            pp.params("id");
            pp.searchParams(1);
        "##</script></main>
    }
}"###,
    )
    .unwrap();
    let report = rahti_build::script_check::run(&tree.0);
    let errors = report["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 8, "{report}");
    for line in 9..=16 {
        assert!(
            errors
                .iter()
                .any(|error| error["file"] == file && error["line"] == line),
            "{report}"
        );
    }
}

/// The guide must only ever name documents the project actually has: a table
/// row pointing at a file the scaffold did not write sends the reader
/// searching for something their checkout does not contain.
#[test]
fn the_guide_names_only_documents_the_project_has() {
    let bare = Tree::new("guide-bare");
    scaffold(&bare, false);

    for file in ["AGENTS.md", "docs/conventions/rules.md"] {
        let guide = bare.read(file);
        assert!(!guide.contains("database.md"), "{guide}");
        assert!(!guide.contains("websockets.md"), "{guide}");
    }
    assert!(!bare.0.join("docs/conventions/database.md").exists());
    assert!(!bare.0.join("docs/conventions/websockets.md").exists());

    let full = Tree::new("guide-full");
    let ledger = scaffold_full(&full, false, Some(Backend::Sqlite), true);

    let guide = full.read("AGENTS.md");
    assert!(guide.contains("`database.md`"), "{guide}");
    assert!(guide.contains("`websockets.md`"), "{guide}");
    let rules = full.read("docs/conventions/rules.md");
    assert!(rules.contains("docs/conventions/database.md"), "{rules}");
    assert!(rules.contains("docs/conventions/websockets.md"), "{rules}");

    // Every document either file names is one the project has.
    for text in [&guide, &rules] {
        for word in text.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '.')) {
            if let Some(stem) = word.strip_suffix(".md")
                && !stem.is_empty()
                && !["AGENTS", "README", "CLAUDE"].contains(&stem)
            {
                assert!(
                    ledger.contains_key(&format!("docs/conventions/{word}")),
                    "{word} is named and not written"
                );
            }
        }
    }
    assert!(ledger.contains_key("docs/conventions/database.md"));
    assert!(ledger.contains_key("docs/conventions/websockets.md"));
}

/// An agent working on a packaged project reads a tool's report rather than
/// scraping a terminal, so the guide has to name where those reports are.
#[test]
fn the_rules_teach_the_native_agent_surface() {
    let guide = t::rules_md("example", false, false, false);
    for surface in [
        "cargo rahti native doctor --json",
        "cargo rahti native icon <image>",
        "cargo rahti native build --target android --debug --device <serial>",
        "cargo rahti native dev --target android --detach",
        "cargo rahti native screenshot",
        "cargo rahti native open <path>",
        "cargo rahti native logs",
        "cargo rahti native status --json",
        "native/.rahti/build.json",
        "not a web page",
        "public/css/android.css",
        "Make it feel native",
        "/_native/android",
        "src/native/android/",
    ] {
        assert!(guide.contains(surface), "{surface} is missing:\n{guide}");
    }
}

/// The copies under `assets/docs/` exist because a published crate cannot
/// read a file outside its own directory. This holds each one byte-identical
/// to its canonical original in `docs/conventions/`, the same promise the
/// client runtime keeps between its two copies.
#[test]
fn shipped_docs_match_the_canonical_conventions() {
    let canonical = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/conventions");

    let mut shipped: Vec<(&str, &str)> = t::CORE_DOCS.to_vec();
    shipped.push(("database.md", t::DOC_DATABASE));
    shipped.push(("websockets.md", t::DOC_WEBSOCKETS));
    shipped.push(("a2a.md", t::DOC_A2A));

    for (doc, embedded) in shipped {
        let original = fs::read_to_string(canonical.join(doc))
            .unwrap_or_else(|e| panic!("docs/conventions/{doc}: {e}"));
        assert_eq!(
            original.replace("\r\n", "\n"),
            embedded.replace("\r\n", "\n"),
            "assets/docs/{doc} has drifted from docs/conventions/{doc} — \
             copy the canonical file over it"
        );
    }
}

// --------------------------------------------------------------- websockets

#[test]
fn ws_is_off_unless_asked_for() {
    assert!(!Options::parse(&["app"]).unwrap().ws);
    assert!(Options::parse(&["app", "--ws"]).unwrap().ws);
}

/// The feature has to land inside the dependency table whichever form the
/// dependency takes — a published version, or a `--local` path.
#[test]
fn ws_puts_the_feature_on_the_rahti_dependency() {
    let with = t::cargo_toml("demo", "\"0.0.7\"", None, true, false, false);
    assert!(
        with.contains("rahti = { version = \"0.0.7\", features = [\"ws\"] }"),
        "{with}"
    );

    let local = t::cargo_toml(
        "demo",
        "{ path = \"/checkout/crates/rahti\" }",
        None,
        true,
        false,
        false,
    );
    assert!(
        local.contains("rahti = { path = \"/checkout/crates/rahti\", features = [\"ws\"] }"),
        "{local}"
    );
    // The build dependency has no `ws` feature to name.
    assert!(
        local.contains("rahti-build = { path = \"/checkout/crates/rahti-build\" }"),
        "{local}"
    );

    let without = t::cargo_toml("demo", "\"0.0.7\"", None, false, false, false);
    assert!(without.contains("rahti = \"0.0.7\""), "{without}");
    assert!(!without.contains("\"ws\""), "{without}");
}

/// `upgrade` reads the key back to regenerate the same project, so the
/// choice has to be in the config.
#[test]
fn ws_is_recorded_in_the_config() {
    let tree = Tree::new("ws-config");
    scaffold_full(&tree, false, None, true);
    let config = fs::read_to_string(tree.0.join("rahti.config.json")).expect("a config");
    assert!(config.contains("\"ws\": true"), "{config}");

    let tree = Tree::new("ws-config-off");
    scaffold_full(&tree, false, None, false);
    let config = fs::read_to_string(tree.0.join("rahti.config.json")).expect("a config");
    assert!(!config.contains("\"ws\""), "{config}");
}

/// A server is across a network: its pool keeps connections open and does not
/// spend a trip on each query to ask whether one works.
#[test]
fn a_database_server_gets_a_pool_for_a_network() {
    for (backend, driver) in [(Backend::Postgres, "postgres"), (Backend::MySql, "mysql")] {
        let db = t::db_rs(backend);
        for part in [
            "options.min_connections(4);",
            &format!("options.map_sqlx_{driver}_pool_opts(|pool| {{"),
            "pool.test_before_acquire(false)",
            "simulated_trip().await;",
        ] {
            assert!(db.contains(part), "{backend:?}: {part}");
        }
        assert!(!db.contains("{pool}") && !db.contains("{DRIVER}"), "{db}");
    }
    let sqlite = t::db_rs(Backend::Sqlite);
    assert!(sqlite.contains("options.min_connections(1);"));
    assert!(!sqlite.contains("test_before_acquire"), "{sqlite}");
}

/// The connection is installed by `initialize_application`, and the text a
/// developer reads when it is missing says so.
#[test]
fn the_database_template_names_where_it_is_connected() {
    let db = t::db_rs(Backend::Sqlite);
    assert!(
        db.contains("`initialize_application` in src/lib.rs"),
        "{db}"
    );
    assert!(db.contains("not called by `connect_if_configured`"), "{db}");
    assert!(!db.contains("`main`"), "{db}");
    // SQLite opens in write-ahead logging, and only SQLite: the template
    // serves every backend.
    assert!(
        db.contains("if connection.get_database_backend() == sea_orm::DbBackend::Sqlite"),
        "{db}"
    );
    assert!(
        db.contains(r#".execute_unprepared("PRAGMA journal_mode=WAL")"#),
        "{db}"
    );
}

#[test]
fn a2a_and_mcp_are_independent_scaffold_choices() {
    let bare = Options::parse(&["demo"]).unwrap();
    assert!(!bare.a2a);
    assert!(!bare.mcp);
    let a2a = Options::parse(&["demo", "--a2a"]).unwrap();
    assert!(a2a.a2a);
    assert!(!a2a.mcp);
    let both = Options::parse(&["demo", "--a2a", "--mcp"]).unwrap();
    assert!(both.a2a && both.mcp);

    let tree = Tree::new("a2a");
    let mut ledger = Ledger::new();
    write_project(&tree.0, &a2a, &mut ledger).unwrap();
    write_config(&tree.0, false, None, false, false, true, &ledger).unwrap();
    assert!(ledger.contains_key("src/a2a_agent.rs"));
    assert!(ledger.contains_key("docs/conventions/a2a.md"));
    assert!(!ledger.contains_key(".mcp.json"));
    assert!(tree.read("Cargo.toml").contains("features = [\"a2a\"]"));
    let config: serde_json::Value = serde_json::from_str(&tree.read("rahti.config.json")).unwrap();
    assert_eq!(config["a2a"], true);
    assert!(config.get("mcp").is_none());

    assert!(!ledger.contains_key(".env"));
    let env = tree.read(".env");
    let token = env
        .lines()
        .find_map(|line| line.strip_prefix("RAHTI_A2A_TOKEN="))
        .expect("the generated A2A bearer token")
        .trim_matches('"');
    assert_eq!(token.len(), 64);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    // The origin the card advertises is the application's, stated once.
    assert!(!env.contains("RAHTI_A2A_ORIGIN"), "{env}");
    assert_eq!(env.matches("# APP_URL=").count(), 1, "{env}");
    assert!(env.contains("# RAHTI_A2A_CALLERS="));

    // The guide names the A2A document and file only in a project that has
    // them.
    let guide = tree.read("AGENTS.md");
    assert!(guide.contains("`a2a.md`"));
    assert!(guide.contains("src/a2a_agent.rs"));
    assert!(
        tree.read("docs/conventions/rules.md")
            .contains("docs/conventions/a2a.md")
    );
    assert!(!t::agents_md("example", false, false, false).contains("a2a"));
    assert!(!t::rules_md("example", false, false, false).contains("a2a"));

    let disabled = Tree::new("a2a-disabled");
    scaffold(&disabled, false);
    assert!(!disabled.read(".env").contains("RAHTI_A2A_TOKEN="));
}

/// Every Rust file the scaffold writes is already what `cargo fmt` would
/// write, so the first `cargo fmt --check` in a new project passes and the
/// first `cargo fmt` changes nothing the author did not touch.
#[test]
fn every_scaffolded_template_is_formatted() {
    // `cargo rahti check` fails a project whose markup `cargo rahti fmt`
    // would change, so a new project has to start formatted.
    for (label, tailwind) in [("fmt-plain", false), ("fmt-tailwind", true)] {
        let tree = Tree::new(label);
        scaffold_features(&tree, tailwind, Some(Backend::Sqlite), true, true);
        let mut files = Vec::new();
        rust_files(&tree.0.join("src"), &mut files);
        assert!(!files.is_empty());
        for file in files {
            let source = fs::read_to_string(&file).expect("a scaffolded file");
            let formatted = crate::fmt::format_source(&source)
                .unwrap_or_else(|error| panic!("{}: {error}", file.display()));
            assert!(
                formatted == source,
                "{} is not `cargo rahti fmt` clean. Formatted, it is:
{formatted}",
                file.display()
            );
        }
    }
}

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_scaffolded_rust_file_is_rustfmt_clean() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    if Command::new("rustfmt").arg("--version").output().is_err() {
        return;
    }
    let mut unformatted = Vec::new();
    for (tailwind, db, ws, mcp, a2a) in [
        (false, None, false, false, false),
        (true, Some(Backend::Sqlite), true, true, true),
        (false, Some(Backend::Postgres), false, false, false),
    ] {
        for (path, contents) in project_files("demo", tailwind, db, ws, mcp, a2a, None) {
            if !path.ends_with(".rs") {
                continue;
            }
            let mut child = Command::new("rustfmt")
                .args(["--edition", "2024", "--emit", "stdout"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("rustfmt starts");
            child
                .stdin
                .take()
                .expect("rustfmt's stdin")
                .write_all(&contents)
                .expect("the file reaches rustfmt");
            let output = child.wait_with_output().expect("rustfmt finishes");
            assert!(
                output.status.success(),
                "{path} does not parse: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let formatted = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
            let written = String::from_utf8_lossy(&contents).replace("\r\n", "\n");
            if formatted != written {
                unformatted.push(format!(
                    "{path} (tailwind={tailwind}, db={db:?}, ws={ws}, mcp={mcp}, a2a={a2a})\n{}",
                    first_difference(&written, &formatted)
                ));
            }
        }
    }
    assert!(
        unformatted.is_empty(),
        "rustfmt would change:\n{}",
        unformatted.join("\n")
    );
}

/// The first line on which two texts part, with the two after it, so a
/// failure points at the change rather than printing both files.
fn first_difference(written: &str, formatted: &str) -> String {
    let written: Vec<&str> = written.lines().collect();
    let formatted: Vec<&str> = formatted.lines().collect();
    let at = written
        .iter()
        .zip(&formatted)
        .position(|(a, b)| a != b)
        .unwrap_or(written.len().min(formatted.len()));
    format!(
        "  line {}:\n  written:   {:?}\n  formatted: {:?}",
        at + 1,
        &written[at.min(written.len())..(at + 3).min(written.len())],
        &formatted[at.min(formatted.len())..(at + 3).min(formatted.len())],
    )
}

/// The guide is read whole before the first edit, so it stays short: the
/// loop, one page, eleven rules and the index. Everything else is a document
/// it points at.
#[test]
fn the_guide_is_short_and_names_the_loop() {
    let guide = t::agents_md("example", true, true, true);
    let lines = guide.lines().count();
    assert!(lines <= 160, "AGENTS.md is {lines} lines");
    let prose = lines - t::GUIDE_PAGE.lines().count();
    assert!(
        prose <= 100,
        "AGENTS.md has {prose} lines beside its example"
    );

    for surface in [
        "cargo rahti security [table]",
        "cargo rahti docs <words>",
        "cargo rahti check",
        "cargo rahti explain <CODE>",
        "cargo rahti restart",
        "cargo rahti status",
        "cargo rahti generate page <route> [--rpc <name>]",
        "cargo rahti generate component <Name> [--field]",
        "RAHTI_DUPLICATE_CLIENT_CODE",
        "docs/conventions/rules.md",
        "## The eleven rules broken most often",
        "
11. ",
    ] {
        assert!(
            guide.contains(surface),
            "{surface} is missing:
{guide}"
        );
    }
    assert!(
        !guide.contains(
            "
12. "
        ),
        "{guide}"
    );
    assert!(guide.contains(t::GUIDE_PAGE));
}

#[test]
fn both_agent_guides_cover_repeated_ui_without_requiring_client_code() {
    for guide in [
        t::agents_md("example", false, false, false),
        t::rules_md("example", false, false, false),
    ] {
        for term in [
            "Reuse repeated UI",
            "card",
            "props",
            "children",
            "#[component]",
        ] {
            assert!(guide.contains(term), "missing {term} in {guide}");
        }
    }
}

#[test]
fn both_agent_guides_plan_sections_first_and_split_existing_pages_gradually() {
    for guide in [
        t::agents_md("example", false, false, false),
        t::rules_md("example", false, false, false),
    ] {
        let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
        for term in [
            "Plan a page's sections first",
            "component from the start",
            "`page.rs`",
            "second page needs it",
            "In a large existing page, split only the section you change",
        ] {
            assert!(guide.contains(term), "missing {term} in {guide}");
        }
    }
}

/// The page the guide shows is one an agent copies, so it is written the way
/// both formatters leave it and with no cast.
#[test]
fn the_guide_page_is_formatted_and_cast_free() {
    let formatted = crate::fmt::format_source(t::GUIDE_PAGE).expect("the guide page formats");
    assert_eq!(formatted, t::GUIDE_PAGE);
    assert!(!t::GUIDE_PAGE.contains("@type"), "{}", t::GUIDE_PAGE);
    assert!(!t::GUIDE_PAGE.contains("@param"), "{}", t::GUIDE_PAGE);
}

/// Switching backend changes three settings and no documentation, so an
/// unedited README is current on every backend.
#[test]
fn the_readme_is_the_same_on_every_backend() {
    let readmes: Vec<String> = [Backend::Sqlite, Backend::Postgres, Backend::MySql]
        .into_iter()
        .map(|backend| {
            let tree = Tree::new(&format!("readme-{backend:?}"));
            scaffold_with(&tree, true, Some(backend));
            tree.read("README.md")
        })
        .collect();
    assert!(
        readmes.iter().all(|readme| readme == &readmes[0]),
        "{readmes:#?}"
    );
    assert!(readmes[0].contains("DATABASE_URL"), "{}", readmes[0]);
}
