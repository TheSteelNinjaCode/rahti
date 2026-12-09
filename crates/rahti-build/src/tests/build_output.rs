use super::*;

const OLD: Duration = Duration::from_secs(10 * 24 * 60 * 60);

/// A project whose `target/` cargo has marked, with one `debug` profile.
fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-output-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::write(
        root.join("target").join(CARGO_TAG),
        "Signature: 8a477f597d28d172789f06886806bc55",
    )
    .unwrap();
    fs::write(root.join("target/debug").join(PROFILE_LOCK), "").unwrap();
    root
}

/// One file of `bytes` under `target/`, last written `age` ago.
fn file(root: &Path, path: &str, bytes: usize, age: Duration) {
    let path = root.join("target").join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, vec![0_u8; bytes]).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
}

fn exists(root: &Path, path: &str) -> bool {
    root.join("target").join(path).exists()
}

#[test]
fn a_variant_nothing_wrote_for_the_keep_time_is_removed() {
    let root = project("stale");
    file(
        &root,
        "debug/build/app/00000000000000aa/out/libapp.rlib",
        100,
        OLD,
    );
    file(
        &root,
        "debug/build/app/00000000000000bb/out/libapp.rlib",
        40,
        Duration::ZERO,
    );
    file(
        &root,
        "debug/incremental/app-1x2y3z/s-old/query-cache.bin",
        60,
        OLD,
    );
    file(
        &root,
        "debug/incremental/app-9a8b7c/s-new/query-cache.bin",
        30,
        Duration::ZERO,
    );

    let report = sweep(&root, KEEP, &HashSet::new(), true);

    assert!(!exists(&root, "debug/build/app/00000000000000aa"));
    assert!(exists(&root, "debug/build/app/00000000000000bb"));
    assert!(!exists(&root, "debug/incremental/app-1x2y3z"));
    assert!(exists(&root, "debug/incremental/app-9a8b7c"));
    assert_eq!(report["removedBytes"], 160, "{report}");
    assert_eq!(report["removedDirectories"], 2, "{report}");
    assert_eq!(report["bytes"], 70 + 43, "{report}");
    assert_eq!(report["staleBytes"], 0, "{report}");
    assert_eq!(report["directories"][0]["path"], "target", "{report}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_variant_the_build_just_used_is_kept_however_old() {
    let root = project("live");
    file(
        &root,
        "debug/build/serde/00000000000000cc/out/libserde.rlib",
        100,
        OLD,
    );
    file(
        &root,
        "debug/build/serde/00000000000000dd/out/libserde.rlib",
        100,
        OLD,
    );

    let mut live = HashSet::new();
    note_live(
        r#"{"reason":"compiler-artifact","filenames":["C:\\app\\target\\debug\\build\\serde\\00000000000000cc\\out\\libserde.rlib"]}"#,
        &mut live,
    );
    sweep(&root, KEEP, &live, true);

    assert!(exists(&root, "debug/build/serde/00000000000000cc"));
    assert!(!exists(&root, "debug/build/serde/00000000000000dd"));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_build_script_run_is_live_through_its_out_dir() {
    let mut live = HashSet::new();
    note_live(
        r#"{"reason":"build-script-executed","out_dir":"/app/target/debug/build/app/0123456789abcdef/out"}"#,
        &mut live,
    );
    note_live(r#"{"reason":"build-finished","success":true}"#, &mut live);
    note_live("warning: not json \"compiler-artifact\"", &mut live);
    assert_eq!(live, HashSet::from(["0123456789abcdef".to_string()]));
}

#[test]
fn a_dry_run_measures_and_removes_nothing() {
    let root = project("dry");
    file(
        &root,
        "debug/build/app/00000000000000aa/out/libapp.rlib",
        100,
        OLD,
    );

    let report = sweep(&root, KEEP, &HashSet::new(), false);

    assert!(exists(&root, "debug/build/app/00000000000000aa"));
    assert_eq!(report["staleBytes"], 100, "{report}");
    assert_eq!(report["staleDirectories"], 1, "{report}");
    assert_eq!(report["removedBytes"], 0, "{report}");
    assert!(!root.join(REPORT_PATH).exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn only_cargo_variants_and_incremental_caches_are_removed() {
    let root = project("scope");
    // Not a variant name, not under a package, and outside any profile.
    file(&root, "debug/build/app/notes/keep.txt", 10, OLD);
    file(&root, "debug/app.exe", 10, OLD);
    file(&root, "debug/examples/demo.exe", 10, OLD);
    file(&root, "doc/index.html", 10, OLD);
    // A profile below an editor's directory and a target tuple is swept too.
    fs::create_dir_all(root.join("target/rust-analyzer/x86_64-pc-windows-msvc/debug")).unwrap();
    fs::write(
        root.join("target/rust-analyzer/x86_64-pc-windows-msvc/debug")
            .join(PROFILE_LOCK),
        "",
    )
    .unwrap();
    file(
        &root,
        "rust-analyzer/x86_64-pc-windows-msvc/debug/build/app/00000000000000ee/out/a.rmeta",
        10,
        OLD,
    );

    sweep(&root, KEEP, &HashSet::new(), true);

    assert!(exists(&root, "debug/build/app/notes/keep.txt"));
    assert!(exists(&root, "debug/app.exe"));
    assert!(exists(&root, "debug/examples/demo.exe"));
    assert!(exists(&root, "doc/index.html"));
    assert!(!exists(
        &root,
        "rust-analyzer/x86_64-pc-windows-msvc/debug/build/app"
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_directory_cargo_did_not_mark_is_left_alone() {
    let root = project("unmarked");
    file(
        &root,
        "debug/build/app/00000000000000aa/out/libapp.rlib",
        100,
        OLD,
    );
    fs::remove_file(root.join("target").join(CARGO_TAG)).unwrap();

    let report = sweep(&root, KEEP, &HashSet::new(), true);

    assert!(exists(&root, "debug/build/app/00000000000000aa"));
    assert_eq!(report["bytes"], 0, "{report}");
    assert_eq!(report["directories"], json!([]), "{report}");
    assert_eq!(report["unrecognized"], json!(["target"]), "{report}");
    let _ = fs::remove_dir_all(root);
}

/// Cargo writes `CACHEDIR.TAG` once, when it creates `target/`, and rewrites
/// `.rustc_info.json` on every build: a directory whose tag was removed by
/// hand is still cargo's.
#[test]
fn a_directory_cargo_still_builds_into_is_swept_without_its_tag() {
    let root = project("untagged");
    file(
        &root,
        "debug/build/app/00000000000000aa/out/libapp.rlib",
        100,
        OLD,
    );
    fs::remove_file(root.join("target").join(CARGO_TAG)).unwrap();
    fs::write(root.join("target").join(RUSTC_INFO), "{}").unwrap();

    let report = sweep(&root, KEEP, &HashSet::new(), true);

    assert!(!exists(&root, "debug/build/app/00000000000000aa"));
    assert_eq!(report["removedBytes"], 100, "{report}");
    assert_eq!(report["directories"][0]["path"], "target", "{report}");
    assert_eq!(report["unrecognized"], json!([]), "{report}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn the_recorded_sweep_is_what_status_reads() {
    let root = project("report");
    assert_eq!(report(&root)["status"], "unmeasured");

    file(
        &root,
        "debug/build/app/00000000000000aa/out/libapp.rlib",
        100,
        OLD,
    );
    let swept = sweep(&root, KEEP, &HashSet::new(), true);

    assert_eq!(report(&root), swept);
    assert_eq!(swept["status"], "measured");
    assert_eq!(swept["keepDays"], 3);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn sizes_read_in_binary_units() {
    assert_eq!(human(512), "512 B");
    assert_eq!(human(1536), "1.5 KiB");
    assert_eq!(human(333 * 1024 * 1024 * 1024), "333.0 GiB");
    assert_eq!(human(5 * 1024 * 1024 * 1024 * 1024), "5.0 TiB");
}

const LOCK: &str = "version = 4\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.229\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n";

/// A dependency file as cargo writes one for a registry crate.
fn dep_info(root: &Path, unit: &str, package: &str) {
    let path = root.join("target").join(unit).join("out/lib.d");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        path,
        format!(
            "C:\\app\\target\\debug\\lib.rlib: C:\\Users\\me\\.cargo\\registry\\src\\index.crates.io-1949cf8c6b5b557f\\{package}\\src\\lib.rs\n"
        ),
    )
    .unwrap();
}

/// A variant built from a version the lock file no longer names can never be
/// used again, so it goes however recently it was written.
#[test]
fn a_variant_of_a_replaced_version_is_removed_at_any_age() {
    let root = project("replaced");
    fs::write(root.join("Cargo.lock"), LOCK).unwrap();
    let fresh = Duration::from_secs(60);
    let old = "debug/build/serde/00000000000000a1";
    let current = "debug/build/serde/00000000000000a2";
    let path_built = "debug/build/app/00000000000000a3";
    file(&root, &format!("{old}/out/libserde.rlib"), 4000, fresh);
    dep_info(&root, old, "serde-1.0.200");
    file(&root, &format!("{current}/out/libserde.rlib"), 500, fresh);
    dep_info(&root, current, "serde-1.0.229");
    file(&root, &format!("{path_built}/out/libapp.rlib"), 300, fresh);

    let dry = sweep(&root, KEEP, &HashSet::new(), false);
    assert!(dry["replacedBytes"].as_u64().unwrap() >= 4000, "{dry}");
    assert_eq!(dry["replacedDirectories"], 1);
    assert_eq!(dry["replacedVersions"], json!(["serde 1.0.200"]));
    assert_eq!(dry["staleBytes"], 0);
    assert!(exists(&root, old), "a dry run removes nothing");

    let swept = sweep(&root, KEEP, &HashSet::new(), true);
    assert!(!exists(&root, old));
    assert!(exists(&root, current));
    assert!(exists(&root, path_built));
    assert_eq!(swept["removedReplacedDirectories"], 1);
    assert_eq!(swept["removedDirectories"], 1);
    assert_eq!(swept["replacedBytes"], 0);
    assert_eq!(swept["replacedVersions"], json!(["serde 1.0.200"]));
    let _ = fs::remove_dir_all(root);
}

/// The build that just ran is using what it reported, and a project with no
/// lock file has no replaced versions to speak of.
#[test]
fn a_live_variant_and_a_project_without_a_lock_are_left_alone() {
    let root = project("replaced-live");
    let fresh = Duration::from_secs(60);
    let unit = "debug/build/serde/00000000000000b1";
    file(&root, &format!("{unit}/out/libserde.rlib"), 4000, fresh);
    dep_info(&root, unit, "serde-1.0.200");

    sweep(&root, KEEP, &HashSet::new(), true);
    assert!(exists(&root, unit), "no lock file, so nothing is replaced");

    fs::write(root.join("Cargo.lock"), LOCK).unwrap();
    let live = HashSet::from(["00000000000000b1".to_string()]);
    sweep(&root, KEEP, &live, true);
    assert!(exists(&root, unit), "the build reported it");

    sweep(&root, KEEP, &HashSet::new(), true);
    assert!(!exists(&root, unit));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_lock_file_and_a_dependency_file_are_read_for_versions() {
    let locked = parse_lock(LOCK);
    assert!(locked.contains("serde-1.0.229"));
    assert!(locked.contains("app-0.1.0"));
    assert_eq!(locked.len(), 2);

    assert_eq!(
        registry_package(
            "/home/me/.cargo/registry/src/index.crates.io-6f17d22bba15001f/tokio-util-0.7.1/src/lib.rs:"
        ),
        Some("tokio-util-0.7.1")
    );
    assert_eq!(registry_package("target/debug/app.d: src/main.rs"), None);
}

/// The note is said past the limit and names the command that helps; under
/// the limit, and with the limit at zero, nothing is said.
#[test]
fn a_build_output_past_the_limit_earns_a_note() {
    let gib = 1024_u64 * 1024 * 1024;
    let measured = json!({
        "status": "measured",
        "bytes": 11 * gib + 800 * 1024 * 1024,
        "replacedBytes": 7 * gib + 200 * 1024 * 1024,
        "staleBytes": 0,
        "keepDays": 3,
        "directories": [{ "path": "target" }],
    });
    let said = note(&measured, WARN_BYTES).unwrap();
    assert_eq!(said["code"], "build-output");
    assert_eq!(
        said["message"],
        "target/ is 11.8 GiB; 7.2 GiB is from replaced versions"
    );
    assert_eq!(said["next"], "cargo rahti clean");

    assert_eq!(note(&measured, 12 * gib), None);
    assert_eq!(note(&measured, 0), None);
    assert_eq!(note(&json!({ "status": "unmeasured" }), 1), None);

    // Nothing a sweep would remove: the next step is not a sweep.
    let lean = json!({ "status": "measured", "bytes": 9 * gib, "directories": [] });
    let said = note(&lean, WARN_BYTES).unwrap();
    assert_eq!(said["message"], "the build output is 9.0 GiB");
    assert!(
        said["next"].as_str().unwrap().contains("warnAtGiB"),
        "{said}"
    );
}

#[test]
fn the_limit_is_read_from_the_project_configuration() {
    let root = project("limit");
    assert_eq!(warn_bytes(&root), WARN_BYTES);
    fs::write(
        root.join("rahti.config.json"),
        r#"{ "buildOutput": { "warnAtGiB": 60 } }"#,
    )
    .unwrap();
    assert_eq!(warn_bytes(&root), 60 * 1024 * 1024 * 1024);
    fs::write(
        root.join("rahti.config.json"),
        r#"{ "buildOutput": { "warnAtGiB": 0 } }"#,
    )
    .unwrap();
    assert_eq!(warn_bytes(&root), 0);
    let _ = fs::remove_dir_all(root);
}
