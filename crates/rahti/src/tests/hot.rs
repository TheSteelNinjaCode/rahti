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
    let apply = |patch: Value| apply_to(templates.into_iter(), std::iter::empty(), &patch);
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

    // The server says which source each patched file was patched from, and
    // a file put back as it was compiled is told apart from one edited.
    let mut marked = patch(&CARD, json!([{ "find": "Hello there", "replace": "Hi" }]));
    marked["source"] = json!("00ff");
    apply(marked).unwrap();
    assert_eq!(patched(false)[CARD.file], "00ff");
    assert!(patched(true).get(CARD.file).is_none());
    let mut put_back = patch(&CARD, json!([]));
    put_back["source"] = json!("0100");
    apply(put_back).unwrap();
    assert_eq!(patched(true)[CARD.file], "0100");
    assert!(patched(false).get(CARD.file).is_none());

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
/// rendered for, and none for a file no request has rendered: no page has
/// shown it.
#[test]
fn the_routes_a_file_reaches_are_the_paths_it_rendered_for() {
    rendered_for("/hot-reach/todo", "src/tests/hot_reach_card.rs");
    rendered_for("/hot-reach/todo", "src/tests/hot_reach_card.rs");
    rendered_for("/hot-reach/todo", "src/tests/hot_reach_named.rs");
    rendered_for("/hot-reach/cart", "src/tests/hot_reach_card.rs");
    assert_eq!(
        routes_rendering("src/tests/hot_reach_card.rs").unwrap(),
        ["/hot-reach/cart", "/hot-reach/todo"]
    );
    assert_eq!(
        routes_rendering("src/tests/hot_reach_named.rs").unwrap(),
        ["/hot-reach/todo"]
    );
    assert_eq!(routes_rendering("src/tests/hot_never.rs"), Some(Vec::new()));
}

/// A template rendered outside a request, as a loading region is, is on
/// every page: an edit to its file reaches them all.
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

/// Patched code is named by the block it is written in: a child block with a
/// `<script>` of its own by the line of its tag, and the template's own code
/// by the compiled code nearest it, never by a child block's.
#[test]
fn patched_code_is_named_by_the_block_it_is_written_in() {
    let origin = |key: &'static str, line: u32, component: &'static str| ClientOrigin {
        kind: crate::client::ClientKind::Expression,
        key,
        file: "src/app/lab/page.rs",
        line,
        component,
        attribute: "",
    };
    let compiled = [
        origin("first", 3, "page_1"),
        origin("child", 10, "page_1_c9"),
        origin("last", 20, "page_1"),
    ];
    // New code in the template's own block, compiled nowhere: the nearest
    // compiled code at or after it that is the template's own.
    assert_eq!(
        block_of(compiled.iter(), "new", 9, None, Some("page_1")),
        "page_1"
    );
    // A child block's code, named by the line its tag was compiled at.
    assert_eq!(
        block_of(compiled.iter(), "child", 10, Some(12), Some("page_1")),
        "page_1_c12"
    );
    // Outside a convention file, named after the template's own block.
    assert_eq!(
        block_of(compiled.iter(), "child", 3, Some(4), None),
        "page_1_c4"
    );
}
