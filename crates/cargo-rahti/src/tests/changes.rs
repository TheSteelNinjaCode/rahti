use super::*;
use crate::templates as t;

/// The lines that call `old_form(`.
fn calls_old_form(source: &str) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("old_form("))
        .map(|(at, _)| at + 1)
        .collect()
}

fn reads_the_project(root: &Path) -> Vec<String> {
    if root.join("public/js/main.js").is_file() {
        vec!["public/js/main.js:1".to_string()]
    } else {
        Vec::new()
    }
}

/// A table shaped as `BREAKING` is: newest first, one entry of each kind.
const TABLE: &[Change] = &[
    Change {
        version: "1.3.0",
        title: "`cargo rahti status` exits 1 on a page that reported an error",
        now: "Load the page and read what it reported.",
        document: "diagnostics.md",
        section: "Outcome",
        uses: Uses::Elsewhere("`cargo rahti status`, after the pages are loaded"),
    },
    Change {
        version: "1.2.0",
        title: "`main.js` is read as a whole",
        now: "Keep the mount call in `main.js`.",
        document: "pulsepoint.md",
        section: "Role in Rahti",
        uses: Uses::Project(reads_the_project),
    },
    Change {
        version: "1.2.0",
        title: "`old_form()` is written `new_form()`",
        now: "Write `new_form()`.",
        document: "rendering-and-components.md",
        section: "Components",
        uses: Uses::Lines(calls_old_form),
    },
];

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-changes-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/components")).unwrap();
    root
}

#[test]
fn a_project_crosses_the_releases_after_its_own_and_up_to_this_one() {
    let versions = |from: &str, to: &str| -> Vec<&str> {
        crossed(TABLE, from, to)
            .iter()
            .map(|change| change.version)
            .collect()
    };
    assert!(versions("1.2.0", "1.2.0").is_empty());
    assert_eq!(versions("1.1.0", "1.2.0"), ["1.2.0", "1.2.0"]);
    assert_eq!(versions("1.2.0", "1.3.0"), ["1.3.0"]);
    assert!(versions("1.3.0", "1.9.0").is_empty());
    // `1.9.0` is earlier than `1.10.0`: versions compare as numbers.
    assert_eq!(versions("0.9.0", "0.10.0"), Vec::<&str>::new());
    assert_eq!(versions("1.1.9", "1.2.10").len(), 2);
    // A project that records no version is told everything.
    assert_eq!(versions("an unknown version", "9.9.9").len(), TABLE.len());
    // A tool whose own version does not read as one reports nothing.
    assert!(versions("1.0.0", "a build").is_empty());
}

/// The report names the file and line, what to write, and where to read.
#[test]
fn an_upgrade_names_each_file_that_uses_a_changed_construct() {
    let root = project("report");
    fs::write(
        root.join("src/components/date_input.rs"),
        "fn a() {\n    old_form();\n}\nfn b() { old_form(); }\n",
    )
    .unwrap();
    fs::write(root.join("src/components/plain.rs"), "fn x() {}").unwrap();

    let said = report_of(TABLE, &root, "1.1.0", "1.3.0");
    assert!(
        said.contains("Changes to act on since cargo-rahti 1.1.0:"),
        "{said}"
    );
    assert!(
        said.contains("  1.2.0  `old_form()` is written `new_form()`.\n"),
        "{said}"
    );
    assert!(
        said.contains(
            "    Used in: src/components/date_input.rs:2\n             src/components/date_input.rs:4\n"
        ),
        "{said}"
    );
    assert!(said.contains("    Now: Write `new_form()`.\n"), "{said}");
    assert!(
        said.contains("    Read: \"Components\" in docs/conventions/rendering-and-components.md"),
        "{said}"
    );
    assert!(said.contains("docs/conventions/stability.md"), "{said}");
    assert!(!said.contains("changelog"), "{said}");
    // A change the project does not use still says so, and one that is not
    // in source says where it is met, so no entry is left looking unsearched.
    assert!(
        said.contains("    Used in: no file of this project.\n"),
        "{said}"
    );
    assert!(
        said.contains("    Not in source: `cargo rahti status`, after the pages are loaded.\n"),
        "{said}"
    );
    for entry in said
        .split("\n\n")
        .filter(|entry| entry.contains("    Now: "))
    {
        assert!(
            entry.contains("    Used in: ") || entry.contains("    Not in source: "),
            "{entry}"
        );
    }

    // A change found by reading the project names the place it found.
    fs::create_dir_all(root.join("public/js")).unwrap();
    fs::write(root.join("public/js/main.js"), "pp.mount();\n").unwrap();
    let said = report_of(TABLE, &root, "1.1.0", "1.2.0");
    assert!(
        said.contains("    Used in: public/js/main.js:1\n"),
        "{said}"
    );
    assert!(!said.contains("1.3.0"), "{said}");

    // A project that records no version is told what it is measured against.
    let said = report_of(TABLE, &root, "", "1.3.0");
    assert!(
        said.contains("Changes to act on up to cargo-rahti 1.3.0:"),
        "{said}"
    );

    assert_eq!(report_of(TABLE, &root, "1.3.0", "1.3.0"), "");
    let _ = fs::remove_dir_all(root);
}

/// A project crosses nothing the table does not hold, and `upgrade` then
/// prints nothing.
#[test]
fn a_project_that_crosses_no_change_is_told_nothing() {
    let root = project("quiet");
    assert_eq!(report_of(&[], &root, "0.0.1", "9.9.9"), "");
    assert_eq!(
        report(&root, env!("CARGO_PKG_VERSION"), env!("CARGO_PKG_VERSION")),
        ""
    );
    let _ = fs::remove_dir_all(root);
}

fn shipped(document: &str) -> &'static str {
    t::CORE_DOCS
        .iter()
        .find(|(name, _)| *name == document)
        .map(|(_, text)| *text)
        .unwrap_or_else(|| panic!("{document} is not a shipped document"))
}

/// Every entry is in the changelog under its release, in the same words, and
/// points at a heading that exists.
#[test]
fn every_change_is_in_the_changelog_and_names_a_real_section() {
    let changelog = include_str!("../../../../docs/conventions/changelog.md");
    for change in BREAKING {
        let release = changelog
            .split("\n## ")
            .find(|release| release.starts_with(change.version))
            .unwrap_or_else(|| panic!("changelog.md has no `## {}`", change.version));
        assert!(
            release.contains("### Breaking"),
            "{} has no Breaking section",
            change.version
        );
        let flat = release.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains(change.title),
            "changelog.md, {}: missing `{}`",
            change.version,
            change.title
        );
        let document = shipped(change.document);
        assert!(
            document
                .lines()
                .any(|line| line.trim_start_matches('#').trim() == change.section
                    && line.starts_with('#')),
            "{} has no heading `{}`",
            change.document,
            change.section
        );
    }
}

/// The test table names headings that exist, as an entry must.
#[test]
fn the_sections_a_change_names_are_found_by_their_heading() {
    for change in TABLE {
        assert!(
            shipped(change.document)
                .lines()
                .any(|line| line.starts_with('#')
                    && line.trim_start_matches('#').trim() == change.section),
            "{} has no heading `{}`",
            change.document,
            change.section
        );
    }
}

#[test]
fn changes_are_listed_newest_first() {
    for table in [BREAKING, TABLE] {
        let versions: Vec<_> = table.iter().map(|change| parse(change.version)).collect();
        assert!(versions.iter().all(Option::is_some));
        assert!(versions.windows(2).all(|pair| pair[0] >= pair[1]));
    }
}
