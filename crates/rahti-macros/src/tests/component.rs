//! Names, and the hash they are built from.
//!
//! These identifiers ship inside checked-in markup and in client code, so the
//! vectors below are golden: the same path has to hash the same on every
//! machine and every release. `rahti-build`'s `route.rs` reimplements this and
//! carries the same vectors — if one side moves, the two test suites disagree
//! and the client runtime stops finding its blocks.

use super::*;

// ------------------------------------------------------------------ hashing

#[test]
fn fnv1a32_matches_the_published_vectors() {
    // The reference vectors for FNV-1a, 32-bit.
    assert_eq!(fnv1a32(""), 0x811c_9dc5);
    assert_eq!(fnv1a32("a"), 0xe40c_292c);
    assert_eq!(fnv1a32("foobar"), 0xbf9c_f968);
}

#[test]
fn a_path_always_hashes_the_same() {
    assert_eq!(
        identifier("src/app/page.rs").unwrap(),
        format!("page_{:08x}", fnv1a32("page.rs"))
    );
    assert_eq!(
        identifier("src/app/users/page.rs").unwrap(),
        format!("page_{:08x}", fnv1a32("users/page.rs"))
    );
}

// -------------------------------------------------------- convention files

#[test]
fn every_convention_file_has_a_prefix() {
    assert!(identifier("src/app/page.rs").unwrap().starts_with("page_"));
    assert!(
        identifier("src/app/layout.rs")
            .unwrap()
            .starts_with("layout_")
    );
    assert!(
        identifier("src/app/error.rs")
            .unwrap()
            .starts_with("error_")
    );
    // `not-found` is not a legal identifier, so it is underscored.
    assert!(
        identifier("src/app/not-found.rs")
            .unwrap()
            .starts_with("not_found_")
    );
}

#[test]
fn every_name_is_a_javascript_identifier() {
    for file in [
        "src/app/page.rs",
        "src/app/layout.rs",
        "src/app/not-found.rs",
        "src/app/customers/[id]/page.rs",
        "src/app/docs/[[...slug]]/page.rs",
        "src/app/posts/[...id]/page.rs",
        "src/app/(marketing)/layout.rs",
    ] {
        let id = identifier(file).unwrap_or_else(|| panic!("{file} is a convention file"));
        assert!(is_valid_js_identifier(&id), "{file} -> {id}");
    }
}

/// Directory names carrying brackets and parentheses is exactly why the name
/// comes from a hash rather than from the path segments.
#[test]
fn bracketed_segments_produce_distinct_names() {
    let dynamic = identifier("src/app/customers/[id]/page.rs").unwrap();
    let literal = identifier("src/app/customers/id/page.rs").unwrap();
    assert_ne!(dynamic, literal);
}

#[test]
fn a_file_that_is_not_a_convention_has_no_name() {
    assert_eq!(identifier("src/app/helpers.rs"), None);
    assert_eq!(identifier("src/components/user_card.rs"), None);
    assert_eq!(identifier("src/main.rs"), None);
}

#[test]
fn native_tree_files_get_distinct_identifiers_from_app_routes() {
    let web = identifier("src/app/android/page.rs").unwrap();
    let native = identifier("src/native/android/page.rs").unwrap();
    assert!(native.starts_with("page_"));
    assert!(is_valid_js_identifier(&native));
    assert_ne!(web, native);
}

/// Spans report whatever path rustc was given, which is absolute on some
/// invocations and uses backslashes on Windows.
#[test]
fn the_name_does_not_depend_on_how_the_path_was_written() {
    let relative = identifier("src/app/users/page.rs").unwrap();
    assert_eq!(
        identifier("C:/work/proj/src/app/users/page.rs").unwrap(),
        relative
    );
    assert_eq!(
        identifier(r"C:\work\proj\src\app\users\page.rs").unwrap(),
        relative
    );
    assert_eq!(
        identifier("/home/ada/proj/src/app/users/page.rs").unwrap(),
        relative
    );
}

// ------------------------------------------------------------- components

/// A client component's definition is keyed by its file and function, since
/// one file may hold several.
#[test]
fn a_definition_is_keyed_by_file_and_function() {
    assert_eq!(
        definition_key("src/components/ui/dialog.rs", "DialogContent"),
        "src/components/ui/dialog.rs#DialogContent"
    );
    assert_ne!(
        definition_key("src/components/ui/dialog.rs", "Dialog"),
        definition_key("src/components/ui/dialog.rs", "DialogContent")
    );
}

#[test]
fn a_definition_key_uses_forward_slashes() {
    assert_eq!(
        definition_key(r"src\components\card.rs", "Card"),
        "src/components/card.rs#Card"
    );
}

// ------------------------------------------------------------ identifiers

#[test]
fn identifiers_accept_what_javascript_accepts() {
    for name in ["a", "_x", "$", "$a1", "userCard", "page_9f2b41c7", "Class"] {
        assert!(is_valid_js_identifier(name), "{name}");
    }
}

#[test]
fn identifiers_reject_what_javascript_rejects() {
    for name in ["", "1a", "my-block", "a b", "a.b", "über", "[id]"] {
        assert!(!is_valid_js_identifier(name), "{name}");
    }
}

/// A reserved word is a syntax error where these are used, not a variable.
#[test]
fn reserved_words_are_rejected() {
    for name in [
        "class", "return", "new", "typeof", "await", "this", "true", "null",
    ] {
        assert!(!is_valid_js_identifier(name), "{name}");
    }
}
