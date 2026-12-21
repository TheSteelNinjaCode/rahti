use std::{fs, path::Path, process::Command};

fn snapshot(root: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Option<Vec<u8>>> {
    let mut tree = std::collections::BTreeMap::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            tree.extend(snapshot(&path));
            tree.insert(path, None);
        } else {
            let bytes = fs::read(&path).unwrap();
            tree.insert(path, Some(bytes));
        }
    }
    tree
}

#[test]
fn generate_help_leaves_the_project_untouched() {
    let root = std::env::temp_dir().join(format!("rahti-help-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_cargo-rahti"))
            .current_dir(&root)
            .args(["rahti", "generate"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let usage = run(&["page", "--help"]);
    assert!(usage.contains("page <route>"));
    assert!(snapshot(&root).is_empty());
    fs::create_dir_all(root.join("src/tests")).unwrap();
    fs::write(root.join("src/tests/mod.rs"), "mod pages;\n").unwrap();
    fs::write(root.join("rahti.config.json"), "{}").unwrap();
    let before = snapshot(&root);
    for args in [
        &["--help"][..],
        &["page", "--help"],
        &["page", "-h"],
        &["component", "--help"],
        &["job", "--help"],
        &["page", "/notes", "--rpc", "-h"],
    ] {
        assert_eq!(run(args), usage);
        assert_eq!(snapshot(&root), before, "{args:?}");
    }
    run(&["page", "/dashboard/notes", "--rpc", "add_note"]);
    let page = fs::read_to_string(root.join("src/app/dashboard/notes/page.rs")).unwrap();
    assert!(page.contains("fn add_note("));
    assert!(root.join("src/tests/dashboard_notes.rs").is_file());
    assert!(
        fs::read_to_string(root.join("src/tests/mod.rs"))
            .unwrap()
            .contains("mod dashboard_notes;")
    );
    fs::remove_dir_all(root).unwrap();
}
