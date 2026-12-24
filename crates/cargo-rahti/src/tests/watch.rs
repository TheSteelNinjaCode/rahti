use super::*;

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-watch-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::create_dir_all(root.join("src/components/ui")).unwrap();
    fs::create_dir_all(root.join("public/css")).unwrap();
    fs::write(root.join("rahti.config.json"), "{}").unwrap();
    fs::write(root.join("Cargo.toml"), "").unwrap();
    fs::write(root.join("src/app/page.rs"), "one").unwrap();
    fs::write(root.join("src/routes.rs"), "").unwrap();
    fs::write(root.join("src/components/ui/mod.rs"), "").unwrap();
    fs::write(root.join("public/css/styles.css"), "").unwrap();
    root
}

#[test]
fn an_edit_an_added_file_and_a_removed_file_are_each_a_change() {
    let root = project("changes");
    let watched = Watched::of(&root, &[]);
    let before = watched.snapshot();

    fs::write(root.join("src/app/page.rs"), "a longer page").unwrap();
    fs::write(root.join("src/app/layout.rs"), "").unwrap();
    fs::remove_file(root.join("Cargo.toml")).unwrap();
    let after = watched.snapshot();

    let mut found = changed(&before, &after);
    found.sort();
    assert_eq!(
        found,
        [
            root.join("Cargo.toml"),
            root.join("src/app/layout.rs"),
            root.join("src/app/page.rs"),
        ]
    );
    assert!(changed(&after, &watched.snapshot()).is_empty());
}

/// The running server serves `public/` as it is, with no build.
#[test]
fn the_public_directory_is_not_watched() {
    let root = project("public");
    let watched = Watched::of(&root, &[]);
    let before = watched.snapshot();
    fs::write(root.join("public/css/styles.css"), "body { margin: 0 }").unwrap();
    assert!(changed(&before, &watched.snapshot()).is_empty());
}

/// The catalogs are embedded by the build, from the directory the project
/// configures.
#[test]
fn the_configured_translation_catalogs_are_watched() {
    let root = project("catalogs");
    fs::write(
        root.join("rahti.config.json"),
        r#"{"i18n": {"dir": "words"}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("words/en")).unwrap();
    let watched = Watched::of(&root, &[]);
    let before = watched.snapshot();
    fs::write(root.join("words/en/main.ftl"), "hello = Hello").unwrap();
    assert_eq!(
        changed(&before, &watched.snapshot()),
        [root.join("words/en/main.ftl")]
    );
}

/// A project that names no directory keeps its catalogs in `lang`.
#[test]
fn the_default_translation_catalogs_are_watched() {
    let root = project("default-catalogs");
    fs::write(
        root.join("rahti.config.json"),
        r#"{"i18n": {"locales": ["en"], "default": "en"}}"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("lang/en")).unwrap();
    let watched = Watched::of(&root, &[]);
    let before = watched.snapshot();
    fs::write(root.join("lang/en/main.ftl"), "hello = Hello").unwrap();
    assert_eq!(
        changed(&before, &watched.snapshot()),
        [root.join("lang/en/main.ftl")]
    );
}

/// A workspace builds the server from every member, so each is watched.
#[test]
fn another_package_of_the_workspace_is_watched() {
    let root = project("members");
    let member = root.join("crates/kit");
    fs::create_dir_all(member.join("src")).unwrap();
    let watched = Watched::of(&root, std::slice::from_ref(&member));
    let before = watched.snapshot();
    fs::write(member.join("src/lib.rs"), "pub fn kit() {}").unwrap();
    assert_eq!(
        changed(&before, &watched.snapshot()),
        [member.join("src/lib.rs")]
    );
}

/// The build rewrites the router and the module lists. Those are taken as
/// seen, and an edit made while the build ran still stands out.
#[test]
fn what_the_build_wrote_is_not_an_edit_and_what_a_person_wrote_is() {
    let root = project("generated");
    let watched = Watched::of(&root, &[]);
    let mut seen = watched.snapshot();

    fs::write(root.join("src/routes.rs"), "// generated again").unwrap();
    fs::write(root.join("src/components/ui/mod.rs"), "pub mod card;").unwrap();
    fs::write(root.join("src/app/page.rs"), "edited during the build").unwrap();
    watched.absorb_generated(&mut seen);

    assert_eq!(
        changed(&seen, &watched.snapshot()),
        [root.join("src/app/page.rs")]
    );
}

#[test]
fn only_the_projects_own_generated_files_are_generated() {
    let root = project("which");
    let watched = Watched::of(&root, &[]);
    for generated in [
        "src/routes.rs",
        "src/components/mod.rs",
        "src/components/ui/mod.rs",
        "src/models/mod.rs",
        "src/migrations/mod.rs",
    ] {
        assert!(watched.is_generated(&root.join(generated)), "{generated}");
    }
    for written in [
        "src/app/page.rs",
        "src/app/mod.rs",
        "src/components/ui/card.rs",
        "crates/kit/src/routes.rs",
    ] {
        assert!(!watched.is_generated(&root.join(written)), "{written}");
    }
}

#[test]
fn the_changed_files_are_named_from_the_project_root() {
    let root = project("listed");
    let watched = Watched::of(&root, &[]);
    let files: Vec<PathBuf> = ["src/a.rs", "src/b.rs", "src/c.rs", "src/d.rs", "src/e.rs"]
        .iter()
        .map(|file| root.join(file))
        .collect();
    assert_eq!(watched.listed(&files[..1]), "src/a.rs");
    assert_eq!(
        watched.listed(&files),
        "src/a.rs, src/b.rs, src/c.rs and 2 more"
    );
}

#[test]
fn the_environment_file_is_watched_and_known() {
    let root = project("environment");
    let watched = Watched::of(&root, &[]);
    let before = watched.snapshot();
    fs::write(root.join(".env"), "APP_TIMEZONE=UTC").unwrap();
    let found = changed(&before, &watched.snapshot());
    assert_eq!(found, [root.join(".env")]);
    assert!(watched.is_environment(&found[0]));
    assert!(!watched.is_environment(&root.join("src/app/page.rs")));
}
