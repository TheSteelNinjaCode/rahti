use std::fs;
use std::path::Path;

use super::*;

#[test]
fn a_code_is_answered_with_its_meaning_and_where_to_read() {
    let answer = lookup("RAHTI_QUOTED_HANDLER");
    assert_eq!(answer["found"], true);
    assert_eq!(answer["code"], "RAHTI_QUOTED_HANDLER");
    assert_eq!(
        answer["wrong"],
        "<button onclick=\"save()\">\"Save\"</button>"
    );
    assert_eq!(
        answer["right"],
        "<button onclick={save()}>\"Save\"</button>"
    );
    assert_eq!(answer["document"], "docs/conventions/pulsepoint.md");
    assert_eq!(answer["section"], "Events");
    assert_eq!(answer["docs"], "cargo rahti docs Events --in pulsepoint");

    // The code is found however it was copied out of a message.
    assert_eq!(lookup("quoted_handler")["code"], "RAHTI_QUOTED_HANDLER");
}

#[test]
fn an_unknown_code_is_answered_with_the_ones_there_are() {
    let answer = lookup("RAHTI_NOPE");
    assert_eq!(answer["found"], false);
    let codes = answer["codes"].as_array().expect("the codes");
    assert_eq!(codes.len(), ENTRIES.len());
    assert!(codes.iter().any(|code| code == "RAHTI_UNKNOWN_NAME"));
}

#[test]
fn the_list_names_every_code_once() {
    let list = list();
    assert_eq!(list.lines().count(), ENTRIES.len());
    for entry in ENTRIES {
        assert!(
            list.lines().any(|line| line.starts_with(entry.code)),
            "{} is not listed",
            entry.code
        );
    }
}

/// An entry points at a section, and the section has to be there: the
/// documents are what the reader opens next.
#[test]
fn every_entry_points_at_a_section_that_exists() {
    let conventions = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/conventions");
    for entry in ENTRIES {
        let path = conventions.join(entry.document);
        let markdown = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {}: {error}", entry.code, path.display()));
        let stem = entry.document.trim_end_matches(".md");
        let found = crate::conventions::sections(stem, &markdown)
            .iter()
            .any(|section| section.heading == entry.section);
        assert!(
            found,
            "{} points at \"{}\" in {}, which has no such heading",
            entry.code, entry.section, entry.document
        );
    }
}

/// A code met in an error is searched for, so the document an entry points
/// at names the code: `cargo rahti docs <CODE>` then finds the rule.
#[test]
fn every_code_is_named_in_the_document_it_points_at() {
    let conventions = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/conventions");
    for entry in ENTRIES {
        let path = conventions.join(entry.document);
        let markdown = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {}: {error}", entry.code, path.display()));
        assert!(
            markdown.contains(entry.code),
            "{} points at {}, which never names it",
            entry.code,
            entry.document
        );
    }
}
