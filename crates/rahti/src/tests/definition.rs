use super::*;

fn row() -> &'static Definition {
    static ROW: Definition = Definition {
        key: "src/components/row.rs#Row",
        template: "<li>{pp.props.label}</li>",
        compose: None,
        imports: &[],
    };
    &ROW
}

fn list() -> &'static Definition {
    static LIST: Definition = Definition {
        key: "src/components/list.rs#List",
        template: "<ul><x-row label=\"{pp.props.first}\"></x-row><slot /></ul>",
        compose: None,
        imports: &[("x-row", row)],
    };
    &LIST
}

fn written(value: PropValue) -> String {
    let mut out = String::new();
    write_prop(" p", value, &mut out);
    out
}

#[test]
fn a_string_prop_is_the_attributes_text_escaped_braces_included() {
    assert_eq!(written(prop("Ada")), r#" p="Ada""#);
    assert_eq!(
        written(prop("{x} <b> & \"q\"")),
        r#" p="&#123;x&#125; &lt;b&gt; &amp; &quot;q&quot;""#
    );
    assert_eq!(written(prop(&String::from("x"))), r#" p="x""#);
}

/// Anything else is JSON in braces, which the runtime reads as the value.
/// A brace or `<` inside a string is a JSON escape, so the binding's own
/// braces are the only ones the runtime reads.
#[test]
fn any_other_prop_is_a_json_binding() {
    assert_eq!(written(prop(&3)), r#" p="{3}""#);
    assert_eq!(written(prop(&true)), r#" p="{true}""#);
    assert_eq!(written(prop(&None::<i32>)), r#" p="{null}""#);
    assert_eq!(written(prop(&vec![1, 2])), r#" p="{[1,2]}""#);
    #[derive(serde::Serialize)]
    struct Item {
        id: u32,
        label: &'static str,
    }
    assert_eq!(
        written(prop(&[Item {
            id: 1,
            label: "a {b} </script>",
        }])),
        r#" p="{[{&quot;id&quot;:1,&quot;label&quot;:&quot;a \u007bb\u007d \u003c/script&gt;&quot;}]}""#
    );
}

/// An object is written in parentheses: bare, its brace would open the
/// binding as `{{`, a server template block the runtime never evaluates.
#[test]
fn an_object_prop_is_written_in_parentheses() {
    #[derive(serde::Serialize)]
    struct Card {
        id: u32,
        title: &'static str,
        tags: Vec<&'static str>,
    }
    let card = written(prop(&Card {
        id: 7,
        title: "{x}",
        tags: vec!["a"],
    }));
    assert_eq!(
        card,
        r#" p="{({&quot;id&quot;:7,&quot;tags&quot;:[&quot;a&quot;],&quot;title&quot;:&quot;\u007bx\u007d&quot;})}""#
    );
    assert!(!card.contains("{{"), "{card}");
    let map: std::collections::BTreeMap<&str, u32> = [("a", 1)].into();
    assert_eq!(written(prop(&map)), r#" p="{({&quot;a&quot;:1})}""#);
}

#[test]
fn a_prop_is_written_unless_it_is_an_empty_callback() {
    assert_eq!(ToProp::to_prop("Ada"), Some(prop("Ada")));
    assert_eq!(ToProp::to_prop(&7), Some(prop(&7)));
    assert_eq!(<Callback>::default().to_prop(), None);
    // `T` only types the script: the code is written whatever it is.
    assert_eq!(
        Callback::<(u32, String)>::__binding("{(id) => pick(id)}").to_prop(),
        <Callback>::__binding("{(id) => pick(id)}").to_prop()
    );
    let tag = render_tag(
        "x-picker",
        list,
        &[
            ("label", ToProp::to_prop("Ada")),
            ("on-pick", Callback::<String>::default().to_prop()),
        ],
        Html::empty(),
    );
    assert_eq!(tag.as_str(), r#"<x-picker label="Ada"></x-picker>"#);
}

#[test]
fn a_binding_fills_a_prop_or_a_callback_and_is_written_as_the_writers_code() {
    // `T` only types the script: the code is written whatever it is.
    let value: Prop<String> = FromBinding::__binding("{word}");
    assert_eq!(value.to_prop(), Prop::<u32>::__binding("{word}").to_prop());
    assert_eq!(written(value.to_prop().unwrap()), r#" p="{word}""#);
    let callback: Callback<String> = FromBinding::__binding("{setWord}");
    assert_eq!(callback, Callback::__binding("{setWord}"));

    // A prop a tag may leave out is filled the same way, and one left out is
    // never written: not as `null`, and not as an empty binding.
    let given: Option<Prop<bool>> = FromBinding::__binding("{locked}");
    assert_eq!(
        optional_prop(&given),
        Prop::<bool>::__binding("{locked}").to_prop()
    );
    assert_eq!(optional_prop(&Option::<Prop<bool>>::None), None);
    assert_eq!(Prop::<bool>::default().to_prop(), None);
    let given: Option<Callback<String>> = FromBinding::__binding("{setWord}");
    assert_eq!(optional_prop(&given), callback.to_prop());
    assert_eq!(optional_prop(&Option::<Callback<String>>::None), None);

    let tag = render_tag(
        "x-row",
        row,
        &[
            ("value", value.to_prop()),
            ("title", optional_prop(&Option::<Prop<String>>::None)),
            ("on-input", callback.to_prop()),
        ],
        Html::empty(),
    );
    assert_eq!(
        tag.as_str(),
        r#"<x-row value="{word}" on-input="{setWord}"></x-row>"#
    );
}

/// What `#[component]` writes for `Counted(value: Prop<String>, on_input:
/// Callback<String>)`.
const COUNTED: &[(&str, &str)] = &[
    ("value", "`<Counted>` is not passed `value`"),
    ("on_input", "`<Counted>` is not passed `on_input`"),
];

// A tag that passes every required prop compiles: the check is a constant.
const _: () = require(COUNTED, &["title", "on_input", "value"]);
const _: () = require(&[], &[]);

#[test]
fn a_tag_that_leaves_out_a_required_prop_is_refused_with_that_props_refusal() {
    let refused = |passed: &'static [&'static str]| {
        std::panic::catch_unwind(|| require(COUNTED, passed))
            .err()
            .and_then(|panic| panic.downcast_ref::<String>().cloned())
    };
    assert_eq!(refused(&["value", "on_input"]), None);
    assert_eq!(
        refused(&["on_input"]).as_deref(),
        Some("`<Counted>` is not passed `value`")
    );
    // The first required prop missing is the one named.
    assert_eq!(
        refused(&["title"]).as_deref(),
        Some("`<Counted>` is not passed `value`")
    );
    // A name is matched whole: `valu` and `value_x` are not `value`.
    assert_eq!(
        refused(&["valu", "value_x", "on_input"]).as_deref(),
        Some("`<Counted>` is not passed `value`")
    );
    assert_eq!(
        refused(&["value"]).as_deref(),
        Some("`<Counted>` is not passed `on_input`")
    );
}

#[test]
fn a_writers_client_code_is_written_after_the_tags_name() {
    let tag = render_tag(
        "x-list",
        list,
        &[("first", Some(prop("one")))],
        Html::empty(),
    );
    let tag = with_attributes(tag, r#" key="{row.id}""#);
    assert_eq!(
        tag.as_str(),
        r#"<x-list key="{row.id}" first="one"></x-list>"#
    );
    let bare = with_attributes(
        render_tag("x-list", list, &[], Html::empty()),
        r#" key="{id}""#,
    );
    assert_eq!(bare.as_str(), r#"<x-list key="{id}"></x-list>"#);
    let tags: Vec<&str> = bare.uses().iter().map(|(tag, _)| tag).collect();
    assert_eq!(tags, ["x-list"]);
}

#[test]
fn a_tag_writes_its_props_and_children_and_notes_its_definition() {
    let children = Html::from_raw("<p>child</p>".to_string());
    let tag = render_tag(
        "x-list",
        list,
        &[("first", Some(prop("one"))), ("count", Some(prop(&2)))],
        children,
    );
    assert_eq!(
        tag.as_str(),
        r#"<x-list first="one" count="{2}"><p>child</p></x-list>"#
    );
    let tags: Vec<&str> = tag.uses().iter().map(|(tag, _)| tag).collect();
    assert_eq!(tags, ["x-list"]);
}

#[test]
fn uses_name_each_tag_once_and_travel_with_the_markup_that_holds_them() {
    let mut uses = Uses::new();
    uses.tag("x-row", row);
    uses.tag("x-row", row);
    let inner = Html::__using("<x-row></x-row>".to_string(), uses);
    let mut outer = Uses::new();
    let placed = used(&inner, &mut outer);
    assert_eq!(placed.as_str(), "<x-row></x-row>");
    assert_eq!(format!("{outer:?}"), r#"["x-row"]"#);

    let joined = Html::concat([inner.clone(), Html::from_raw("<hr>".into()), inner]);
    assert_eq!(format!("{:?}", joined.uses()), r#"["x-row"]"#);
}

#[test]
fn a_description_lists_the_route_and_every_definition_it_reaches_once() {
    let mut uses = Uses::new();
    uses.tag("x-list", list);
    uses.tag("x-row", row);
    let entries = [
        Entry {
            key: "src/app/layout.rs",
            html: Html::from_raw("<main><slot /></main>".to_string()),
        },
        Entry {
            key: "src/app/page.rs",
            html: Html::__using(
                "<x-list first=\"a\"></x-list><x-row></x-row>".to_string(),
                uses,
            ),
        },
    ];
    let mut out = String::new();
    write_description(&entries, None, None, &mut out);

    let json = out
        .strip_prefix(r#"<script type="application/json" pp-app>"#)
        .and_then(|rest| rest.strip_suffix("</script>"))
        .expect("one description script");
    let lower = json.to_ascii_lowercase();
    assert!(
        !lower.contains("</script") && !lower.contains("<!"),
        "{json}"
    );
    let value: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(
        value["route"],
        serde_json::json!([
            { "component": "src/app/layout.rs" },
            { "component": "src/app/page.rs" },
        ])
    );
    let components = value["components"].as_object().unwrap();
    assert_eq!(components.len(), 4, "{components:?}");
    assert_eq!(
        components["src/app/layout.rs"]["template"],
        "<main><slot /></main>"
    );
    assert_eq!(
        components["src/app/page.rs"]["imports"],
        serde_json::json!({
            "x-list": "src/components/list.rs#List",
            "x-row": "src/components/row.rs#Row",
        })
    );
    assert_eq!(
        components["src/components/list.rs#List"]["imports"],
        serde_json::json!({ "x-row": "src/components/row.rs#Row" })
    );
    assert_eq!(
        components["src/components/row.rs#Row"]["template"],
        "<li>{pp.props.label}</li>"
    );
    assert!(value.get("loading").is_none());
}

#[test]
fn a_description_carries_the_loading_list_and_names_markup_no_file_wrote() {
    let entries = [Entry {
        key: "",
        html: Html::from_raw("<p>\"quoted\" \\ </p>".to_string()),
    }];
    let mut out = String::new();
    write_description(
        &entries,
        Some(r#"[{"path":"/","markup":"<p>…<\/p>"}]"#),
        None,
        &mut out,
    );
    let json = &out[r#"<script type="application/json" pp-app>"#.len()..out.len() - 9];
    let value: serde_json::Value = serde_json::from_str(json).unwrap();
    assert_eq!(value["route"][0]["component"], "route#0");
    assert_eq!(
        value["components"]["route#0"]["template"],
        "<p>\"quoted\" \\ </p>"
    );
    assert_eq!(value["loading"][0]["path"], "/");
}

/// A template is a JSON string inside a `<script>`: what the HTML parser
/// reads there, `</script` in any case and `<!`, is escaped, and any other
/// tag, closing or opening, is not.
#[test]
fn a_json_string_cannot_end_its_script() {
    let text = "<p class=\"a\">x</p><!-- c --></script></SCRIPT ></scrip>é\\\n\t\u{1}🦀";
    let mut written = Vec::from("kept ".as_bytes());
    json_string(text, &mut written);
    let out = String::from_utf8(written).unwrap();
    assert_eq!(
        out,
        r#"kept "<p class=\"a\">x</p>\u003c!-- c --><\/script><\/SCRIPT ></scrip>é\\\n\t\u0001🦀""#
    );
    let back: String = serde_json::from_str(&out["kept ".len()..]).unwrap();
    assert_eq!(back, text);
}

fn other_row() -> &'static Definition {
    static ROW: Definition = Definition {
        key: "src/components/admin/row.rs#Row",
        template: "<li class=\"admin\">{pp.props.label}</li>",
        compose: None,
        imports: &[],
    };
    &ROW
}

/// Two components of one name are one tag, and the runtime defines one
/// element per tag: the refusal names both files and what to do.
#[test]
fn a_tag_that_names_two_components_is_said_with_both_files() {
    let message = shared_tag("x-row", row(), other_row()).expect("two components");
    assert!(
        message.starts_with("rahti[RAHTI_TAG_TWO_COMPONENTS]: `<x-row>`"),
        "{message}"
    );
    assert!(message.contains("src/components/row.rs#Row"), "{message}");
    assert!(
        message.contains("src/components/admin/row.rs#Row"),
        "{message}"
    );
    assert!(message.contains("Rename one of the functions"), "{message}");
}

/// The same component written twice is one component.
#[test]
fn a_tag_written_twice_for_one_component_is_not_refused() {
    assert_eq!(shared_tag("x-row", row(), row()), None);

    let mut uses = Uses::new();
    uses.tag("x-list", list);
    uses.tag("x-row", row);
    let entries = [Entry {
        key: "src/app/page.rs",
        html: Html::__using("<x-list></x-list><x-row></x-row>".to_string(), uses),
    }];
    // The page names `x-row`, and so does the list it writes: one component.
    assert!(route_shared_tag(&entries, &Uses::new()).is_none());
    let mut composed = Uses::new();
    composed.tag("x-row", other_row);
    assert_eq!(route_shared_tag(&entries, &composed).unwrap().0, "x-row");
}

/// A layout and its page are two files of one route, and a definition a tag
/// reaches is part of it too.
#[test]
fn a_route_finds_a_shared_tag_across_its_files_and_definitions() {
    let using = |tag: &'static str, definition: fn() -> &'static Definition| {
        let mut uses = Uses::new();
        uses.tag(tag, definition);
        uses
    };
    let across_files = [
        Entry {
            key: "src/app/layout.rs",
            html: Html::__using("<x-row></x-row><slot />".to_string(), using("x-row", row)),
        },
        Entry {
            key: "src/app/page.rs",
            html: Html::__using("<x-row></x-row>".to_string(), using("x-row", other_row)),
        },
    ];
    let (tag, ..) = route_shared_tag(&across_files, &Uses::new()).expect("a layout and a page");
    assert_eq!(tag, "x-row");

    // The page's own `x-row` against the one its list imports.
    let mut uses = using("x-list", list);
    uses.tag("x-row", other_row);
    let through_a_definition = [Entry {
        key: "src/app/page.rs",
        html: Html::__using("<x-list></x-list><x-row></x-row>".to_string(), uses),
    }];
    let (tag, first, second) =
        route_shared_tag(&through_a_definition, &Uses::new()).expect("a definition");
    assert_eq!(tag, "x-row");
    assert_ne!(first.key, second.key);
}

#[test]
fn recursive_imports_are_prepared_once_and_server_composition_stays_live() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    static EDGES: AtomicUsize = AtomicUsize::new(0);
    static FIXED: Definition = Definition {
        key: "fixed",
        template: "<!-- </ScRiPt> \"\n",
        imports: &[
            ("x-self", || &FIXED),
            ("x-live", || {
                EDGES.fetch_add(1, Ordering::SeqCst);
                &LIVE
            }),
        ],
        compose: None,
    };
    inventory::submit! { RegisteredDefinition(&FIXED) }
    static LIVE: Definition = Definition {
        key: "live",
        template: "",
        imports: &[],
        compose: Some(|| {
            Html::from_raw(format!("<p>{}</p>", CALLS.fetch_add(1, Ordering::SeqCst)))
        }),
    };
    let mut uses = Uses::new();
    uses.tag("x-fixed", || &FIXED);
    let entries = [Entry {
        key: "page",
        html: Html::__using("<x-fixed></x-fixed>".into(), uses),
    }];
    for i in 0..2 {
        let mut doc = String::new();
        write_description(&entries, None, None, &mut doc);
        let json = doc
            .split_once("pp-app>")
            .unwrap()
            .1
            .strip_suffix("</script>")
            .unwrap();
        assert!(!json.to_ascii_lowercase().contains("</script"));
        assert!(!json.contains("<!"));
        let data: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(data["components"]["fixed"]["template"], FIXED.template);
        assert_eq!(
            data["components"]["live"]["template"],
            format!("<p>{i}</p>")
        );
        assert_eq!(json.matches("\"fixed\":{\"template\"").count(), 1);
    }
    assert_eq!(EDGES.load(Ordering::SeqCst), 1);
    assert!(LIVE.prepared().is_none());
}

#[test]
fn description_escapes_match_the_scalar_writer_across_block_boundaries() {
    let controls: String = (0..32).map(char::from).collect();
    let unicode = "普通の文字列".repeat(4);
    for offset in 0..32 {
        for sample in [
            controls.as_str(),
            "<!----></sCrIpT>é🦀",
            r#"<span class="foo">\</span></script"#,
            "<</Script</scr<!<",
            unicode.as_str(),
        ] {
            let text = format!("{}{sample}{}", "a".repeat(offset), "z".repeat(20));
            let mut expected = Vec::new();
            let mut from = 0;
            for at in 0..text.len() {
                escape_at(text.as_bytes(), at, &mut from, &mut expected);
            }
            expected.extend_from_slice(&text.as_bytes()[from..]);
            let mut actual = Vec::new();
            json_contents(&text, &mut actual);
            assert_eq!(actual, expected, "offset {offset}, {sample:?}");
        }
    }
}

#[test]
fn quotes_after_short_runs_match_the_scalar_writer_at_every_length() {
    // Attribute-dense markup, cut at every length: a quote in each position
    // of a block, runs up to and past the short one, and an end that falls
    // inside the last bytes a short run may be copied from.
    let mut markup = String::new();
    for run in 0..40 {
        markup.push_str(&"a".repeat(run));
        markup.push('"');
        markup.push_str(&"b".repeat(run % 7));
        markup.push('\\');
    }
    markup.push_str(r#"<li class="row"><span class="id">7</span></li>"#);
    for start in [0, 1, 5, 17, 33] {
        for end in start..=markup.len() {
            let text = &markup[start..end];
            let mut expected = Vec::new();
            let mut from = 0;
            for at in 0..text.len() {
                escape_at(text.as_bytes(), at, &mut from, &mut expected);
            }
            expected.extend_from_slice(&text.as_bytes()[from..]);
            // Written after other output and into a buffer with no room, the
            // way a description is: the copy must not reach what is there.
            let mut actual = b"before".to_vec();
            actual.shrink_to_fit();
            json_contents(text, &mut actual);
            assert_eq!(&actual[..6], b"before");
            assert_eq!(&actual[6..], expected, "{start}..{end}");
            let parsed: String =
                serde_json::from_slice(&[b"\"", &actual[6..], b"\""].concat()).unwrap();
            assert_eq!(parsed, text);
        }
    }
}
