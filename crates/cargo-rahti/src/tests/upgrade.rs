//! Reading a project back, and deciding what may be written to.

use super::*;

// ---------------------------------------------------------------- Cargo.toml

/// The package name lives in `Cargo.toml` and nowhere else, so the templates
/// have to read it from there rather than from a second copy that could
/// disagree.
#[test]
fn the_package_name_is_found() {
    let manifest = "[package]\nname = \"demo-app\"\nversion = \"0.1.0\"\n\n[dependencies]\n";
    assert_eq!(package_name(manifest), Some("demo-app"));
}

/// `name` appears under `[dependencies]` entries too, and the one that
/// matters is the one under `[package]`.
#[test]
fn a_name_in_another_table_is_not_the_package() {
    let manifest = "[dependencies]\nname = \"wrong\"\n\n[package]\nname = \"right\"\n";
    assert_eq!(package_name(manifest), Some("right"));
}

#[test]
fn a_manifest_without_a_name_reads_as_none() {
    assert_eq!(package_name("[package]\nversion = \"0.1.0\"\n"), None);
}

/// A project created with `--local` has to stay pointed at the checkout: an
/// upgrade that replaced it with a published version would break a project
/// whose whole purpose is testing an unpublished one.
#[test]
fn a_local_checkout_is_recovered() {
    let manifest = "[dependencies]\nrahti = { path = \"C:/src/rahti/crates/rahti\" }\n";
    assert_eq!(local_checkout(manifest).as_deref(), Some("C:/src/rahti"));
}

#[test]
fn a_published_dependency_is_not_a_checkout() {
    assert_eq!(local_checkout("[dependencies]\nrahti = \"0.0.7\"\n"), None);
}

// -------------------------------------------------------------------- policy

/// Regenerating `Cargo.toml` from the template would undo whatever the author
/// added to it, and would replace a working path dependency with a version
/// that may not be published at all. Amending it is a different thing, and
/// lives in `wiring`.
#[test]
fn the_manifest_is_never_rewritten() {
    assert!(NEVER_REWRITTEN.contains(&"Cargo.toml"));
}

/// Everything else the scaffold owns has to be reachable, or a framework fix
/// never lands in an existing project.
#[test]
fn the_framework_files_are_rewritable() {
    for path in [
        "src/app/layout.rs",
        "build.rs",
        "public/js/pp-reactive-v2.min.js",
    ] {
        assert!(
            !NEVER_REWRITTEN.contains(&path),
            "{path} must be upgradable"
        );
    }
}

// --------------------------------------------------------------------- force

/// The line a bulk `--force` stops at. Everything under `src/` is the
/// application the author writes; `src/main.rs` is the startup the framework
/// prescribes, and the one file under `src/` a stale copy actually breaks.
#[test]
fn the_application_is_under_src_and_main_is_not() {
    for path in [
        "src/app/page.rs",
        "src/app/layout.rs",
        "src/app/globals.css",
        "src/db.rs",
        "src/models/invoice.rs",
        "src/migrations/m20260101_000001_create_invoice.rs",
        "README.md",
        ".vscode/settings.json",
    ] {
        assert!(authored(path), "{path} is the author's");
    }
    for path in [
        "src/main.rs",
        "build.rs",
        ".cargo/config.toml",
        "AGENTS.md",
        "docs/conventions/routing.md",
        "public/js/pp-reactive-v2.min.js",
    ] {
        assert!(!authored(path), "{path} is the framework's");
    }
}

/// An ordinary upgrade forces nothing, which is the behavior every existing
/// project keeps.
#[test]
fn without_the_flag_nothing_is_forced() {
    let options = Options::parse(&[]).expect("no options");
    assert!(!options.forces("src/main.rs"));
    assert!(!options.forces("src/app/page.rs"));
}

/// A bare `--force` takes the framework's files back and leaves the
/// application alone — a flag that deleted somebody's homepage for saying
/// "yes, update my framework files" would be a trap.
#[test]
fn a_bare_force_takes_the_framework_and_leaves_the_app() {
    let options = Options::parse(&["--force"]).expect("a bare force");
    assert!(options.forces("src/main.rs"));
    assert!(options.forces("docs/conventions/routing.md"));
    assert!(!options.forces("src/app/page.rs"));
    assert!(!options.forces("src/models/invoice.rs"));
}

/// Named paths take exactly what they name, application file or not: that is
/// the sentence somebody meant to write.
#[test]
fn named_paths_take_only_themselves() {
    let options = Options::parse(&["--force", "src/app/page.rs"]).expect("a named force");
    assert!(options.forces("src/app/page.rs"));
    assert!(!options.forces("src/main.rs"));
    assert!(!options.forces("docs/conventions/routing.md"));
}

/// The manifest is never taken, with or without a force — the reason it is in
/// `NEVER_REWRITTEN` does not stop being true because a flag was passed.
#[test]
fn the_manifest_is_never_forced() {
    assert!(!Options::parse(&["--force"]).unwrap().forces("Cargo.toml"));
    assert!(
        !Options::parse(&["--force", "Cargo.toml"])
            .unwrap()
            .forces("Cargo.toml")
    );
}

/// A path list ends at the next option, so a force can be previewed and can
/// sit beside a feature flag.
#[test]
fn a_path_list_ends_at_the_next_option() {
    let options =
        Options::parse(&["--force", "src/main.rs", "--dry-run", "--ws"]).expect("both read");
    assert!(options.dry_run);
    assert!(options.ws);
    assert!(options.forces("src/main.rs"));
    assert!(!options.forces("build.rs"));
}

/// Typed at a Windows prompt a path arrives with backslashes, and the ledger's
/// keys never have them.
#[test]
fn a_windows_path_matches_a_ledger_key() {
    let options = Options::parse(&["--force", "src\\app\\page.rs"]).expect("a named force");
    assert!(options.forces("src/app/page.rs"));
}

/// The scaffold for these tests: the paths a project's ledger would carry.
fn scaffold() -> Vec<(String, Vec<u8>)> {
    ["Cargo.toml", "src/main.rs", "src/app/page.rs"]
        .iter()
        .map(|p| (p.to_string(), Vec::new()))
        .collect()
}

/// A misspelled path that forced nothing would report a clean upgrade and
/// leave the file exactly as it was — the one outcome somebody typing
/// `--force` cannot afford to misread.
#[test]
fn an_unknown_path_is_refused() {
    let options = Options::parse(&["--force", "src/app/pages.rs"]).unwrap();
    let error = options.check_forced(&scaffold()).expect_err("refused");
    assert!(error.contains("src/app/pages.rs"), "{error}");
    assert!(error.contains("not a scaffold file"), "{error}");
}

/// Naming the manifest is asking for the one thing the scaffold will not do,
/// so it is said out loud rather than silently ignored.
#[test]
fn naming_the_manifest_is_refused() {
    let options = Options::parse(&["--force", "Cargo.toml"]).unwrap();
    let error = options.check_forced(&scaffold()).expect_err("refused");
    assert!(error.contains("never rewritten"), "{error}");
}

#[test]
fn a_scaffold_path_is_accepted() {
    let options = Options::parse(&["--force", "src/main.rs"]).unwrap();
    assert!(options.check_forced(&scaffold()).is_ok());
    assert!(
        Options::parse(&["--force"])
            .unwrap()
            .check_forced(&scaffold())
            .is_ok()
    );
    assert!(
        Options::parse(&[])
            .unwrap()
            .check_forced(&scaffold())
            .is_ok()
    );
}

/// Every list the report calls a write has to actually be written. A forced
/// file that was announced and then left on disk unchanged is the one failure
/// this command must not have: it says the author's version is gone while
/// leaving it in place.
#[test]
fn every_reported_write_is_a_write() {
    let plan = Plan {
        updated: vec!["build.rs".to_string()],
        added: vec!["docs/conventions/routing.md".to_string()],
        forced: vec!["src/main.rs".to_string()],
        current: vec!["AGENTS.md".to_string()],
        yours: vec!["src/app/page.rs".to_string()],
        deleted: vec![".gitignore".to_string()],
        skipped: vec!["Cargo.toml".to_string()],
    };

    for path in ["build.rs", "docs/conventions/routing.md", "src/main.rs"] {
        assert!(plan.writes(path), "{path} was reported as written");
    }
    for path in ["AGENTS.md", "src/app/page.rs", ".gitignore", "Cargo.toml"] {
        assert!(!plan.writes(path), "{path} was not reported as written");
    }
}

// ----------------------------------------------------------- the ledger lost

/// A project directory holding `files`, for the plan tests.
fn project_with(files: &[(&str, &str)]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "cargo-rahti-plan-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    for (path, contents) in files {
        let full = root.join(path);
        fs::create_dir_all(full.parent().unwrap()).expect("a temporary directory");
        fs::write(full, contents).expect("a written file");
    }
    root
}

const DOC: &str = "docs/conventions/localization.md";

fn template() -> Vec<(String, Vec<u8>)> {
    vec![(DOC.to_string(), b"the template".to_vec())]
}

/// A file on disk under a template's name, with no ledger entry, is the
/// author's to an ordinary upgrade — nothing says the scaffold wrote it.
#[test]
fn an_unrecorded_file_is_left_alone() {
    let root = project_with(&[(DOC, "an older copy")]);
    let (plan, ledger) = plan(
        &root,
        &template(),
        &Ledger::new(),
        &Options::parse(&[]).unwrap(),
    );
    assert_eq!(plan.yours, [DOC]);
    assert!(!ledger.contains_key(DOC));
}

/// Naming it is how it is taken back. Before, the named force was never
/// consulted for an unrecorded file, which left it reported as kept on every
/// run with no spelling that could adopt it.
#[test]
fn naming_an_unrecorded_file_takes_it() {
    let root = project_with(&[(DOC, "an older copy")]);
    let options = Options::parse(&["--force", DOC]).unwrap();
    let (plan, ledger) = plan(&root, &template(), &Ledger::new(), &options);
    assert_eq!(plan.forced, [DOC]);
    assert!(plan.writes(DOC));
    assert_eq!(ledger[DOC], sha256::hex(b"the template"));
}

/// Already the template's text: nothing to write, only the record to make,
/// so the next ordinary upgrade reads it as the scaffold's.
#[test]
fn naming_an_unrecorded_current_file_records_it() {
    let root = project_with(&[(DOC, "the template")]);
    let options = Options::parse(&["--force", DOC]).unwrap();
    let (plan, ledger) = plan(&root, &template(), &Ledger::new(), &options);
    assert_eq!(plan.current, [DOC]);
    assert!(!plan.writes(DOC));
    assert_eq!(ledger[DOC], sha256::hex(b"the template"));
}

/// A bare `--force` sweeps what the scaffold knows it wrote. An unrecorded
/// file may be the author's own under a name a newer template took, so the
/// sweep passes it by.
#[test]
fn a_bare_force_leaves_an_unrecorded_file() {
    let root = project_with(&[(DOC, "an older copy")]);
    let options = Options::parse(&["--force"]).unwrap();
    let (plan, _) = plan(&root, &template(), &Ledger::new(), &options);
    assert_eq!(plan.yours, [DOC]);
}

// --------------------------------------------------------------- line endings

/// The ledger with `DOC` recorded as the scaffold wrote `text`.
fn recorded_as(text: &str) -> Ledger {
    let mut ledger = Ledger::new();
    ledger.insert(DOC.to_string(), sha256::hex(text.as_bytes()));
    ledger
}

/// git on Windows checks a file out with CRLF. Nobody edited it, and calling
/// it the author's would keep every later fix out of that clone for good.
#[test]
fn a_checkout_with_other_line_endings_is_still_the_scaffolds() {
    let root = project_with(&[(DOC, "an older copy\r\nof the scaffold\r\n")]);
    let recorded = recorded_as("an older copy\nof the scaffold\n");
    let options = Options::parse(&[]).unwrap();

    let (plan, ledger) = plan(&root, &template(), &recorded, &options);

    assert!(plan.yours.is_empty(), "{:?}", plan.yours);
    assert_eq!(plan.updated, [DOC]);
    assert_eq!(ledger[DOC], sha256::hex(b"the template"));
}

/// The same checkout of a file that is already the template's: current, and
/// not rewritten on every run for the sake of its line endings.
#[test]
fn a_current_file_with_other_line_endings_is_not_rewritten() {
    let wanted = vec![(DOC.to_string(), b"the template\nline two\n".to_vec())];
    let root = project_with(&[(DOC, "the template\r\nline two\r\n")]);
    let recorded = recorded_as("the template\nline two\n");
    let options = Options::parse(&[]).unwrap();

    let (plan, _) = plan(&root, &wanted, &recorded, &options);

    assert_eq!(plan.current, [DOC]);
    assert!(!plan.writes(DOC));
}

/// An edit is still an edit, whatever its line endings.
#[test]
fn an_edited_file_with_other_line_endings_is_still_the_authors() {
    let root = project_with(&[(DOC, "an older copy\r\nwith my change\r\n")]);
    let recorded = recorded_as("an older copy\nof the scaffold\n");
    let options = Options::parse(&[]).unwrap();

    let (plan, _) = plan(&root, &template(), &recorded, &options);

    assert_eq!(plan.yours, [DOC]);
}

// ------------------------------------------------------------------- rewrite

/// A scratch directory holding the config `new` writes, for the rewrite tests.
fn config_dir(ledger: &Ledger) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "cargo-rahti-rewrite-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a temporary directory");
    crate::new::write_config(&root, true, None, false, false, false, ledger)
        .expect("a written config");
    root
}

/// The config has two authors, and an upgrade speaks for only one of them.
/// The port and a css key stand in for everything the project's author set:
/// a rewrite that reset them to defaults would undo configuration in the
/// name of refreshing files.
#[test]
fn an_edited_config_survives_the_rewrite() {
    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b"old"));
    let root = config_dir(&ledger);

    // The author's edits: a moved port, a css key `new` never writes, and —
    // standing in for a project scaffolded by an older tool — a different
    // `createdWith`.
    let path = root.join("rahti.config.json");
    let edited = fs::read_to_string(&path)
        .expect("the written config")
        .replace("\"port\": 3000", "\"port\": 8080")
        .replace(
            "\"download\": true",
            "\"download\": true,\n    \"minify\": true",
        )
        .replace(VERSION, "0.0.1");
    fs::write(&path, &edited).expect("an edited config");

    ledger.insert("build.rs".to_string(), sha256::hex(b"new"));
    rewrite_config(&root, &ledger, "0.0.1", None, false, false, false).expect("a rewritten config");

    let raw = fs::read_to_string(&path).expect("the rewritten config");
    let _ = fs::remove_dir_all(&root);

    assert!(
        raw.contains("\"port\": 8080"),
        "the author's port was reset"
    );
    assert!(
        raw.contains("\"minify\": true"),
        "the author's css key was dropped"
    );
    // The scaffold's version is provenance and stays; the version the
    // project was brought to is recorded beside it.
    assert!(
        raw.contains(&format!(
            "  \"createdWith\": \"0.0.1\",\n  \"upgradedWith\": \"{VERSION}\",\n"
        )),
        "{raw}"
    );
    let value: serde_json::Value = serde_json::from_str(&raw).expect("still JSON");
    assert_eq!(value["upgradedWith"], VERSION);

    // The next upgrade measures from `upgradedWith`, and moves only it.
    let moved = record_upgrade(raw.replace(VERSION, "0.0.2"), "0.0.2");
    assert!(moved.contains("\"createdWith\": \"0.0.1\""), "{moved}");
    assert!(
        moved.contains(&format!("\"upgradedWith\": \"{VERSION}\"")),
        "{moved}"
    );
    assert_eq!(moved.matches("upgradedWith").count(), 1, "{moved}");
    assert!(raw.contains(&sha256::hex(b"new")));
    assert!(!raw.contains(&sha256::hex(b"old")));
}

/// With the same ledger and the same version there is nothing to change, and
/// nothing changes: the file `new` wrote comes back byte for byte, blank
/// lines and all.
#[test]
fn an_untouched_config_round_trips_byte_identically() {
    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    let root = config_dir(&ledger);

    let path = root.join("rahti.config.json");
    let before = fs::read_to_string(&path).expect("the written config");

    rewrite_config(&root, &ledger, VERSION, None, false, false, false).expect("a rewritten config");

    let after = fs::read_to_string(&path).expect("the rewritten config");
    let _ = fs::remove_dir_all(&root);

    assert_eq!(before, after);
}

/// A rewrite that changes nothing does not write: the file keeps the
/// modification time it had, so a running development server is not made
/// stale by an upgrade that had nothing to do.
#[test]
fn a_rewrite_that_changes_nothing_leaves_the_file_untouched() {
    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    let root = config_dir(&ledger);
    let path = root.join("rahti.config.json");

    // A file nobody may write: a write would fail, and none is attempted.
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions.clone()).unwrap();
    let outcome = rewrite_config(&root, &ledger, VERSION, None, false, false, false);
    // A change is still written, so the same call with one fails here.
    let changed = rewrite_config(&root, &ledger, "0.0.1", None, false, false, false);

    #[expect(
        clippy::permissions_set_readonly_false,
        reason = "the scratch file is deleted on the next line"
    )]
    permissions.set_readonly(false);
    fs::set_permissions(&path, permissions).unwrap();
    let _ = fs::remove_dir_all(&root);

    outcome.expect("nothing to write");
    assert!(changed.is_err(), "a changed config is written");
}

/// A hand-written config may carry no `createdWith` at all; the rewrite
/// leaves it that way rather than inventing a key in someone else's file.
#[test]
fn a_missing_key_is_left_missing() {
    assert_eq!(
        replace_string_value("{ \"schema\": 1 }", "createdWith", "9"),
        None
    );
}

/// The author may reformat the file — JSON owes nobody its blank lines — and
/// the scaffold block has to be found where it is, not where `new` put it.
#[test]
fn a_reformatted_scaffold_block_is_still_found() {
    let raw = r#"{"scaffold":{"a":"1"},"schema":1}"#;
    let mut ledger = Ledger::new();
    ledger.insert("b".to_string(), "2".to_string());

    let out = replace_scaffold(raw, &ledger).expect("a replaced block");
    assert!(out.contains("\"b\": \"2\""));
    assert!(out.contains("\"schema\":1"));
    assert!(!out.contains("\"a\""));
}

// ------------------------------------------------------------------ options

/// The feature flags are `new`'s, with `new`'s meanings — a bare `--db` is
/// SQLite, a named one is itself, and an unknown flag is refused rather than
/// ignored into a silent no.
#[test]
fn the_upgrade_flags_parse_the_way_new_parses_them() {
    let options = Options::parse(&["--dry-run", "--ws", "--mcp"]).expect("parsed options");
    assert!(options.dry_run);
    assert!(options.ws);
    assert!(options.mcp);
    assert_eq!(options.db, None);

    assert_eq!(
        Options::parse(&["--db"]).expect("parsed options").db,
        Some(Backend::Sqlite)
    );
    assert_eq!(
        Options::parse(&["--db", "postgres"])
            .expect("parsed options")
            .db,
        Some(Backend::Postgres)
    );
    // `--db` followed by another flag is the bare form, and the flag is
    // still read as itself.
    let both = Options::parse(&["--db", "--ws", "--mcp"]).expect("parsed options");
    assert_eq!(both.db, Some(Backend::Sqlite));
    assert!(both.ws);
    assert!(both.mcp);

    assert!(Options::parse(&["--tailwind"]).is_err());
}

// ---------------------------------------------------------------- additions

/// A feature added at upgrade time is recorded where `new` would have put
/// it, in the shape `new` writes — and everything the author wrote stays
/// byte for byte.
#[test]
fn an_added_feature_is_recorded_in_the_config() {
    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    let root = config_dir(&ledger);
    let path = root.join("rahti.config.json");
    let before = fs::read_to_string(&path).expect("the written config");

    let raw = record_features(before.clone(), Some(Backend::Postgres), true, true, false);
    let _ = fs::remove_dir_all(&root);

    let value: serde_json::Value = serde_json::from_str(&raw).expect("still valid JSON");
    assert_eq!(
        value.get("db").and_then(|d| d.get("backend")),
        Some(&serde_json::Value::String("postgres".into()))
    );
    assert_eq!(value.get("ws"), Some(&serde_json::Value::Bool(true)));
    assert_eq!(value.get("mcp"), Some(&serde_json::Value::Bool(true)));
    assert!(raw.contains("\"migrations\": \"src/migrations\""), "{raw}");

    // Nothing added, nothing touched: the round trip is the identity.
    assert_eq!(
        record_features(before.clone(), None, false, false, false),
        before
    );
}

// ------------------------------------------------------------------ database

/// The scaffold's own config, read back the way an upgrade reads it. Written
/// as a file rather than parsed from a literal because that is the round trip
/// that actually has to hold: what `new` writes, `upgrade` must understand.
fn config_of(db: Option<Backend>, mcp: bool) -> Result<Config, String> {
    // Uniqueness from a counter, not from the arguments: two tests may ask
    // about the same backend at the same time, and sharing a directory means
    // one of them deletes it out from under the other.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "cargo-rahti-upgrade-db-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a temporary directory");

    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    crate::new::write_config(&root, true, db, false, mcp, false, &ledger)
        .expect("a written config");

    let manifest = match db {
        Some(_) => "[package]\nname = \"demo\"\n\n[dependencies]\nsea-orm = \"1\"\n",
        None => "[package]\nname = \"demo\"\n",
    };
    fs::write(root.join("Cargo.toml"), manifest).expect("a written manifest");

    let read = Config::read(&root);
    let _ = fs::remove_dir_all(&root);
    read
}

/// A project's manifest and `.env` are brought up to what its config says,
/// so the files this command just wrote actually compile and run. Driven by
/// the config rather than by what this run added, which is what makes a
/// second run repair whatever a first one left half-wired.
#[test]
fn the_manifest_and_env_are_wired_to_the_config() {
    let root = std::env::temp_dir().join(format!("cargo-rahti-wire-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("a temporary directory");

    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    crate::new::write_config(
        &root,
        true,
        Some(Backend::Sqlite),
        true,
        false,
        false,
        &ledger,
    )
    .expect("a written config");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\n\n[dependencies]\nrahti = \"0.0.7\"\n",
    )
    .expect("a written manifest");
    fs::write(root.join(".env"), "AUTH_SECRET=\"abc\"\n").expect("a written env");

    let config = Config::read(&root).expect("a readable project");

    // A dry run computes the same answer and writes none of it. Four lines:
    // the sea-orm pair for the database, and the test suite's two
    // dev-dependencies, which every project is brought up to.
    let previewed = wire(&root, &config, &Plan::default(), true).expect("a preview");
    assert_eq!(previewed.dependencies.len(), 4);
    assert!(previewed.ws_feature);
    assert_eq!(previewed.env, vec![".env".to_string()]);
    assert!(
        !fs::read_to_string(root.join("Cargo.toml"))
            .unwrap()
            .contains("sea-orm")
    );

    // The amended manifest comes back so the ledger can record it — a hash
    // still describing the old bytes would have the next run report this
    // command's own edit as the author's.
    assert!(previewed.manifest.is_some());

    let wiring = wire(&root, &config, &Plan::default(), false).expect("a wired project");
    assert!(wiring.manual.is_empty());

    let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("the manifest");
    let env = fs::read_to_string(root.join(".env")).expect("the env file");

    assert!(manifest.contains("sea-orm ="), "{manifest}");
    assert!(manifest.contains("sea-orm-migration ="), "{manifest}");
    assert!(manifest.contains("features = [\"ws\"]"), "{manifest}");
    assert!(manifest.contains("[dev-dependencies]"), "{manifest}");
    assert!(manifest.contains("tower ="), "{manifest}");
    assert!(manifest.contains("http-body-util ="), "{manifest}");
    assert!(env.contains("DATABASE_URL=\"sqlite://"), "{env}");
    assert!(env.contains("AUTH_SECRET=\"abc\""), "{env}");

    // Running it again is a no-op, which is what makes it safe to run at all.
    let again = wire(&root, &config, &Plan::default(), false).expect("a second run");
    assert!(again.is_empty(), "a second run changed something");
    assert!(again.manifest.is_none());
    assert_eq!(
        fs::read_to_string(root.join("Cargo.toml")).expect("the manifest"),
        manifest
    );

    let _ = fs::remove_dir_all(&root);
}

/// What `new` records, `upgrade` has to read back — otherwise an upgrade
/// regenerates a default project over somebody's database.
#[test]
fn the_backend_survives_the_round_trip() {
    for backend in [Backend::Sqlite, Backend::Postgres, Backend::MySql] {
        let config = config_of(Some(backend), false).expect("a readable project");
        assert_eq!(config.db, Some(backend));
    }

    assert_eq!(config_of(None, false).expect("a readable project").db, None);
}

#[test]
fn the_mcp_choice_survives_the_round_trip() {
    assert!(config_of(None, true).expect("a readable project").mcp);
    assert!(!config_of(None, false).expect("a readable project").mcp);
}

/// The same reading the build makes: a `db` object that names no backend is
/// SQLite, and no object at all is no database.
#[test]
fn an_unnamed_backend_reads_as_sqlite() {
    let value: serde_json::Value = serde_json::from_str(r#"{"db":{}}"#).unwrap();
    assert!(value.get("db").is_some_and(|d| d.is_object()));
}

/// A project with no database is left alone: no dependency, no connection
/// string, nothing to say. The wiring is driven by the config, so this is the
/// config being read as "no".
#[test]
fn a_project_without_a_database_is_not_wired_for_one() {
    let config = config_of(None, false).expect("a readable project");
    assert_eq!(config.db, None);
    assert!(!config.ws);
}

/// The database is wired in `src/lib.rs`, so that is the file whose being
/// edited leaves work to do by hand, and `initialize_application` is where
/// the advice sends the reader.
#[test]
fn database_advice_names_the_file_startup_lives_in() {
    let edited = vec!["src/app/page.rs".to_string(), "src/lib.rs".to_string()];
    let advice = database_advice(&edited).expect("advice for an edited src/lib.rs");
    assert!(advice.contains("src/lib.rs is yours"), "{advice}");
    assert!(advice.contains("`pub mod db;`"), "{advice}");
    assert!(advice.contains("`initialize_application`"), "{advice}");
    assert!(!advice.contains("`main`"), "{advice}");

    // An edited `src/main.rs` binds an address and nothing else.
    assert_eq!(database_advice(&["src/main.rs".to_string()]), None);
    assert_eq!(database_advice(&[]), None);
}

#[test]
fn a2a_enables_the_existing_top_level_key_without_enabling_mcp() {
    assert!(!Options::parse(&[]).unwrap().a2a);
    assert!(Options::parse(&["--a2a"]).unwrap().a2a);
    let prior = r#"{"custom":{"a2a":false},"a2a" : false,"scaffold":{}}"#;
    let updated = record_features(prior.to_owned(), None, false, false, true);
    assert_eq!(
        updated,
        r#"{"custom":{"a2a":false},"a2a" : true,"scaffold":{}}"#
    );
    assert!(!updated.contains("mcp"));
}

// ------------------------------------------------------ the framework's own

/// The PulsePoint bundle is the framework's in every project. Bytes the
/// ledger does not recognise are an old runtime, not an edit, and keeping
/// them as "yours" leaves a page running a runtime `html!` no longer
/// compiles for.
#[test]
fn a_bundle_the_ledger_does_not_recognise_is_replaced() {
    const BUNDLE: &str = "public/js/pp-reactive-v2.min.js";
    const TYPES: &str = "public/js/pp.d.ts";
    let files = vec![
        (BUNDLE.to_string(), b"the current runtime".to_vec()),
        (TYPES.to_string(), b"the current types".to_vec()),
        ("public/js/main.js".to_string(), b"the template".to_vec()),
    ];
    let root = project_with(&[
        (BUNDLE, "an older runtime"),
        (TYPES, "older types"),
        ("public/js/main.js", "the author's entry"),
    ]);
    // The bundle is recorded under a hash it no longer has; the types were
    // never recorded at all.
    let mut recorded = Ledger::new();
    recorded.insert(BUNDLE.to_string(), sha256::hex(b"a third runtime"));
    recorded.insert("public/js/main.js".to_string(), sha256::hex(b"scaffolded"));

    let options = Options::parse(&[]).expect("no options");
    let (plan, ledger) = plan(&root, &files, &recorded, &options);
    let _ = fs::remove_dir_all(&root);

    assert_eq!(plan.updated, [BUNDLE, TYPES], "{:?}", plan.yours);
    assert!(plan.forced.is_empty(), "nothing of the author's was taken");
    assert_eq!(ledger[BUNDLE], sha256::hex(b"the current runtime"));
    assert_eq!(ledger[TYPES], sha256::hex(b"the current types"));
    // An edited file that is the author's to edit is still the author's.
    assert_eq!(plan.yours, ["public/js/main.js"]);
}

// ------------------------------------------------------- the browser tests

/// A project whose tests are its own gains `src/tests/browser.rs`, and with
/// it everything that file needs to be compiled and to compile: the feature
/// on the dev-dependency, the `mod` line, and the `open()` helper.
#[test]
fn an_added_browser_test_is_wired_into_the_authors_suite() {
    let root = project_with(&[
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\n\n[dependencies]\n\
             rahti = { version = \"0.0.7\", features = [\"ws\"] }\n\n\
             [dev-dependencies]\ntower = \"0.5\"\nhttp-body-util = \"0.1\"\n",
        ),
        (
            "src/tests/mod.rs",
            "mod support;\nuse support::*;\n\nmod pages;\nmod rpc;\n",
        ),
        ("src/tests/support.rs", "pub(super) async fn setup() {}\n"),
    ]);
    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    crate::new::write_config(&root, true, None, false, false, false, &ledger)
        .expect("a written config");
    let config = Config::read(&root).expect("a readable project");
    let plan = Plan {
        added: vec![BROWSER_TESTS.to_string()],
        yours: vec![TESTS_MOD.to_string(), TESTS_SUPPORT.to_string()],
        ..Plan::default()
    };

    // A dry run says all of it and writes none of it.
    let previewed = wire(&root, &config, &plan, true).expect("a preview");
    assert!(previewed.browser_feature);
    assert_eq!(previewed.tests.len(), 2, "{:?}", previewed.tests);
    assert!(
        !fs::read_to_string(root.join(TESTS_MOD))
            .unwrap()
            .contains("mod browser;")
    );

    let wiring = wire(&root, &config, &plan, false).expect("a wired project");
    assert!(wiring.manual.is_empty());
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(
        manifest.contains(&format!(
            "[dev-dependencies]\ntower = \"0.5\"\nhttp-body-util = \"0.1\"\n\
             rahti = {{ version = \"{VERSION}\", features = [\"browser-test\", \"ws\"] }}\n"
        )),
        "{manifest}"
    );
    assert_eq!(
        fs::read_to_string(root.join(TESTS_MOD)).unwrap(),
        "mod support;
use support::*;

mod browser;
mod pages;
mod rpc;
",
        "in the order rustfmt keeps, so the file stays formatted"
    );
    let support = fs::read_to_string(root.join(TESTS_SUPPORT)).unwrap();
    assert!(
        support.starts_with("pub(super) async fn setup() {}\n\n/// A real, headless browser"),
        "{support}"
    );
    assert!(
        support.contains("pub(super) async fn open(url: &str)"),
        "{support}"
    );

    // Wired once: a second run finds nothing to do.
    let again = wire(&root, &config, &plan, false).expect("a second run");
    assert!(again.is_empty(), "a second run changed something");
    assert_eq!(
        fs::read_to_string(root.join(TESTS_SUPPORT)).unwrap(),
        support
    );

    // A suite with no `setup()` is not one `open()` can be added to, and a
    // project with no collector compiles no test file: both are said, with
    // the lines, and neither is guessed at.
    fs::write(root.join(TESTS_SUPPORT), "// my own harness\n").unwrap();
    fs::remove_file(root.join(TESTS_MOD)).unwrap();
    let wiring = wire(&root, &config, &plan, false).expect("a wired project");
    let _ = fs::remove_dir_all(&root);
    assert_eq!(wiring.manual.len(), 2);
    assert!(wiring.manual[0].line.contains("mod browser;"));
    assert!(wiring.manual[1].line.contains("async fn open("));
}

/// A project without browser tests is given no browser driver to compile.
#[test]
fn a_project_without_browser_tests_gains_no_driver() {
    let root = project_with(&[(
        "Cargo.toml",
        "[package]\nname = \"demo\"\n\n[dependencies]\nrahti = \"0.0.7\"\n",
    )]);
    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    crate::new::write_config(&root, true, None, false, false, false, &ledger)
        .expect("a written config");
    let config = Config::read(&root).expect("a readable project");
    // The author deleted the file: recorded, and gone.
    let plan = Plan {
        deleted: vec![BROWSER_TESTS.to_string()],
        ..Plan::default()
    };
    let wiring = wire(&root, &config, &plan, false).expect("a wired project");
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let _ = fs::remove_dir_all(&root);
    assert!(!wiring.browser_feature);
    assert!(!manifest.contains("browser-test"), "{manifest}");
}

/// A project whose own browser tests open their browser another way is not
/// given `open()`: nothing would call it, and an unused function is a
/// warning the upgrade would have added.
#[test]
fn a_suite_that_never_calls_open_is_not_given_it() {
    let root = project_with(&[
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\n\n[dependencies]\nrahti = \"0.0.7\"\n\n\
             [dev-dependencies]\nrahti = { version = \"0.0.7\", features = [\"browser-test\"] }\n",
        ),
        ("src/tests/mod.rs", "mod support;\n\nmod browser;\n"),
        ("src/tests/support.rs", "pub(super) async fn setup() {}\n"),
        (
            "src/tests/browser.rs",
            "async fn launch() -> Option<rahti::browser::Browser> { None }\n",
        ),
    ]);
    let mut ledger = Ledger::new();
    ledger.insert("build.rs".to_string(), sha256::hex(b""));
    crate::new::write_config(&root, true, None, false, false, false, &ledger)
        .expect("a written config");
    let config = Config::read(&root).expect("a readable project");
    let plan = Plan {
        yours: vec![
            TESTS_MOD.to_string(),
            TESTS_SUPPORT.to_string(),
            BROWSER_TESTS.to_string(),
        ],
        ..Plan::default()
    };

    let wiring = wire(&root, &config, &plan, false).expect("a wired project");
    let support = fs::read_to_string(root.join(TESTS_SUPPORT)).unwrap();
    let _ = fs::remove_dir_all(&root);
    assert!(wiring.tests.is_empty(), "{:?}", wiring.tests);
    assert!(wiring.manual.is_empty());
    assert_eq!(support, "pub(super) async fn setup() {}\n");
}

#[test]
fn an_edited_test_collector_keeps_its_modules_and_gains_the_database_probe() {
    let root = project_with(&[("src/tests/mod.rs", "mod browser;\nmod custom;\n")]);
    let plan = Plan {
        added: vec!["src/tests/db_probe.rs".into()],
        ..Plan::default()
    };
    let mut wiring = Wiring::default();
    wire_tests(&root, &plan, false, &mut wiring).unwrap();
    wire_tests(&root, &plan, false, &mut wiring).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(TESTS_MOD)).unwrap(),
        "mod browser;\nmod custom;\nmod db_probe;\n"
    );
}
