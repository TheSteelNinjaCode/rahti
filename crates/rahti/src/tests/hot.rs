use super::*;
use serde_json::json;

static CARD: Template = Template {
    file: "src/tests/hot_card.rs",
    line: 4,
    column: 5,
    late: 0,
    statics: &["<div class=\"card\"><h2>", "</h2><p>Hello there</p></div>"],
};

static NAMED: Template = Template {
    file: "src/tests/hot_named.rs",
    line: 9,
    column: 5,
    late: 12,
    statics: &["<section class=\"box\"><p>One</p>", "</section>"],
};

fn render(template: &'static Template) -> String {
    let mut out = String::new();
    for index in 0..template.statics.len() {
        fixed(&mut out, template, index);
        out.push('|');
    }
    out
}

fn patch(template: &'static Template, edits: Value) -> Value {
    json!({
        "file": template.file,
        "templates": [{ "line": template.line, "column": template.column, "edits": edits }],
    })
}

/// One test, in order: the store is process-wide.
#[test]
fn a_patch_replaces_text_and_the_next_one_starts_from_what_was_compiled() {
    let templates = [&CARD, &NAMED];
    let apply = |patch: Value| apply_to(templates.into_iter(), &patch);
    assert_eq!(
        render(&CARD),
        "<div class=\"card\"><h2>|</h2><p>Hello there</p></div>|"
    );

    apply(patch(
        &CARD,
        json!([{ "find": "Hello there", "replace": "Good morning" }]),
    ))
    .unwrap();
    assert_eq!(
        render(&CARD),
        "<div class=\"card\"><h2>|</h2><p>Good morning</p></div>|"
    );

    // The server says which source each patched file was patched from.
    let mut marked = patch(&CARD, json!([]));
    marked["source"] = json!("00ff");
    apply(marked).unwrap();
    assert_eq!(patched()[CARD.file], "00ff");

    // A second patch for the file is against the compiled text, not the last.
    apply(patch(
        &CARD,
        json!([{ "find": "class=\"card\"", "replace": "class=\"card wide\"" }]),
    ))
    .unwrap();
    assert_eq!(
        render(&CARD),
        "<div class=\"card wide\"><h2>|</h2><p>Hello there</p></div>|"
    );

    // A patch with no edits puts the file back as compiled, and a second
    // one changes nothing a page renders.
    assert!(apply(patch(&CARD, json!([]))).unwrap());
    assert!(!apply(patch(&CARD, json!([]))).unwrap());
    assert_eq!(
        render(&CARD),
        "<div class=\"card\"><h2>|</h2><p>Hello there</p></div>|"
    );

    // Text that is not there, or is there twice, or a template that was
    // never compiled, refuses the whole patch.
    for edits in [
        json!([{ "find": "Goodbye", "replace": "x" }]),
        json!([{ "find": "</", "replace": "x" }]),
        json!([{ "find": "", "replace": "x" }]),
        json!([{ "find": "Hello", "replace": "Hi" }, { "find": "Goodbye", "replace": "x" }]),
    ] {
        assert!(apply(patch(&CARD, edits.clone())).is_err(), "{edits}");
    }
    assert_eq!(
        render(&CARD),
        "<div class=\"card\"><h2>|</h2><p>Hello there</p></div>|"
    );
    let nowhere =
        json!({ "file": CARD.file, "templates": [{ "line": 99, "column": 1, "edits": [] }] });
    assert!(apply(nowhere).is_err());

    // A name is inserted into the rendered block at a fixed offset: text in
    // front of it keeps its place, text behind it is free.
    assert!(
        apply(patch(
            &NAMED,
            json!([{ "find": "<section", "replace": "<article" }])
        ))
        .is_err()
    );
    apply(patch(&NAMED, json!([{ "find": "One", "replace": "Two" }]))).unwrap();
    assert_eq!(
        render(&NAMED),
        "<section class=\"box\"><p>Two</p>|</section>|"
    );

    // Client code an edit added is served with what was compiled, once.
    let code = json!({ "file": CARD.file, "templates": [], "client": [
        { "kind": "expression", "key": "hot_total + 1", "js": "(s) => s.hot_total + 1" },
        { "kind": "expression", "key": "hot_total + 1", "js": "(s) => 0" },
    ]});
    assert!(apply(code.clone()).unwrap());
    assert!(!apply(code).unwrap());
    let added: Vec<_> = client_code()
        .into_iter()
        .filter(|code| code.key == "hot_total + 1")
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].js, "(s) => s.hot_total + 1");
    assert!(
        apply(json!({ "file": "x", "client": [{ "kind": "poem", "key": "a", "js": "b" }] }))
            .is_err()
    );
}

/// The routes an edit to a file can reach are the paths its templates have
/// rendered for, and unknown for a file no request has rendered.
#[test]
fn the_routes_a_file_reaches_are_the_paths_it_rendered_for() {
    rendered_for("/hot-reach/todo", CARD.file);
    rendered_for("/hot-reach/todo", CARD.file);
    rendered_for("/hot-reach/todo", NAMED.file);
    rendered_for("/hot-reach/cart", CARD.file);
    assert_eq!(
        routes_rendering(CARD.file).unwrap(),
        ["/hot-reach/cart", "/hot-reach/todo"]
    );
    assert_eq!(routes_rendering(NAMED.file).unwrap(), ["/hot-reach/todo"]);
    assert_eq!(routes_rendering("src/tests/hot_never.rs"), None);
}

/// Outside a request nothing is recorded, and nothing fails.
#[test]
fn a_render_outside_a_request_is_not_filed_under_a_route() {
    static LOOSE: Template = Template {
        file: "src/tests/hot_loose.rs",
        line: 1,
        column: 1,
        late: 0,
        statics: &["<p>loose</p>"],
    };
    let mut out = String::new();
    fixed(&mut out, &LOOSE, 0);
    assert_eq!(out, "<p>loose</p>");
    assert_eq!(routes_rendering(LOOSE.file), None);
}
