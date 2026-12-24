use super::*;

fn found(json: &str) -> Option<(String, String)> {
    rounded(json).map(|(field, number)| (field, number.to_string()))
}

#[test]
fn an_integer_past_the_limit_is_found_where_it_is() {
    let at = |field: &str, number: &str| Some((field.to_string(), number.to_string()));
    assert_eq!(found("9007199254740992"), at("", "9007199254740992"));
    assert_eq!(found("-9007199254740993"), at("", "-9007199254740993"));
    assert_eq!(
        found(r#"[{"name":"a","id":1},{"name":"b","id":18446744073709551615}]"#),
        at("[].id", "18446744073709551615")
    );
    assert_eq!(
        found(r#"{"page":{"n":1},"rows":[[1],[2,9007199254740993]]}"#),
        at("rows[][]", "9007199254740993")
    );
    assert_eq!(
        found(r#"{"a":{"b":[]},"c":{"d":9007199254740993}}"#),
        at("c.d", "9007199254740993")
    );
}

/// What a browser reads as it was sent.
#[test]
fn what_a_browser_holds_exactly_is_not_reported() {
    for json in [
        "9007199254740991",
        "-9007199254740991",
        r#""9007199254740993""#,
        r#"{"9007199254740993":"9007199254740993"}"#,
        r#"{"text":"a \" 9007199254740993 \\"}"#,
        "12345678901234568.0",
        "1e300",
        "0.12345678901234567",
        "null",
        "",
        r#""unfinished"#,
        r#""ends in a slash \"#,
    ] {
        assert_eq!(found(json), None, "{json}");
    }
}
