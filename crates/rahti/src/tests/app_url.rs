//! `APP_URL`: what counts as an origin, and what is read from the variable.
//!
//! `read` rather than `app_url`, deliberately: the environment is shared by
//! every test in the binary.

use super::*;

#[test]
fn an_origin_is_https_or_loopback_http_in_development() {
    assert!(valid("https://agent.example.test", false));
    assert!(valid("https://agent.example.test:8443", false));
    assert!(valid("http://127.0.0.1:3000", true));
    assert!(valid("http://localhost:3000", true));
    assert!(valid("http://[::1]:3000", true));
    assert!(!valid("http://127.0.0.1:3000", false));
    assert!(!valid("http://agent.example.test", true));
    assert!(!valid("https://agent.example.test/path", true));
    assert!(!valid("https://agent.example.test/?q=1", true));
    assert!(!valid("https://user@agent.example.test", true));
    assert!(!valid("agent.example.test", true));
}

#[test]
fn an_absent_or_empty_value_is_unset() {
    assert!(matches!(read(None, false), Configured::Unset));
    assert!(matches!(read(Some(""), false), Configured::Unset));
    assert!(matches!(read(Some("  "), true), Configured::Unset));
}

#[test]
fn a_valid_value_loses_its_trailing_slash() {
    let Configured::Valid(url) = read(Some(" https://app.example.test/ "), false) else {
        panic!("a valid origin");
    };
    assert_eq!(url, "https://app.example.test");
}

#[test]
fn an_invalid_value_is_reported_rather_than_treated_as_unset() {
    assert!(matches!(
        read(Some("http://app.example.test"), true),
        Configured::Invalid
    ));
    assert!(matches!(
        read(Some("http://localhost:3000"), false),
        Configured::Invalid
    ));
}
