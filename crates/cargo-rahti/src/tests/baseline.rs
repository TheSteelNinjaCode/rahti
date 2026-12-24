use super::*;

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-baseline-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(root.join("src/app/page.rs"), "fn page() {}").unwrap();
    fs::write(root.join("src/routes.rs"), "// generated").unwrap();
    fs::write(root.join("Cargo.toml"), "[package]").unwrap();
    root
}

fn names(root: &Path, mut paths: Vec<PathBuf>) -> Vec<String> {
    paths.sort();
    paths.iter().map(|path| name(root, path)).collect()
}

#[test]
fn a_recorded_capture_reads_back_with_its_server() {
    let root = project("record");
    assert!(read(&root).is_none());
    capture(&root).record(&root, "boot-7", &[]);
    let baseline = read(&root).expect("the record");
    assert_eq!(baseline.boot, "boot-7");
    assert_eq!(
        baseline
            .sources
            .get(&root.join("src/app/page.rs"))
            .map(String::as_str),
        Some("fn page() {}")
    );
}

/// A Rust file is edited when its text differs, whenever it was written;
/// another file when it was written after the source was read; a file the
/// build writes never.
#[test]
fn edited_files_are_told_from_the_record() {
    let root = project("edited");
    let watched = Watched::of(&root, &[]);
    let mut taken = capture(&root);
    // Read a while ago, so the files written below are newer on any clock.
    taken.at -= Duration::from_secs(60);
    fs::write(root.join("src/app/page.rs"), "fn page() {}").unwrap();
    taken.record(&root, "boot-1", &[]);
    let baseline = read(&root).unwrap();
    assert_eq!(
        names(&root, baseline.edited(&root, &watched)),
        ["Cargo.toml"]
    );

    let mut taken = capture(&root);
    taken.at += Duration::from_secs(60);
    taken.record(&root, "boot-1", &[]);
    let baseline = read(&root).unwrap();
    assert!(baseline.edited(&root, &watched).is_empty());

    fs::write(root.join("src/app/page.rs"), "fn page() { }").unwrap();
    fs::write(root.join("src/app/new.rs"), "fn new() {}").unwrap();
    fs::write(root.join("src/routes.rs"), "// generated again").unwrap();
    assert_eq!(
        names(&root, baseline.edited(&root, &watched)),
        ["src/app/new.rs", "src/app/page.rs"]
    );

    fs::remove_file(root.join("src/app/page.rs")).unwrap();
    assert_eq!(
        names(&root, baseline.edited(&root, &watched)),
        ["src/app/new.rs", "src/app/page.rs"]
    );
}
