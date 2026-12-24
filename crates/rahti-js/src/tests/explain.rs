use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::*;

/// Every `.rs` file under `dir` that is not a test.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs")
            && path.file_name().is_some_and(|name| name != "tests.rs")
        {
            out.push(path);
        }
    }
}

/// The crates whose messages reach an application's compiler output.
fn emitting_sources() -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for name in [
        "rahti-js",
        "rahti-macros",
        "rahti",
        "rahti-build",
        "rahti-mcp",
    ] {
        sources(&crates.join(name).join("src"), &mut files);
    }
    files
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).unwrap();
            (path, text)
        })
        .collect()
}

/// The codes written after `marker` anywhere in `text`.
fn codes_after<'t>(text: &'t str, marker: &str, out: &mut BTreeSet<&'t str>) {
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        rest = &rest[at + marker.len()..];
        let end = rest
            .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
            .unwrap_or(rest.len());
        if rest.starts_with("RAHTI_") && end > "RAHTI_".len() {
            out.insert(&rest[..end]);
        }
    }
}

#[test]
fn every_code_a_refusal_can_carry_has_an_entry() {
    let files = emitting_sources();
    let mut emitted = BTreeSet::new();
    for (path, text) in &files {
        // This file's own entries and examples are not refusals.
        if path.ends_with("explain.rs") {
            continue;
        }
        codes_after(text, "rahti[", &mut emitted);
        codes_after(text, "cargo rahti explain ", &mut emitted);
    }
    for default in [
        default::MARKUP,
        default::COMPONENT,
        default::RPC,
        default::JOB,
        default::SOCKET,
    ] {
        emitted.insert(default);
    }
    // Reported by `cargo rahti check`, which no compiler message carries.
    emitted.insert(check::DUPLICATE_CLIENT_CODE);
    emitted.insert(check::UNHANDLED_FIELD);
    assert!(emitted.len() > 40, "the scan found only {emitted:?}");

    let missing: Vec<&str> = emitted
        .iter()
        .copied()
        .filter(|code| entry(code).is_none())
        .collect();
    assert!(
        missing.is_empty(),
        "these codes are emitted and `cargo rahti explain` has no entry for them: {missing:?}"
    );

    // And nothing is explained that nothing emits.
    let unused: Vec<&str> = ENTRIES
        .iter()
        .map(|entry| entry.code)
        .filter(|code| !emitted.contains(code))
        .collect();
    assert!(unused.is_empty(), "entries nothing emits: {unused:?}");
}

/// The refusals an author is taught by are worded in `authoring.rs`, and
/// each names the rule it enforces: none leaves under the markup default.
#[test]
fn every_authoring_refusal_names_its_own_code() {
    for (path, text) in emitting_sources() {
        if path.ends_with("authoring.rs") {
            assert!(
                !text.contains("\"rahti: "),
                "{} words a refusal with no code: write `rahti[RAHTI_…]: `",
                path.display()
            );
        }
    }
}

#[test]
fn entries_are_complete_and_unique() {
    let mut seen = BTreeSet::new();
    for entry in ENTRIES {
        assert!(seen.insert(entry.code), "{} is listed twice", entry.code);
        assert!(entry.code.starts_with("RAHTI_"), "{}", entry.code);
        for (what, text) in [
            ("meaning", entry.meaning),
            ("wrong", entry.wrong),
            ("right", entry.right),
            ("document", entry.document),
            ("section", entry.section),
        ] {
            assert!(!text.trim().is_empty(), "{} has no {what}", entry.code);
        }
        assert_ne!(entry.wrong, entry.right, "{}", entry.code);
        assert!(entry.document.ends_with(".md"), "{}", entry.code);
    }
}

#[test]
fn a_refusal_leaves_with_its_code_and_the_command() {
    // A message that names its code keeps it.
    let named = coded(
        "rahti[RAHTI_SLOT]: children are the `children: Html` argument.",
        default::MARKUP,
    );
    assert!(named.starts_with("rahti[RAHTI_SLOT]: children"), "{named}");
    assert!(
        named.ends_with("\n  run: cargo rahti explain RAHTI_SLOT"),
        "{named}"
    );

    // One that names none is given the default of what refused it.
    let bare = coded("rahti: `<p>` is never closed", default::MARKUP);
    assert_eq!(
        bare,
        "rahti[RAHTI_MARKUP]: `<p>` is never closed\n  run: cargo rahti explain RAHTI_MARKUP"
    );

    // The command is written once.
    assert_eq!(coded(&bare, default::MARKUP), bare);
}

#[test]
fn a_code_is_read_from_a_message_and_looked_up_loosely() {
    assert_eq!(
        code_of("error: rahti[RAHTI_STATE_FIELD]: `row` has no field"),
        Some("RAHTI_STATE_FIELD")
    );
    assert_eq!(
        code_of("note: run: cargo rahti explain RAHTI_RENDER_JS"),
        Some("RAHTI_RENDER_JS")
    );
    assert_eq!(code_of("error[E0277]: the trait bound"), None);
    assert_eq!(code_of("RAHTI_DEV=1"), None);

    assert_eq!(entry("RAHTI_SLOT").map(|e| e.code), Some("RAHTI_SLOT"));
    assert_eq!(entry("slot").map(|e| e.code), Some("RAHTI_SLOT"));
    assert_eq!(entry(" rahti_slot ").map(|e| e.code), Some("RAHTI_SLOT"));
    assert!(entry("RAHTI_NO_SUCH_CODE").is_none());
}

#[test]
fn an_entry_reads_as_wrong_then_right_then_where() {
    let text = describe(entry("RAHTI_FOR_OFF_TEMPLATE").unwrap());
    let wrong = text.find("Wrong:").unwrap();
    let right = text.find("Right:").unwrap();
    assert!(wrong < right, "{text}");
    assert!(
        text.contains("    <li pp-for=\"task in tasks\">{task.title}</li>"),
        "{text}"
    );
    assert!(
        text.contains("Read \"Lists\" in docs/conventions/pulsepoint.md"),
        "{text}"
    );
    assert!(
        text.contains("cargo rahti docs Lists --in pulsepoint"),
        "{text}"
    );
}
