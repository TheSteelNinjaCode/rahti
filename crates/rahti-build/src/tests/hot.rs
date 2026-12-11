use super::*;

const PAGE: &str = r###"
use crate::rahti::{Html, html};

pub async fn page(name: String) -> Html {
    html! {
        <section class="mx-auto px-6">
            <h1 class="text-3xl">"Counter"</h1>
            <p>"Hello "@{name}"."</p>
            <p>"Count: "<span>{count}</span></p>
            <button onclick={setCount(count + 1)}>"Increment"</button>
            <script>r##"
                const [count, setCount] = pp.state(0);
            "##</script>
        </section>
    }
}
"###;

fn edits(patch: &Value) -> Vec<(String, String)> {
    patch["templates"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|template| template["edits"].as_array().unwrap())
        .map(|edit| {
            (
                edit["find"].as_str().unwrap().to_string(),
                edit["replace"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn a_file_that_did_not_change_is_a_patch_with_nothing_in_it() {
    let patch = plan("src/app/page.rs", PAGE, PAGE).unwrap();
    assert_eq!(patch["file"], "src/app/page.rs");
    assert!(patch["templates"].as_array().unwrap().is_empty());
    assert!(patch["client"].as_array().unwrap().is_empty());
}

/// The template is named by where it was compiled, and the edit carries the
/// unchanged text around it.
#[test]
fn changed_text_is_one_edit_at_the_compiled_template() {
    let edited = PAGE.replace("\"Counter\"", "\"Tally\"");
    let patch = plan("src/app/page.rs", PAGE, &edited).unwrap();
    let template = &patch["templates"][0];
    assert_eq!(template["line"], 5);
    assert_eq!(template["column"], 5);
    let edits = edits(&patch);
    assert_eq!(edits.len(), 1);
    let (find, replace) = &edits[0];
    assert!(find.contains(">Counter</h1>"), "{find}");
    assert_eq!(*replace, find.replace("Counter", "Tally"));
}

#[test]
fn a_changed_class_and_an_added_element_are_markup() {
    let edited = PAGE
        .replace("text-3xl", "text-4xl font-bold")
        .replace("<p>\"Hello \"", "<hr /><p>\"Hello \"");
    let patch = plan("src/app/page.rs", PAGE, &edited).unwrap();
    let edits = edits(&patch);
    assert_eq!(edits.len(), 1, "one piece of markup holds both: {edits:?}");
    assert!(edits[0].1.contains("text-4xl font-bold"));
    assert!(edits[0].1.contains("<hr"));
}

/// Lines added above a template move it; the patch still names the place
/// the server compiled it at.
#[test]
fn a_comment_above_the_template_moves_nothing() {
    let edited = PAGE
        .replace(
            "pub async fn page",
            "// A note.\n// Another.\npub async fn page",
        )
        .replace("\"Increment\"", "\"Add one\"");
    let patch = plan("src/app/page.rs", PAGE, &edited).unwrap();
    assert_eq!(patch["templates"][0]["line"], 5);
    assert_eq!(edits(&patch).len(), 1);
}

#[test]
fn a_new_binding_and_a_changed_script_come_compiled() {
    let edited = PAGE
        .replace("{count}", "{count * 2}")
        .replace("pp.state(0)", "pp.state(10)");
    let patch = plan("src/app/page.rs", PAGE, &edited).unwrap();
    let client = patch["client"].as_array().unwrap();
    let kinds: Vec<&str> = client
        .iter()
        .map(|code| code["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"expression") && kinds.contains(&"script"),
        "{kinds:?}"
    );
    let binding = client
        .iter()
        .find(|code| code["key"] == "count * 2")
        .expect("the binding, by its source");
    assert!(binding["js"].as_str().unwrap().contains("count * 2"));
    // The handler was compiled before and is not sent again.
    assert!(!kinds.contains(&"handler"));
}

#[test]
fn an_edit_to_rust_needs_a_build() {
    for (from, to) in [
        ("name: String", "name: &str"),
        ("@{name}", "@{name.to_uppercase()}"),
        ("pub async fn page", "fn helper() {}\npub async fn page"),
    ] {
        let edited = PAGE.replace(from, to);
        assert_ne!(edited, PAGE);
        assert!(plan("src/app/page.rs", PAGE, &edited).is_err(), "{to}");
    }
}

#[test]
fn a_value_added_to_the_markup_needs_a_build() {
    let edited = PAGE.replace("\"Counter\"", "\"Counter \"@{name}");
    assert!(plan("src/app/page.rs", PAGE, &edited).is_err());
}

#[test]
fn client_code_that_is_not_javascript_needs_a_build() {
    let edited = PAGE.replace("{count}", "{count +}");
    assert!(plan("src/app/page.rs", PAGE, &edited).is_err());
}

const NESTED: &str = r###"
pub fn page(admin: bool) -> Html {
    html! {
        <main>
            <Card title="Team">
                <p>"Inside the card"</p>
            </Card>
            @{if admin { html! { <b>"Admin"</b> } } else { Html::empty() }}
        </main>
    }
}
"###;

/// Children between component tags are markup of the template that writes
/// them, and a template inside a value is patched as itself.
#[test]
fn children_and_a_template_inside_a_value_are_patched() {
    let edited = NESTED
        .replace("Inside the card", "Within the card")
        .replace("\"Admin\"", "\"Administrator\"");
    let patch = plan("src/app/page.rs", NESTED, &edited).unwrap();
    let templates = patch["templates"].as_array().unwrap();
    assert_eq!(templates.len(), 2, "{patch}");
    assert_eq!(templates[0]["line"], 3);
    assert_eq!(templates[1]["line"], 8);
}

#[test]
fn a_changed_prop_needs_a_build() {
    let edited = NESTED.replace("title=\"Team\"", "title=\"Crew\"");
    assert!(plan("src/app/page.rs", NESTED, &edited).is_err());
}

/// Two identical rows: the edit is sent with enough around it to be found
/// once.
#[test]
fn an_edit_among_repeated_markup_is_still_found_once() {
    let list =
        r#"fn list() -> Html { html! { <ul><li>"One"</li><li>"One"</li><li>"Last"</li></ul> } }"#;
    let edited = list.replace(
        "<li>\"One\"</li><li>\"Last\"",
        "<li>\"Two\"</li><li>\"Last\"",
    );
    let patch = plan("src/x.rs", list, &edited).unwrap();
    let (find, replace) = &edits(&patch)[0];
    let compiled = "<ul><li>One</li><li>One</li><li>Last</li></ul>";
    assert_eq!(compiled.matches(find.as_str()).count(), 1, "{find}");
    assert_eq!(
        compiled.replacen(find.as_str(), replace, 1),
        "<ul><li>One</li><li>Two</li><li>Last</li></ul>"
    );
}

/// The mark is the same in every build of the tools: a patch made by one is
/// read by another.
#[test]
fn a_patch_carries_the_mark_of_the_source_it_was_made_from() {
    assert_eq!(source_mark(""), "cbf29ce484222325");
    assert_eq!(source_mark("a"), "af63dc4c8601ec8c");
    let edited = PAGE.replace("\"Counter\"", "\"Tally\"");
    let patch = plan("src/app/page.rs", PAGE, &edited).unwrap();
    assert_eq!(patch["source"], source_mark(&edited));
    assert_ne!(source_mark(PAGE), source_mark(&edited));
}

/// A file saved with carriage returns compiles to markup without them, so
/// an edit is found in what was compiled whichever way either copy of the
/// file ends its lines.
#[test]
fn line_endings_are_read_as_the_compiler_reads_them() {
    let page = "fn page() -> Html { html! { <body style=\"\n  opacity: 0;\n  color: red;\n\"><p>\"One\"</p></body> } }";
    let windows = page.replace('\n', "\r\n");
    let unchanged = plan("src/x.rs", &windows, page).unwrap();
    assert!(
        unchanged["templates"].as_array().unwrap().is_empty(),
        "{unchanged}"
    );

    let edited = windows.replace("color: red", "color: blue");
    let patch = plan("src/x.rs", &windows, &edited).unwrap();
    let (find, replace) = &edits(&patch)[0];
    assert!(!find.contains('\r') && !replace.contains('\r'), "{find:?}");
    assert!(find.contains("0;\n"), "{find:?}");
}

fn refused(source: &str) -> Vec<Refusal> {
    refusals("src/app/page.rs", source, Some("tailwind"))
}

#[test]
fn a_template_html_accepts_has_no_refusal() {
    assert_eq!(refused(PAGE), []);
    assert_eq!(refused(NESTED), []);
}

/// The refusal is the one `html!` words, placed where the code is written.
#[test]
fn a_name_nothing_supplies_is_refused_where_it_is_read() {
    let edited = PAGE.replace("{count}", "{cuont}");
    let found = refused(&edited);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].message.starts_with("rahti[RAHTI_UNKNOWN_NAME]"),
        "{}",
        found[0].message
    );
    assert!(found[0].message.contains("`cuont`"));
    assert!(found[0].message.contains("Did you mean `count`?"));
    assert_eq!(found[0].line, 9);
    let said = found[0].to_string();
    assert!(
        said.starts_with("error: rahti[RAHTI_UNKNOWN_NAME]"),
        "{said}"
    );
    assert!(said.contains("  --> src/app/page.rs:9:"), "{said}");
}

/// A name a script reads is placed by the line of the script it is on.
#[test]
fn a_name_a_script_reads_is_placed_by_its_line() {
    let edited = PAGE.replace("pp.state(0);", "pp.state(0);\n                setCuont(1);");
    let found = refused(&edited);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].message.contains("`setCuont`"),
        "{}",
        found[0].message
    );
    assert!(
        found[0].message.contains("(line 13)"),
        "{}",
        found[0].message
    );
}

#[test]
fn client_code_that_is_not_javascript_is_refused() {
    let found = refused(&PAGE.replace("{count}", "{count +}"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0]
            .message
            .starts_with("rahti[RAHTI_NOT_JAVASCRIPT]: this binding")
    );
}

/// The grammar's own refusals come as the parser words them.
#[test]
fn markup_the_grammar_refuses_is_refused() {
    let found = refused(&PAGE.replace("<span>{count}</span>", "<span pp-style={count}></span>"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].message.starts_with("rahti[RAHTI_"),
        "{}",
        found[0].message
    );
}

/// A template inside a value reads its block's scope, and is checked with
/// it; one written with macro variables is not a template yet.
#[test]
fn a_nested_template_reads_its_block_and_a_macro_body_is_left_alone() {
    let nested = PAGE.replace(
        "<p>\"Hello \"@{name}\".\"</p>",
        "@{if name.is_empty() { html! { <b>{count}</b> } } else { html! { <b>{cuont}</b> } }}",
    );
    let found = refused(&nested);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].message.contains("`cuont`"));

    let rules = "macro_rules! row { ($label:literal) => { html! { <li>$label{anything}</li> } }; }";
    assert_eq!(refused(rules), []);
}

/// Under plain CSS nothing publishes `twMerge`.
#[test]
fn what_main_js_publishes_follows_the_css_engine() {
    let merged = PAGE.replace("{count}", "{twMerge(\"a\", \"b\")}");
    assert_eq!(refusals("src/x.rs", &merged, Some("tailwind")), []);
    assert_eq!(refusals("src/x.rs", &merged, Some("plain")).len(), 1);
}

/// Every template of the demonstration application compiles, so none of
/// them may be refused here: a refusal the compiler would not make stops an
/// edit that is right.
#[test]
fn nothing_the_compiler_accepts_is_refused() {
    fn walk(directory: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                out.push(path);
            }
        }
    }
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src");
    let mut files = Vec::new();
    walk(&source, &mut files);
    // The published crate is built without the application beside it.
    if files.is_empty() {
        return;
    }
    let mut templates = 0;
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        templates += text.matches("html!").count();
        let found = refusals(&file.to_string_lossy(), &text, Some("tailwind"));
        assert!(found.is_empty(), "{}", found[0]);
    }
    assert!(templates > 100, "only {templates} templates were read");
}

/// A patch says where each piece of client code the file writes is now and
/// the line it was compiled at, so the server places a browser error on the
/// edited file's lines.
#[test]
fn a_patch_places_the_client_code_where_the_edit_moved_it() {
    let edited = PAGE.replace(
        "<h1 class=\"text-3xl\">\"Counter\"</h1>",
        "<h1 class=\"text-3xl\">\"Counter\"</h1>\n            <p>\"A new line\"</p>",
    );
    let patch = plan("src/app/page.rs", PAGE, &edited).unwrap();
    let origins = patch["origins"].as_array().unwrap();
    let count = origins
        .iter()
        .find(|origin| origin["key"] == "count")
        .expect("the binding is listed");
    assert_eq!(count["kind"], "expression");
    assert_eq!(count["was"], 9);
    assert_eq!(count["line"], 10);
    // Text is the value of no attribute; a handler names its own.
    assert_eq!(count.get("attribute"), None);
    let handler = origins
        .iter()
        .find(|origin| origin["key"] == "setCount(count + 1)")
        .expect("the handler is listed");
    assert_eq!(handler["attribute"], "onclick");
    let added = plan(
        "src/app/page.rs",
        PAGE,
        &PAGE.replace("{count}", "{count * 2}"),
    )
    .unwrap();
    let doubled = added["origins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|origin| origin["key"] == "count * 2")
        .expect("the new binding is listed");
    assert_eq!(doubled["line"], 9);
    assert_eq!(doubled["was"], 5, "new code is placed by its template");
}

/// Markup added between two component tags lands where the template wrote
/// nothing of its own, and the message says so instead of quoting nothing.
#[test]
fn markup_added_where_the_template_wrote_none_is_named_for_what_it_is() {
    let error = edit("", "<hr />", &["", "<div>", "</div>"]).unwrap_err();
    assert!(error.contains("wrote none of its own"), "{error}");
    assert!(error.contains("<hr />"), "{error}");
}

/// A refusal names the line the edit changed, not the line `html!` opens on.
#[test]
fn a_refused_edit_names_the_line_it_changed() {
    let page = "fn page(name: String) -> Html {\n    html! {\n        <section>\n            <h1>\"Title\"</h1>\n            <p>@{name}</p>\n        </section>\n    }\n}\n";
    let edited = page.replace("@{name}", "@{name.len()}");
    let error = plan("src/app/page.rs", page, &edited).unwrap_err();
    assert!(error.starts_with("line 5:"), "{error}");

    // Lines added above the change move it; the line is the edited file's.
    let moved = edited.replace("<section>\n", "<section>\n            <hr />\n");
    let error = plan("src/app/page.rs", page, &moved).unwrap_err();
    assert!(error.starts_with("line 4:"), "{error}");
}

/// A patch says which code is in children with a `<script>` of their own,
/// by the line their component tag was compiled at: the page keeps the id
/// `html!` wrote until a build, and the server names the block by it.
#[test]
fn a_patch_names_the_child_block_its_code_is_in() {
    let page = "fn page() -> Html {\n    html! {\n        <main>\n            <p>{own}</p>\n            <Frame>\n                <div>\n                    <p>{inner}</p>\n                    <script>r##\"const [inner] = pp.state(1);\"##</script>\n                </div>\n            </Frame>\n            <script>r##\"const [own] = pp.state(0);\"##</script>\n        </main>\n    }\n}\n";
    let edited = page.replace("<main>\n", "<main>\n            <h1>\"Lab\"</h1>\n");
    let patch = plan("src/app/page.rs", page, &edited).unwrap();
    let origins = patch["origins"].as_array().unwrap();
    let child_of = |key: &str| {
        origins
            .iter()
            .find(|origin| origin["key"] == key)
            .map(|origin| origin["child"].clone())
            .unwrap()
    };
    assert_eq!(child_of("own"), Value::Null);
    assert_eq!(child_of("inner"), 5);
}
