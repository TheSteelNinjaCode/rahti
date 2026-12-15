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
    // Headed as `#[component]` heads a client component's definition: each
    // `pp.props.name` the markup reads is a parameter of that name.
    let mut params: Vec<String> = Vec::new();
    for (at, _) in src.match_indices("pp.props.") {
        let name: String = src[at + "pp.props.".len()..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        let name = rahti_js::template::rust_name(&name);
        if !params.contains(&name) {
            params.push(name);
        }
    }
    let params = params.join(" ");
    code(
        &format!("@component \"{COMPONENT}#Card\" [{params}] [] @client {src}"),
        COMPONENT,
    )
}

/// The static markup a template writes, as its record holds the pieces:
/// in order, quotes escaped, with each value written between them left out.
fn statics(src: &str, file: &str) -> String {
    let out = code(src, file);
    let at = out.find("statics : &").expect("a template record");
    out[at..].to_string()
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
    let out = code(r#"<p>"Hi "{pp.props.name}"!"</p>"#, HELPER);
    assert_eq!(out.matches("hot :: fixed").count(), 2, "{out}");
    assert!(out.contains(":: rahti :: client :: used"), "{out}");
    assert!(
        out.contains(":: rahti :: Html :: __using (__rahti , __rahti_uses)"),
        "{out}"
    );
}

#[test]
fn an_attribute_expression_writes_the_whole_attribute() {
    let out = code(r#"<a href={pp.props.url}>"x"</a>"#, HELPER);
    assert!(out.contains(":: rahti :: attribute (\" href\""), "{out}");
    assert!(out.contains("false , & mut __rahti"), "{out}");
    let out = code(r#"<input disabled={pp.props.off} />"#, HELPER);
    assert!(out.contains("true , & mut __rahti"), "{out}");
}

#[test]
fn a_spread_builds_the_open_tag_and_a_handler_keeps_its_inert_name() {
    let out = code(
        r#"<button class="b" onclick={save()} {...pp.props.attrs}>"Save"</button>"#,
        PAGE,
    );
    assert!(out.contains("AttrList :: new ()"), "{out}");
    assert!(out.contains("set_source (\"class\" , \"b\")"), "{out}");
    assert!(
        out.contains("set_source (\"pp-onclick\" , \"{save()}\")"),
        "{out}"
    );
    assert!(out.contains("AttrList :: spread"), "{out}");
}

#[test]
fn children_render_the_children_binding_and_carry_its_uses() {
    let out = code(r#"<main>{pp.props.children}</main>"#, "src/app/layout.rs");
    assert!(
        out.contains(":: rahti :: client :: used (& children , & mut __rahti_uses)"),
        "{out}"
    );
}

#[test]
fn a_component_tag_calls_through_its_companion() {
    let out = code(
        r#"<div><Card title="Hi" count={pp.props.n} /></div>"#,
        HELPER,
    );
    assert!(out.contains("Card :: __rahti_call (Card , Card {"), "{out}");
    assert!(out.contains("title : \"Hi\""), "{out}");
    assert!(out.contains("count : (n)"), "{out}");
    assert!(out.contains("Default :: default ()"), "{out}");
    assert!(out.contains("clippy :: needless_update"), "{out}");
    // What the component's markup uses goes up with this template's.
    assert!(out.contains(":: rahti :: client :: used (&"), "{out}");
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
    let out = code("<Cell n={pp.props.n} />", HELPER);
    assert!(out.contains("__rahti_call"), "{out}");
    assert!(!out.contains("with_capacity"), "{out}");
    let out = code("<li><Cell n={pp.props.n} /></li>", HELPER);
    assert!(out.contains("with_capacity"), "{out}");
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
        r#"<main><Card count={pp.props.n} type="a" value={word} key={id}><p>"x"</p></Card></main>"#,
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
    let out = code(r#"<main><Card count={pp.props.total} /></main>"#, PAGE);
    assert!(
        out.contains("Card :: __rahti_call (Card , Card { count : (total) ,"),
        "{out}"
    );
    assert!(!out.contains("takes_client_code"), "{out}");
}

#[test]
fn a_prop_is_its_field_and_a_keyword_is_raw() {
    let out = code(
        r#"<main><Card user_name={pp.props.n} type={pp.props.t} /></main>"#,
        PAGE,
    );
    assert!(out.contains("user_name : (n)"), "{out}");
    assert!(out.contains("r#type : (t)"), "{out}");
}

/// A tag's children are rendered here, into this template's own buffer, and
/// handed over as `children`.
#[test]
fn a_component_tags_children_are_written_in_this_template() {
    let src = r#"<main><Card><p>{pp.props.title}</p></Card></main>"#;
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
        out.contains("(\"x-row\" , :: rahti :: client :: definition_of :: < Row > as fn () -> & 'static :: rahti :: client :: Definition)"),
        "{out}"
    );
    assert!(out.contains("& __RAHTI_DEFINITION"), "{out}");
    // Written once, not per request.
    assert!(!out.contains("hot :: fixed"), "{out}");
    assert!(!out.contains("with_capacity"), "{out}");
}

#[test]
fn a_client_definition_imports_a_tag_once() {
    let out = definition_code(r#"<div>{pp.props.a}<Row /><Row /></div>"#);
    assert_eq!(
        out.matches("definition_of :: < Row > as").count(),
        1,
        "{out}"
    );
}

/// A client definition reads its parameters and its body's `let`s as props.
#[test]
fn a_client_definitions_values_are_its_props() {
    let out = code(
        &format!(
            "@component \"{COMPONENT}#Card\" [a label] [size] @client <div>{{pp.props.a}}{{pp.props.label}}{{pp.props.size}}</div>"
        ),
        COMPONENT,
    );
    assert!(
        out.contains("template : \"<div>{pp.props.a}{pp.props.label}{pp.props.size}</div>\""),
        "{out}"
    );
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
        r###"<main><script>r##"const [n, setN] = pp.state(pp.props.start);"##</script></main>"###,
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
        "<div><script>r##\"const [a, setA] = pp.state(pp.props.first); const [b, setB] = pp.state(pp.props.second);\"##</script></div>",
    ))
    .ok()
    .unwrap();
    rahti_js::template::into_route(&mut parsed).ok().unwrap();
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
    // A value read whole is sent as it is, so its question is asked of it.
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
    let out = code(r#"<main><p>"hello "{pp.props.name}"."</p></main>"#, HELPER);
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

/// In a route file a lone `{pp.props.userName}` is the Rust value
/// `user_name`, written on the server.
#[test]
fn a_lone_props_path_in_a_route_file_is_its_rust_value() {
    let out = code(
        r#"<main><p title={pp.props.userName}>{pp.props.userName}</p></main>"#,
        "src/app/page.rs",
    );
    assert!(
        out.contains("render_into (:: rahti :: client :: used (& (user_name)"),
        "{out}"
    );
    assert!(!out.contains("pp.props"), "{out}");
}

/// A route file's JavaScript reads `pp.props.name`: each Rust value it
/// names is sent once in the script's data, cut down to the fields read.
#[test]
fn a_route_files_javascript_reads_its_rust_values_as_props() {
    let out = code(
        r###"<main><b>{pp.props.count + 1}</b><script>r##"const [n, setN] = pp.state(pp.props.team.size);"##</script></main>"###,
        "src/app/page.rs",
    );
    // The binding is looked up as written, and reads the script's props.
    assert!(out.contains("key : \"pp.props.count + 1\""), "{out}");
    assert!(out.contains("return (\\n__pp_props.count + 1\\n)"), "{out}");
    assert!(
        out.contains("const __pp_props = { count: __pp_server[0], team: __pp_server[1], }; const [n, setN] = pp.state(__pp_props.team.size);"),
        "{out}"
    );
    // A value read whole is sent as it is; one read in part, cut down.
    assert!(!out.contains("project (& count"), "{out}");
    assert!(out.contains("& (count) as & dyn"), "{out}");
    assert!(
        out.contains(":: rahti :: client :: project (& team , & [& [\"size\"]])"),
        "{out}"
    );
}

/// A route file whose markup reads a Rust value in JavaScript and has no
/// `<script>` is given one to carry it.
#[test]
fn a_route_file_without_a_script_is_given_one_for_its_props() {
    let out = code(
        r#"<main><b>{pp.props.count + 1}</b></main>"#,
        "src/app/page.rs",
    );
    assert!(
        out.contains("const __pp_props = { count: __pp_server[0], };"),
        "{out}"
    );
    assert!(out.contains("<script pp-script="), "{out}");
}

/// A route file's `pp.props` holds only the values its code names, so the
/// whole of it is refused.
#[test]
fn a_route_file_reading_the_whole_props_is_refused() {
    let msg = refused(
        r#"<main><b>{JSON.stringify(pp.props)}</b></main>"#,
        "src/app/page.rs",
    );
    assert!(msg.contains("RAHTI_ROUTE_PROPS_WHOLE"), "{msg}");
}
