//! A prop a component's tag hands it as client code.
//!
//! Each refusal is paired with the ordinary code it must not catch.

use super::*;
use crate::parse::{Parsed, parse};
use proc_macro2::TokenStream;
use std::str::FromStr;

fn parsed(src: &str) -> Parsed {
    let tokens = TokenStream::from_str(src).expect("test source does not tokenize");
    match parse(tokens) {
        Ok(parsed) => parsed,
        Err(err) => panic!("expected `{src}` to parse, got:\n{}", err.msg),
    }
}

/// What a block with this markup is refused with, for a prop given a call.
fn called(markup: &str) -> Option<String> {
    check_calls(&parsed(markup).client_code)
        .err()
        .map(|error| error.msg)
}

/// A prop given a call that can never give a function — a state setter, or,
/// for a callback, a function of the script that returns no value — is
/// refused, and the message names the arrow form.
#[test]
fn a_prop_given_a_call_that_is_never_a_function_is_refused() {
    let script = r###"<script>r##"
        const [confirming, setConfirming] = pp.state(false);
        function close() { setConfirming(false); }
        const cancel = () => { setConfirming(false); return; };
    "##</script>"###;

    let setter = called(&format!(
        "<section><Dialog open={{confirming}} on_close={{setConfirming(false)}} />{script}</section>"
    ))
    .expect("a setter call is refused");
    assert!(setter.contains("rahti[RAHTI_PROP_CALLED]"), "{setter}");
    assert!(
        setter.contains("`setConfirming` is a state setter"),
        "{setter}"
    );
    assert!(
        setter.contains("`on_close={() => setConfirming(false)}`"),
        "{setter}"
    );

    // A setter call is never a value, whatever the prop is called.
    assert!(
        called(&format!(
            "<section><Dialog open={{setConfirming(true)}} />{script}</section>"
        ))
        .is_some()
    );

    for callee in ["close()", "(cancel())"] {
        let message = called(&format!(
            "<section><Dialog on_close={{{callee}}} />{script}</section>"
        ))
        .unwrap_or_else(|| panic!("{callee} is refused"));
        assert!(message.contains("returns no value"), "{message}");
    }
}

/// The forms a callback prop is written in, and calls that may return a
/// function or a value, pass.
#[test]
fn a_prop_given_a_function_or_a_call_that_may_return_one_is_left_alone() {
    let script = r###"<script>r##"
        const [confirming, setConfirming] = pp.state(false);
        function close() { setConfirming(false); }
        function closer(id) { return () => setConfirming(false); }
        const label = (n) => `#${n}`;
        function format(n) { return String(n); }
    "##</script>"###;
    for prop in [
        "on_close={() => setConfirming(false)}",
        "on_close={setConfirming}",
        "on_close={close}",
        "on_close={closer(7)}",
        "title={format(7)}",
        "title={label(7)}",
        // A function that returns nothing, given to a value prop, may be
        // called for what it does; only a callback is certain.
        "title={close()}",
        "on_close={pp.props.close()}",
        "on_close={unknown(1)}",
    ] {
        assert_eq!(
            called(&format!("<section><Dialog {prop} />{script}</section>")),
            None,
            "{prop}"
        );
    }
}
