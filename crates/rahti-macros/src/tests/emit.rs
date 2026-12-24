//! What `html!` expands a template to, by what the template is.

use super::*;
use proc_macro2::TokenStream;
use std::str::FromStr;

const PAGE: &str = "src/app/page.rs";
const HELPER: &str = "src/lib/widgets.rs";
const COMPONENT: &str = "src/components/card.rs";

fn tokens(src: &str) -> TokenStream {
    TokenStream::from_str(src).unwrap_or_else(|e| panic!("{e}"))
}

/// The code `html!` writes for `src` in `file`, or the message it refuses
/// the template with.
fn expanded(src: &str, file: &str) -> Result<String, String> {
    STATICS.take();
    let parsed = parse::parse(tokens(src)).map_err(|e| e.msg)?;
    expand(parsed, file)
        .map(|out| out.to_string())
        .map_err(|e| e.msg)
}

fn code(src: &str, file: &str) -> String {
    expanded(src, file).unwrap_or_else(|msg| panic!("expected `{src}` to expand, got:\n{msg}"))
}

fn refused(src: &str, file: &str) -> String {
    match expanded(src, file) {
        Ok(out) => panic!("expected `{src}` to be refused, it expanded to:\n{out}"),
        Err(msg) => msg,
    }
}

/// The code a client component's template expands to, as `#[component]`
/// hands it over.
fn definition_code(src: &str) -> String {
    code(&format!("@component \"{COMPONENT}#Card\" {src}"), COMPONENT)
}

/// The static markup a template writes, as its record holds the pieces:
/// in order, quotes escaped, with each value written between them left out.
fn statics(src: &str, file: &str) -> String {
    let out = code(src, file);
    let at = out.find("statics : &").expect("a template record");
    out[at..].to_string()
}

/// No tag places a route file, so `pp.props` read in one is always
/// `undefined`: refused in the markup, a handler, a script, a nested
/// template and used whole.
#[test]
fn a_route_file_reading_props_is_refused() {
    for (src, read) in [
        ("<h1>{pp.props.title}</h1>", "`pp.props.title`"),
        (
            "<a onclick={go(pp.props.path)}>\"x\"</a>",
            "`pp.props.path`",
        ),
        ("<p>{pp?.props?.userName}</p>", "`pp.props.userName`"),
        (
            "<ul>@{html! { <li>{pp.props.row}</li> }}</ul>",
            "`pp.props.row`",
        ),
        (
            "<main><script>r##\"const { rows } = pp.props;\"##</script></main>",
            "`pp.props.rows`",
        ),
        (
            "<main><script>r##\"const all = pp.props;\"##</script></main>",
            "`pp.props`",
        ),
    ] {
        for file in [PAGE, "src/app/layout.rs"] {
            let msg = refused(src, file);
            assert!(
                msg.starts_with(&format!("rahti[RAHTI_PROPS_IN_ROUTE_FILE]: {read}")),
                "{file}: {src}\n{msg}"
            );
        }
    }
    let msg = refused("<p>{pp.props.userName}</p>", PAGE);
    assert!(msg.contains("`@{user_name}` in the markup"), "{msg}");
    let msg = refused("<main>{pp.props.children}</main>", "src/app/layout.rs");
    assert!(
        msg.starts_with("rahti[RAHTI_CHILDREN_AS_PROP]: this route file reads"),
        "{msg}"
    );
}

/// What only looks like that read stays: a component declared in a page's
/// file, a name of the page's own, and the words in text or a string.
#[test]
fn ordinary_code_beside_props_is_kept() {
    code(
        "@component \"src/app/page.rs#Row\" <li>{pp.props.title}</li>",
        PAGE,
    );
    for src in [
        "<p>\"Read pp.props.title in a component\"</p>",
        "<p>{\"pp.props.title\"}</p>",
        "<main>{chart.props.title}<script>r##\"const chart = { props: { title: 1 } };\"##</script></main>",
        "<main><script>r##\"\n// pp.props is a component's\nconst n = 1;\n\"##</script></main>",
    ] {
        code(src, PAGE);
    }
}

#[test]
fn static_markup_folds_into_one_write() {
    let out = code(r#"<main><h1>"Hello"</h1><p>"world"</p></main>"#, HELPER);
    assert_eq!(out.matches("hot :: fixed").count(), 1, "{out}");
    assert!(
        out.contains(":: rahti :: Html :: from_raw (__rahti)"),
        "{out}"
    );
    assert!(!out.contains("__rahti_uses"), "{out}");
}

#[test]
fn interpolation_splits_the_static_runs_and_carries_what_the_value_uses() {
    let out = code(r#"<p>"Hi "@{name}"!"</p>"#, HELPER);
    assert_eq!(out.matches("hot :: fixed").count(), 2, "{out}");
    assert!(out.contains(":: rahti :: client :: used"), "{out}");
    assert!(
        out.contains(":: rahti :: Html :: __using (__rahti , __rahti_uses)"),
        "{out}"
    );
}

#[test]
fn an_attribute_expression_writes_the_whole_attribute() {
    let out = code(r#"<a href=@{url}>"x"</a>"#, HELPER);
    assert!(out.contains(":: rahti :: attribute (\" href\""), "{out}");
    assert!(out.contains("false , & mut __rahti"), "{out}");
    let out = code(r#"<input disabled=@{off} />"#, HELPER);
    assert!(out.contains("true , & mut __rahti"), "{out}");
}

#[test]
fn a_spread_builds_the_open_tag_and_a_handler_keeps_its_inert_name() {
    let out = code(
        r#"<button class="b" onclick={save()} @{..attrs}>"Save"</button>"#,
        PAGE,
    );
    assert!(out.contains("AttrList :: new ()"), "{out}");
    assert!(out.contains("set_quoted (\"class\" , \"b\")"), "{out}");
    assert!(
        out.contains("set_source (\"pp-onclick\" , \"{save()}\")"),
        "{out}"
    );
    assert!(out.contains("AttrList :: spread"), "{out}");
}

#[test]
fn children_render_the_children_binding_and_carry_its_uses() {
    let out = code(r#"<main>@{children}</main>"#, "src/app/layout.rs");
    assert!(
        out.contains(":: rahti :: client :: used (& children , & mut __rahti_uses)"),
        "{out}"
    );
}

#[test]
fn a_component_tag_calls_through_its_companion() {
    let out = code(r#"<div><Card title="Hi" count=@{n} /></div>"#, HELPER);
    assert!(out.contains("Card :: __rahti_call (Card , Card {"), "{out}");
    assert!(out.contains("title : \"Hi\""), "{out}");
    assert!(out.contains("count : (n)"), "{out}");
    assert!(out.contains("Default :: default ()"), "{out}");
    assert!(out.contains("clippy :: needless_update"), "{out}");
    // The nested writer carries child imports and its prepared plan.
    assert!(out.contains("__rahti_nested . write"), "{out}");
    assert!(out.contains("& mut __rahti_uses"), "{out}");
}

#[test]
fn component_children_become_the_children_field() {
    let out = code(r#"<div><Card><p>"inside"</p></Card></div>"#, HELPER);
    assert!(out.contains("children :"), "{out}");
    assert!(statics(r#"<div><Card><p>"inside"</p></Card></div>"#, HELPER).contains("inside"));
}

/// A template that is one component tag is the component's markup, handed
/// on as it was returned: no buffer of its own to copy it into.
#[test]
fn a_template_of_one_component_tag_is_its_value() {
    let out = code("<Cell n=@{n} />", HELPER);
    assert!(out.contains("__rahti_call"), "{out}");
    assert!(!out.contains("Html :: __buffer"), "{out}");
    let out = code("<li><Cell n=@{n} /></li>", HELPER);
    assert!(out.contains("Html :: __buffer"), "{out}");
}

/// A component's tag is a call, server or client alike: each `{…}` prop is
/// a field of its props, filled by the binding, and `key` and `pp-ref` are
/// written on the tag it renders. Only a client component takes client code.
#[test]
fn a_component_tag_is_a_call_with_its_client_code() {
    let src = r#"<main><UserCard label="New" value={word} aria_label={tip} type={kind} on_pick={pick} key={id}>"text"</UserCard></main>"#;
    let out = code(src, PAGE);
    assert!(
        out.contains(":: rahti :: client :: takes_client_code :: < UserCard > ()"),
        "{out}"
    );
    for field in [
        "on_pick : :: rahti :: client :: FromBinding :: __binding (\"{pick}\")",
        "value : :: rahti :: client :: FromBinding :: __binding (\"{word}\")",
        "aria_label : :: rahti :: client :: FromBinding :: __binding (\"{tip}\")",
        "r#type : :: rahti :: client :: FromBinding :: __binding (\"{kind}\")",
    ] {
        assert!(out.contains(field), "{field}: {out}");
    }
    assert!(!out.contains("value=\\\"{word}\\\""), "{out}");
    assert!(
        out.contains(":: rahti :: client :: with_attributes (UserCard :: __rahti_call"),
        "{out}"
    );
    assert!(out.contains("\" key=\\\"{id}\\\"\""), "{out}");
}

/// Every tag is checked to pass each prop its component requires, by the
/// Rust names it writes them under, children included.
#[test]
fn a_component_tag_is_checked_to_pass_what_its_component_requires() {
    let out = code(
        r#"<main><Card count=@{n} type="a" value={word} key={id}><p>"x"</p></Card></main>"#,
        PAGE,
    );
    assert!(
        out.contains("const _ : () = :: rahti :: client :: require (< Card as :: rahti :: client :: Required > :: PROPS , & [\"count\" , \"type\" , \"value\" , \"children\"] ,) ;"),
        "{out}"
    );
    // A server component's tag is checked the same way.
    let out = code(r#"<main><Card /></main>"#, PAGE);
    assert!(
        out.contains("require (< Card as :: rahti :: client :: Required > :: PROPS , & [] ,)"),
        "{out}"
    );
}

/// A Rust prop is a field of the call, checked against its parameter.
#[test]
fn a_rust_prop_is_a_field_of_the_call() {
    let out = code(r#"<main><Card count=@{n + 1} /></main>"#, PAGE);
    assert!(
        out.contains("Card :: __rahti_call (Card , Card { count : (n + 1) ,"),
        "{out}"
    );
    assert!(!out.contains("takes_client_code"), "{out}");
}

#[test]
fn a_prop_is_its_field_and_a_keyword_is_raw() {
    let out = code(r#"<main><Card user_name=@{n} type=@{t} /></main>"#, PAGE);
    assert!(out.contains("user_name : (n)"), "{out}");
    assert!(out.contains("r#type : (t)"), "{out}");
}

/// A tag's children are rendered here, into this template's own buffer, and
/// handed over as `children`.
#[test]
fn a_component_tags_children_are_written_in_this_template() {
    let src = r#"<main><Card><p>@{title}</p></Card></main>"#;
    let out = code(src, PAGE);
    assert!(
        out.contains(":: rahti :: client :: used (& (title)"),
        "{out}"
    );
    assert!(out.contains("children : {"), "{out}");
    let markup = statics(src, PAGE);
    assert!(markup.contains("<p>"), "{markup}");
    assert!(!markup.contains("<Card>"), "{markup}");
}

/// Where only markup rendered on the server works, the call says so.
#[test]
fn a_component_in_a_select_or_a_loading_file_renders_on_the_server() {
    let out = code(r#"<select><Options /></select>"#, PAGE);
    assert!(
        out.contains(":: rahti :: client :: renders_in_select :: < Options > ()"),
        "{out}"
    );
    let out = code(r#"<div><Spinner /></div>"#, "src/app/users/loading.rs");
    assert!(
        out.contains(":: rahti :: client :: renders_while_loading :: < Spinner > ()"),
        "{out}"
    );
}

#[test]
fn a_dynamic_tag_names_no_definition() {
    let out = code(r#"<main><x-dynamic is={which} /></main>"#, PAGE);
    assert!(!out.contains("__rahti_uses . tag"), "{out}");
}

#[test]
fn a_client_definition_is_one_static() {
    let out = definition_code(
        r###"<div class="card"><Row n={pp.props.n}></Row><script>r##"const [open, setOpen] = pp.state(false);"##</script></div>"###,
    );
    assert!(
        out.contains("static __RAHTI_DEFINITION : :: rahti :: client :: Definition"),
        "{out}"
    );
    assert!(
        out.contains("key : \"src/components/card.rs#Card\""),
        "{out}"
    );
    assert!(
        out.contains(r#"<div class=\"card\"><x-row n=\"{pp.props.n}\"></x-row>"#),
        "{out}"
    );
    assert!(out.contains("pp-script"), "{out}");
    assert!(
        out.contains("(\"x-row\" , :: rahti :: client :: nested_definition :: < Row > as fn () -> & 'static :: rahti :: client :: Definition)"),
        "{out}"
    );
    assert!(out.contains("& __RAHTI_DEFINITION"), "{out}");
    // Written once, not per request.
    assert!(!out.contains("hot :: fixed"), "{out}");
    assert!(!out.contains("Html :: __buffer"), "{out}");
}

#[test]
fn a_client_definition_imports_a_tag_once() {
    let out = definition_code(r#"<div>{pp.props.a}<Row /><Row /></div>"#);
    assert_eq!(
        out.matches("nested_definition :: < Row > as").count(),
        1,
        "{out}"
    );
}

/// A server value in a client definition's markup is a prop of its tag; one
/// in its script is refused.
#[test]
fn a_client_definitions_server_value_is_a_prop() {
    let out = code(
        &format!(
            "@component \"{COMPONENT}#Card\" [label] <div>{{pp.props.a}}@{{label}}@{{label.len()}}</div>"
        ),
        COMPONENT,
    );
    assert!(
        out.contains(
            "template : \"<div>{pp.props.a}{pp.props.label}{pp.props.rahtiValue0}</div>\""
        ),
        "{out}"
    );
    let script_out = code(
        &format!(
            "@component \"{COMPONENT}#Card\" [label] <div><script>r##\"const a = @{{label}}; const b = @{{ui}};\"##</script></div>"
        ),
        COMPONENT,
    );
    assert!(
        script_out.contains("const a = pp.props.label; const b = pp.props.rahtiValue0;"),
        "{script_out}"
    );
    let msg = refused(
        &format!("@component \"{COMPONENT}#Card\" <div @{{..attrs}}>{{pp.props.a}}</div>"),
        COMPONENT,
    );
    assert!(msg.contains("RAHTI_SERVER_VALUE_IN_CLIENT"), "{msg}");
}

#[test]
fn a_script_is_registered_under_its_component() {
    let out =
        definition_code(r###"<div><script>r##"const [n, setN] = pp.state(0);"##</script></div>"###);
    assert!(out.contains("ClientKind :: Script"), "{out}");
    assert!(out.contains("function Card("), "{out}");
    assert!(out.contains("props_only : false"), "{out}");
}

#[test]
fn a_script_reading_only_props_is_registered_as_one() {
    let out = definition_code(
        r###"<div>{label}<script>r##"const label = pp.props.title.toUpperCase();"##</script></div>"###,
    );
    assert!(out.contains("props_only : true"), "{out}");
}

#[test]
fn a_route_script_is_named_after_its_file() {
    let out = code(
        r###"<main><script>r##"const [n, setN] = pp.state(@{start});"##</script></main>"###,
        PAGE,
    );
    let id = component::identifier(PAGE).unwrap();
    assert!(out.contains(&format!("function {id}(")), "{out}");
    assert!(out.contains("write_script_data"), "{out}");
}

#[test]
fn a_react_hook_name_is_refused() {
    let msg = refused(
        r###"<main><script>r##"const save = pp.callback(() => 1, []);"##</script></main>"###,
        PAGE,
    );
    assert!(msg.contains("RAHTI_UNKNOWN_HOOK"), "{msg}");
    assert!(msg.contains("a plain function"), "{msg}");
}

#[test]
fn a_name_nothing_supplies_is_refused_in_a_client_component() {
    let msg = refused(
        &format!(
            "@component \"{COMPONENT}#Card\" <div>{{coutn}}<script>r##\"const [count] = pp.state(0);\"##</script></div>"
        ),
        COMPONENT,
    );
    assert!(msg.contains("coutn"), "{msg}");
}

#[test]
fn a_name_nothing_supplies_is_refused_beside_a_route_script() {
    let msg = refused(
        r###"<main>{coutn}<script>r##"const [count] = pp.state(0);"##</script></main>"###,
        PAGE,
    );
    assert!(msg.contains("coutn"), "{msg}");
}

/// A helper in a route file builds markup that reads the file's script,
/// which the helper's own template cannot see: its names are not checked.
#[test]
fn a_route_helper_without_the_script_reads_the_files_names() {
    code(r#"<li>{count}</li>"#, PAGE);
}

#[test]
fn a_script_awaiting_at_its_top_level_is_refused_with_the_fix() {
    let msg = refused(
        r###"<section><script>r##"const rows = await pp.rpc("rows", {});"##</script></section>"###,
        PAGE,
    );
    assert!(
        msg.contains("`await` at its top level is not allowed"),
        "{msg}"
    );
    assert!(msg.contains("call that from an effect"), "{msg}");
}

#[test]
fn a_script_awaiting_inside_a_function_is_registered() {
    let out = code(
        r###"<section><script>r##"
            const [rows, setRows] = pp.state([]);
            async function load() { setRows(await pp.rpc("rows", {})); }
            pp.effect(() => { load(); }, []);
        "##</script></section>"###,
        PAGE,
    );
    assert!(out.contains("ClientCode"), "{out}");
}

#[test]
fn a_question_about_a_server_value_wraps_that_value() {
    let mut parsed = parse::parse(tokens(
        "<div><script>r##\"const [a, setA] = pp.state(@{first}); const [b, setB] = pp.state(@{second});\"##</script></div>",
    ))
    .ok()
    .unwrap();
    let script = parsed.client_code[0].key.clone();
    let question = state_types::SeedProbe {
        script,
        index: 1,
        tokens: quote! { question(); },
    };
    ask_about_seeds(&mut parsed.ops, &[question]);
    let values = parsed
        .ops
        .iter()
        .find_map(|op| match op {
            Op::ScriptData(values) => Some(values),
            _ => None,
        })
        .unwrap();
    assert_eq!(values[0].to_string(), "first");
    assert_eq!(
        values[1].to_string(),
        quote! {
            match ::core::convert::identity(second) {
                __rahti_seed => {
                    question();
                    __rahti_seed
                }
            }
        }
        .to_string()
    );
}

#[test]
fn an_origin_names_the_file_and_line_and_is_left_out_of_a_release_build() {
    let parsed = parse::parse(tokens(r###"<section><p>{team.name}</p></section>"###))
        .unwrap_or_else(|e| panic!("{}", e.msg));
    let out = origin(
        &parsed.client_code[0],
        "src/app/teams/page.rs",
        42,
        "src/app/teams/page.rs",
    )
    .to_string();
    assert!(out.contains("# [cfg (debug_assertions)]"), "{out}");
    assert!(out.contains("ClientOrigin"), "{out}");
    assert!(out.contains("key : \"team.name\""), "{out}");
    assert!(out.contains("file : \"src/app/teams/page.rs\""), "{out}");
    assert!(out.contains("line : 42u32"), "{out}");
    // The component a runtime message names: here, the route file.
    assert!(
        out.contains("component : \"src/app/teams/page.rs\""),
        "{out}"
    );
}

/// A build with debug assertions writes each piece of static markup through
/// the template's record, where a development server can replace it, and a
/// release build writes the literal.
#[test]
fn static_markup_is_written_through_the_template_record_in_a_debug_build() {
    let out = code(r#"<main><p>"hello "@{name}"."</p></main>"#, HELPER);
    assert_eq!(out.matches(":: rahti :: hot :: fixed").count(), 2, "{out}");
    assert_eq!(
        out.matches("# [cfg (not (debug_assertions))] __rahti . push_str")
            .count(),
        2,
        "{out}"
    );
    assert!(out.contains("& __RAHTI_TEMPLATE , 0usize"), "{out}");
    assert!(out.contains("& __RAHTI_TEMPLATE , 1usize"), "{out}");
    let (first, second) = (out.find("hello").unwrap(), out.find(".</p>").unwrap());
    assert!(first < second, "{out}");
    assert!(
        out.contains(":: rahti :: hot :: Registered (& __RAHTI_TEMPLATE)"),
        "{out}"
    );
    assert!(!out.contains("late :"), "{out}");
    assert!(STATICS.take().is_empty());
}

#[test]
fn segmented_plans_keep_dynamic_expressions_out_of_shared_initializers() {
    let mixed = code(
        r#"<main><Logo /><p>@{request_name()}</p><a href=@{url()}>"Go"</a></main>"#,
        PAGE,
    );
    assert!(mixed.contains("SegmentPlan"), "{mixed}");
    assert_eq!(mixed.matches("request_name ()").count(), 1);
    assert_eq!(mixed.matches("url ()").count(), 1);
    for src in [
        r#"<p>@{name}</p>"#,
        r#"<main><Logo />@{a}@{b}@{c}@{d}@{e}</main>"#,
        r#"<main><Logo label=@{name} />@{a}@{b}@{c}@{d}</main>"#,
        r#"<main><Logo /><p @{..attrs}>@{name}</p></main>"#,
    ] {
        assert!(!code(src, PAGE).contains("SegmentPlan"), "{src}");
    }
}
