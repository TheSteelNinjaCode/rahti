//! The loading markup a route's description lists for the runtime.
//!
//! The runtime reads `loading` as `[{ path, markup }]` and shows the markup
//! of the deepest folder covering the URL it navigates to, so these tests
//! pin that exact shape.

use super::*;

fn spinner() -> Html {
    Html::from_raw("<p>loading</p>".to_string())
}

fn skeleton() -> Html {
    Html::from_raw("<p class=\"rows\">rows</p>".to_string())
}

#[test]
fn each_loading_file_is_its_path_and_its_markup() {
    let out = list(&[
        ("/", spinner as fn() -> Html),
        ("/customers", skeleton as fn() -> Html),
    ]);
    let value: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        value,
        serde_json::json!([
            { "path": "/", "markup": "<p>loading</p>" },
            { "path": "/customers", "markup": "<p class=\"rows\">rows</p>" },
        ])
    );
}

/// The list is written inside the description's `<script>`, which a
/// `</script` or a `<!` in it could close.
#[test]
fn the_list_has_no_character_that_ends_its_script() {
    let out = list(&[("/", spinner as fn() -> Html)]).to_ascii_lowercase();
    assert!(!out.contains("</script") && !out.contains("<!"), "{out}");
}

#[test]
fn no_loading_file_means_no_list() {
    // `install` returns before building anything, so an app without a
    // `loading.rs` describes no loading markup.
    install(&[]);
    assert!(description().is_none());
}
