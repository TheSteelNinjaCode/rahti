//! Configuration, and the rule that keeps the build from looping.

use super::*;
use crate::tree::Tree;

#[test]
fn a_full_configuration_is_read() {
    let config = parse_config(
        // Every value here differs from its default — the loopback host
        // included — so a reader that quietly ignored the file would fail
        // this rather than pass it by coincidence.
        r#"{"app":{"dir":"src/pages","public":"assets"},"server":{"host":"127.0.0.1","port":8080},"mcp":true}"#,
    );
    assert_eq!(config.app_dir, "src/pages");
    assert_eq!(config.public_dir, "assets");
    assert_eq!(config.host, "127.0.0.1");
    assert_eq!(config.port, 8080);
    assert!(config.mcp);
}

/// Every key is optional: an app that has not configured anything gets the
/// layout the framework documents.
#[test]
fn everything_has_a_default() {
    let config = parse_config("{}");
    assert_eq!(config.app_dir, "src/app");
    assert_eq!(config.public_dir, "public");
    assert_eq!(config.host, "0.0.0.0");
    assert_eq!(config.port, 3000);
    assert!(!config.mcp);
    assert!(config.i18n.is_none());
}

#[test]
fn localization_configuration_is_canonical_and_ordered() {
    let config = parse_config(
        r#"{"i18n":{"locales":["en-us","es","es-NI"],"default":"en-US","dir":"translations","fallbacks":{"es-NI":["es","en-US"],"es":["en-US"]}}}"#,
    );
    let i18n = config.i18n.unwrap();
    assert_eq!(i18n.locales, ["en-US", "es", "es-NI"]);
    assert_eq!(i18n.default, "en-US");
    assert_eq!(i18n.dir, "translations");
    assert_eq!(
        i18n.fallbacks,
        [
            ("es".to_string(), vec!["en-US".to_string()]),
            (
                "es-NI".to_string(),
                vec!["es".to_string(), "en-US".to_string()]
            )
        ]
    );
}

#[test]
#[should_panic(expected = "is not listed in i18n.locales")]
fn localization_default_must_be_supported() {
    parse_config(r#"{"i18n":{"locales":["es"],"default":"en"}}"#);
}

#[test]
#[should_panic(expected = "i18n.default is missing")]
fn localization_requires_its_default() {
    parse_config(r#"{"i18n":{"locales":["en"]}}"#);
}

#[test]
#[should_panic(expected = "i18n.locales is missing")]
fn localization_requires_its_locales() {
    parse_config(r#"{"i18n":{"default":"en"}}"#);
}

#[test]
#[should_panic(expected = "falls back to itself")]
fn localization_fallback_cannot_cycle_to_itself() {
    parse_config(r#"{"i18n":{"locales":["en","es"],"default":"en","fallbacks":{"es":["es"]}}}"#);
}

#[test]
#[should_panic(expected = "reserved production liveness route `/health`")]
fn the_liveness_route_is_always_framework_owned() {
    let tree = Tree::new("reserved-health");
    tree.layout("layout.rs").page("health/page.rs");
    let scan = scanner::scan(tree.path());
    check_reserved_routes(&scan.entries, false, false);
}

#[test]
fn mcp_routes_are_reserved_only_when_the_endpoint_is_enabled() {
    let tree = Tree::new("reserved-mcp");
    tree.layout("layout.rs").page("mcp/page.rs");
    let scan = scanner::scan(tree.path());
    check_reserved_routes(&scan.entries, false, false);

    let refused = std::panic::catch_unwind(|| check_reserved_routes(&scan.entries, true, false));
    assert!(refused.is_err());
}

/// `{ "http": false }` keeps MCP tooling but not the endpoint, so an
/// application can serve its own `/mcp`; an object without it mounts it.
#[test]
fn mcp_can_leave_its_http_endpoint_to_the_application() {
    assert!(!parse_config(r#"{"mcp":{"http":false}}"#).mcp);
    assert!(parse_config(r#"{"mcp":{"http":true}}"#).mcp);
    assert!(parse_config(r#"{"mcp":{}}"#).mcp);
    assert!(!parse_config(r#"{"mcp":false}"#).mcp);
}

/// An empty file is a project that has configured nothing, which is a
/// supported way to have a project — not a parse error.
#[test]
fn an_empty_file_is_all_defaults() {
    let config = parse_config("");
    assert_eq!(config.app_dir, "src/app");
    assert_eq!(config.port, 3000);
    assert_eq!(config.css.entry, "src/app/globals.css");
}

#[test]
fn a_partial_object_keeps_the_other_defaults() {
    let config = parse_config(r#"{"server":{"port":4000}}"#);
    assert_eq!(config.port, 4000);
    assert_eq!(config.host, "0.0.0.0");
    assert_eq!(config.app_dir, "src/app");
}

/// A key of the wrong type falls back rather than failing: the value is not
/// a port, so there is nothing to honour.
#[test]
fn a_value_of_the_wrong_type_falls_back() {
    assert_eq!(parse_config(r#"{"server":{"port":"8080"}}"#).port, 3000);
    assert_eq!(parse_config(r#"{"app":{"dir":42}}"#).app_dir, "src/app");
}

#[test]
#[should_panic(expected = "server.port must be 0-65535")]
fn a_port_outside_the_range_is_reported() {
    parse_config(r#"{"server":{"port":70000}}"#);
}

#[test]
#[should_panic(expected = "is not valid JSON")]
fn a_broken_file_is_reported() {
    parse_config(r#"{"server":{"port":3000"#);
}

// -------------------------------------------------------------------- schema

/// The quiet failure this avoids: a later Rahti gives an existing key a new
/// meaning, this build reads it the old way, and the app is configured as
/// nobody asked.
#[test]
#[should_panic(expected = "understands")]
fn a_newer_schema_is_refused() {
    parse_config(&format!(r#"{{"schema":{}}}"#, SCHEMA + 1));
}

#[test]
fn the_current_schema_is_read() {
    let config = parse_config(&format!(
        r#"{{"schema":{SCHEMA},"server":{{"port":4100}}}}"#
    ));
    assert_eq!(config.port, 4100);
}

/// A minimal hand-written config is a legitimate thing to have, so saying
/// nothing about the schema means the current one.
#[test]
fn a_missing_schema_is_assumed_current() {
    assert_eq!(parse_config(r#"{"server":{"port":4200}}"#).port, 4200);
}

// ----------------------------------------------------------------- provenance

/// `createdWith` and `scaffold` belong to the upgrade command. The build must
/// read straight past them rather than trip over keys it has no use for.
#[test]
fn provenance_keys_are_ignored_by_the_build() {
    let config = parse_config(
        r#"{"schema":1,"createdWith":"0.1.0",
            "scaffold":{"src/app/globals.css":"e0e260ce"},
            "server":{"port":4300}}"#,
    );
    assert_eq!(config.port, 4300);
}

// -------------------------------------------------------------------- css

#[test]
fn the_stylesheet_settings_are_read() {
    let config = parse_config(
        r#"{"css":{"entry":"src/styles.css","output":"public/app.css",
             "version":"4.2.0","download":true,"minify":true,"engine":"plain"}}"#,
    );
    assert_eq!(config.css.entry, "src/styles.css");
    assert_eq!(config.css.output, "public/app.css");
    assert_eq!(config.css.version, "4.2.0");
    assert!(config.css.download);
    assert!(config.css.minify);
    assert_eq!(config.css.engine, Engine::Plain);
}

// ------------------------------------------------------------------- engine

#[test]
fn every_engine_is_named() {
    assert_eq!(
        parse_config(r#"{"css":{"engine":"tailwind"}}"#).css.engine,
        Engine::Tailwind
    );
    assert_eq!(
        parse_config(r#"{"css":{"engine":"plain"}}"#).css.engine,
        Engine::Plain
    );
    assert_eq!(
        parse_config(r#"{"css":{"engine":"none"}}"#).css.engine,
        Engine::None
    );
}

/// Saying nothing gets the engine the framework documents.
#[test]
fn the_default_engine_is_tailwind() {
    assert_eq!(parse_config("{}").css.engine, Engine::Tailwind);
    assert_eq!(
        parse_config(r#"{"css":{"minify":true}}"#).css.engine,
        Engine::Tailwind
    );
}

/// Both silent outcomes are bad: falling back to Tailwind downloads a
/// compiler nobody asked for, and falling back to `none` leaves every page
/// unstyled with no error to explain it.
#[test]
#[should_panic(expected = "is not an engine")]
fn a_misspelled_engine_is_refused() {
    parse_config(r#"{"css":{"engine":"tailwnid"}}"#);
}

/// Downloading is off until asked for, so a build never reaches the network
/// on someone's behalf.
#[test]
fn downloading_is_off_by_default() {
    let config = parse_config("{}");
    assert!(!config.css.download);
    assert!(!config.css.minify, "a committed sheet should not churn");
}

// ----------------------------------------------------------------- database

/// No `db` object is an answer, not a gap: the build creates no directories,
/// generates no modules, and never mentions SeaORM.
#[test]
fn a_project_without_a_db_object_has_no_database() {
    assert!(parse_config("{}").db.is_none());
    assert!(parse_config(r#"{"server":{"port":4000}}"#).db.is_none());
}

/// A way to turn it off without losing the shape of the object you had.
#[test]
fn an_explicit_null_is_off() {
    assert!(parse_config(r#"{"db":null}"#).db.is_none());
}

#[test]
fn a_full_database_configuration_is_read() {
    let config = parse_config(
        r#"{"db":{"backend":"postgres","models":"src/entities","migrations":"src/schema"}}"#,
    );
    let db = config.db.expect("a configured database");
    assert_eq!(db.backend, Backend::Postgres);
    assert_eq!(db.models, "src/entities");
    assert_eq!(db.migrations, "src/schema");
}

/// The directories default, because they are the ones the scaffold writes and
/// the documentation names.
#[test]
fn the_directories_default() {
    let db = parse_config(r#"{"db":{"backend":"mysql"}}"#)
        .db
        .expect("a database");
    assert_eq!(db.backend, Backend::MySql);
    assert_eq!(db.models, "src/models");
    assert_eq!(db.migrations, "src/migrations");
}

/// SQLite is what a project gets by default: it is the one backend that needs
/// no server running to answer.
#[test]
fn an_unnamed_backend_is_sqlite() {
    let db = parse_config(r#"{"db":{}}"#).db.expect("a database");
    assert_eq!(db.backend, Backend::Sqlite);
}

/// A trailing slash is the same directory, and generated paths that differ by
/// one would be written twice.
#[test]
fn a_trailing_slash_is_trimmed() {
    let db = parse_config(r#"{"db":{"models":"src/models/"}}"#)
        .db
        .expect("a database");
    assert_eq!(db.models, "src/models");
}

/// The same refusal `css.engine` makes, for the same reason: falling back to
/// SQLite would wire a database nobody is talking to, and falling back to none
/// would leave `crate::models` undeclared with nothing to explain it.
#[test]
#[should_panic(expected = "which is not a backend")]
fn a_misspelled_backend_is_refused() {
    parse_config(r#"{"db":{"backend":"postgress"}}"#);
}

#[test]
#[should_panic(expected = "which is not a backend")]
fn a_backend_of_the_wrong_type_is_refused() {
    parse_config(r#"{"db":{"backend":42}}"#);
}

/// The feature name is the one thing about a backend that is not
/// interchangeable, so it is stated once here rather than in each template.
#[test]
fn each_backend_names_its_cargo_feature() {
    assert_eq!(Backend::Sqlite.feature(), "sqlx-sqlite");
    assert_eq!(Backend::Postgres.feature(), "sqlx-postgres");
    assert_eq!(Backend::MySql.feature(), "sqlx-mysql");
}

// ------------------------------------------------------------------ writing

/// `src/routes.rs` is checked in and lives under a directory cargo watches;
/// rewriting it unconditionally would force a rebuild on every build.
#[test]
fn an_unchanged_file_is_left_alone() {
    let tree = Tree::new("write");
    let path = tree.path().join("routes.rs").to_string_lossy().to_string();

    write_if_changed(&path, "one\n");
    let first = std::fs::metadata(&path).unwrap().modified().unwrap();

    write_if_changed(&path, "one\n");
    let second = std::fs::metadata(&path).unwrap().modified().unwrap();

    assert_eq!(
        first, second,
        "the file was rewritten with the same contents"
    );
}

#[test]
fn identical_contracts_record_a_rescan_and_keep_later_edits_stale() {
    use std::time::{Duration, SystemTime};
    let tree = Tree::new("rescan");
    tree.file(MANIFEST_PATH, "{}")
        .file("src/app/page.rs", "fn page() {}");
    let path = tree.path().join(MANIFEST_PATH);
    let stamp = |p: &Path, time| {
        fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(time)
            .unwrap()
    };
    let now = SystemTime::now();
    stamp(&path, now - Duration::from_secs(60));
    assert!(dev_server::manifest_stale(tree.path()));
    write_manifest(path.to_str().unwrap(), "{}", now - Duration::from_secs(30));
    assert!(dev_server::manifest_stale(tree.path()));
    write_manifest(path.to_str().unwrap(), "{}", now + Duration::from_secs(2));
    assert!(!dev_server::manifest_stale(tree.path()));
    stamp(
        &tree.path().join("src/app/page.rs"),
        now + Duration::from_secs(5),
    );
    assert!(dev_server::manifest_stale(tree.path()));
    assert_eq!(tree.read(MANIFEST_PATH), "{}");
}

#[test]
fn a_change_is_written() {
    let tree = Tree::new("rewrite");
    let path = tree.path().join("routes.rs").to_string_lossy().to_string();

    write_if_changed(&path, "one\n");
    write_if_changed(&path, "two\n");
    assert_eq!(tree.read("routes.rs"), "two\n");
}

/// The manifest lives in `.rahti/`, which no one creates by hand.
#[test]
fn the_directories_above_a_new_file_are_created() {
    let tree = Tree::new("mkdir");
    let path = tree
        .path()
        .join(".rahti/manifest.json")
        .to_string_lossy()
        .to_string();

    write_if_changed(&path, "{}\n");
    assert_eq!(tree.read(".rahti/manifest.json"), "{}\n");
}

/// The memo answers without rustfmt only while both halves hold: `codegen`
/// produced the same text, and the file is still what rustfmt made of it.
#[test]
fn a_generated_file_is_formatted_again_only_when_its_source_or_the_file_changed() {
    let tree = Tree::new("format-memo");
    let out_dir = tree.path().join("out");
    let file = tree.path().join("routes.rs");
    let path = file.to_string_lossy().to_string();

    let memo = FormatMemo::at(&out_dir, &path, "fn  a ( ) { }\n");
    assert!(!memo.still_holds(), "nothing is remembered yet");

    fs::write(&file, "fn a() {}\n").unwrap();
    memo.record("fn a() {}\n");
    assert!(FormatMemo::at(&out_dir, &path, "fn  a ( ) { }\n").still_holds());

    // `codegen` produced something else: a route was added.
    assert!(!FormatMemo::at(&out_dir, &path, "fn  b ( ) { }\n").still_holds());

    // The file was edited by hand, or reformatted with other settings.
    fs::write(&file, "fn a() {} // edited\n").unwrap();
    assert!(!FormatMemo::at(&out_dir, &path, "fn  a ( ) { }\n").still_holds());

    // The file is gone.
    fs::remove_file(&file).unwrap();
    assert!(!FormatMemo::at(&out_dir, &path, "fn  a ( ) { }\n").still_holds());

    // Another generated file has a memo of its own.
    let other = tree.path().join("mod.rs").to_string_lossy().to_string();
    assert!(!FormatMemo::at(&out_dir, &other, "fn  a ( ) { }\n").still_holds());
}

#[test]
fn a2a_reserves_its_paths_only_when_enabled() {
    assert!(!parse_config("{}").a2a);
    assert!(parse_config(r#"{"a2a":true}"#).a2a);
    for (path, root) in [
        ("a2a/page.rs", "reserved-a2a"),
        (".well-known/agent-card.json/page.rs", "reserved-a2a-card"),
    ] {
        let tree = Tree::new(root);
        tree.layout("layout.rs").page(path);
        let scan = scanner::scan(tree.path());
        check_reserved_routes(&scan.entries, false, false);
        assert!(
            std::panic::catch_unwind(|| check_reserved_routes(&scan.entries, false, true)).is_err()
        );
    }
}

/// With localization on, a page's `cache()` applies only under a root
/// `[locale]` segment: elsewhere every request negotiates its language and
/// bypasses the cache, and the page is named with the line of `cache`.
#[test]
fn a_cache_that_localization_bypasses_is_named() {
    const CACHED: &str =
        "pub async fn page() -> Html { todo!() }\npub fn cache() -> PageCache { todo!() }";
    let tree = Tree::new("never-cached");
    tree.file(
        "rahti.config.json",
        r#"{"i18n":{"locales":["en"],"default":"en"}}"#,
    )
    .file("src/app/news/page.rs", CACHED)
    .file("src/app/[locale]/feed/page.rs", CACHED)
    .page("src/app/plain/page.rs");
    assert_eq!(
        pages_never_cached(tree.path()),
        [("src/app/news/page.rs".to_string(), 2)]
    );

    let tree = Tree::new("cached-without-i18n");
    tree.file("rahti.config.json", "{}")
        .file("src/app/news/page.rs", CACHED);
    assert!(pages_never_cached(tree.path()).is_empty());
}
