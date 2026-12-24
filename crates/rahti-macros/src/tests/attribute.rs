//! What `#[component]` does to the function it is written on.

use super::*;
use proc_macro2::TokenStream;
use std::str::FromStr;

const FILE: &str = "src/components/user_card.rs";

fn ts(src: &str) -> TokenStream {
    TokenStream::from_str(src).expect("test source does not tokenize")
}

/// Expand the attribute over a function, as the compiler would.
fn expanded(item: &str) -> String {
    match expand(TokenStream::new(), ts(item), FILE) {
        Ok(out) => out.to_string(),
        Err(err) => panic!("expected `{item}` to expand, got:\n{}", err.msg),
    }
}

fn error(item: &str) -> String {
    error_with("", item)
}

fn error_with(attr: &str, item: &str) -> String {
    match expand(ts(attr), ts(item), FILE) {
        Ok(out) => panic!("expected a failure, it expanded to:\n{out}"),
        Err(err) => err.msg,
    }
}

/// The key the markup is handed: the file and the function.
fn id(function: &str) -> String {
    component::definition_key(FILE, function)
}

// ------------------------------------------------------------------ naming

#[test]
fn the_markup_is_named_after_the_function() {
    let out = expanded("pub fn UserCard(name: &str) -> Html { html! { <article>x</article> } }");
    assert!(
        out.contains(&format!("@ component \"{}\"", id("UserCard"))),
        "{out}"
    );
}

/// Nothing else about the function changes — the props, the body and the
/// return type are the author's.
#[test]
fn the_function_is_otherwise_untouched() {
    let out = expanded(
        "pub fn UserCard(name: &str, children: Html) -> Html { html! { <article>@{children}</article> } }",
    );
    assert!(out.contains("pub fn UserCard"), "{out}");
    assert!(out.contains("name : & str"), "{out}");
    assert!(out.contains("children : Html"), "{out}");
    assert!(
        out.contains("article"),
        "the markup is passed through: {out}"
    );
}

/// PascalCase is the convention and rustc lints against it, so the attribute
/// silences the lint rather than every component file carrying an `#[allow]`.
#[test]
fn the_case_lint_is_silenced() {
    let out = expanded("fn UserCard() -> Html { html! { <p>x</p> } }");
    assert!(out.contains("non_snake_case"), "{out}");
}

#[test]
fn an_async_component_is_expanded_the_same_way() {
    let out = expanded("pub async fn UserCard() -> Html { html! { <article>x</article> } }");
    assert!(out.contains("async fn UserCard"), "{out}");
    assert!(out.contains("@ component"), "{out}");
}

// ------------------------------------------------- which block gets named

/// Both arms are the value the function hands back, so both are its root.
#[test]
fn every_branch_of_the_tail_is_named() {
    let out = expanded(
        "fn Badge(on: bool) -> Html { if on { html! { <b>on</b> } } else { html! { <i>off</i> } } }",
    );
    assert_eq!(out.matches("@ component").count(), 2, "{out}");
}

/// A block bound to a `let` is markup this component assembles, not the
/// component itself.
#[test]
fn a_fragment_built_on_the_way_is_not_named() {
    let out = expanded(
        "fn Badge() -> Html { let inner = html! { <i>x</i> }; html! { <b>@{inner}</b> } }",
    );
    assert_eq!(out.matches("@ component").count(), 1, "{out}");
    // The one that is named is the tail, not the `let`.
    let named = out.find("@ component").unwrap();
    assert!(out[named..].contains("@ { inner }"), "{out}");
}

#[test]
fn an_explicit_return_is_named() {
    let out = expanded("fn Badge() -> Html { return html! { <b>x</b> }; }");
    assert_eq!(out.matches("@ component").count(), 1, "{out}");
}

/// An `html!` interpolated inside the markup renders where its value is
/// placed, and is not the component's own.
#[test]
fn a_nested_block_is_not_named_again() {
    let out = expanded("fn Badge() -> Html { html! { <b>@{html! { <i>x</i> }}</b> } }");
    assert_eq!(out.matches("@ component").count(), 1, "{out}");
}

// ------------------------------------------------------- named-props shim

/// Beside the function, the attribute generates the companion a component
/// tag calls: a generic props struct sharing the function's name, whose
/// `__rahti_call` hands the fields to the function in declaration order.
#[test]
fn a_companion_struct_is_generated() {
    let out = expanded(
        "pub fn UserCard(name: &str, children: Html) -> Html { html! { <article>@{children}</article> } }",
    );
    assert!(out.contains("pub struct UserCard"), "{out}");
    assert!(out.contains("__rahti_call"), "{out}");
    assert!(out.contains("FnOnce"), "{out}");
}

/// The struct's fields are the parameters, in declaration order — the order
/// `__rahti_call` restores when it hands them to the function.
#[test]
fn the_shim_knows_the_parameters_in_order() {
    let out = expanded(
        "pub fn Card(title: &str, count: usize, children: Html) -> Html { html! { <b>x</b> } }",
    );
    let title = out.find("pub title").expect("a title field");
    let count = out.find("pub count").expect("a count field");
    let children = out.find("pub children").expect("a children field");
    assert!(title < count && count < children, "{out}");
    assert!(
        out.contains("(__rahti_props . title , __rahti_props . count , __rahti_props . children)"),
        "{out}"
    );
}

/// A `mut` pattern still names its parameter.
#[test]
fn a_mut_parameter_is_a_prop_by_its_name() {
    let out = expanded("fn Badge(mut label: String) -> Html { html! { <b>x</b> } }");
    assert!(out.contains("pub label"), "{out}");
}

/// The companion mirrors the function's visibility, so a private page-local
/// component does not export a public struct.
#[test]
fn the_shim_mirrors_the_visibility() {
    let out = expanded("fn Badge(label: &str) -> Html { html! { <b>x</b> } }");
    assert!(!out.contains("pub struct Badge"), "{out}");
    let out = expanded("pub(crate) fn Badge(label: &str) -> Html { html! { <b>x</b> } }");
    assert!(out.contains("pub (crate) struct Badge"), "{out}");
}

#[test]
fn a_component_with_no_props_still_gets_a_companion() {
    let out = expanded("pub fn Logo() -> Html { html! { <b>x</b> } }");
    assert!(out.contains("pub struct Logo"), "{out}");
    assert!(out.contains("__rahti_call"), "{out}");
}

#[test]
fn a_self_parameter_is_refused() {
    let msg = error("pub fn Badge(&self) -> Html { html! { <b>x</b> } }");
    assert!(msg.contains("free function"), "{msg}");
}

// ------------------------------------------------------------------ errors

#[test]
fn the_attribute_takes_no_arguments() {
    let msg = error_with("\"name\"", "fn Badge() -> Html { html! { <b>x</b> } }");
    assert!(msg.contains("takes no arguments"), "{msg}");
    assert!(msg.contains("<Card>"), "{msg}");
}

#[test]
fn it_goes_on_a_function() {
    let msg = error("struct Badge;");
    assert!(msg.contains("goes on a function"), "{msg}");
}

#[test]
fn a_component_is_pascal_case() {
    let msg = error("fn user_card() -> Html { html! { <b>x</b> } }");
    assert!(msg.contains("PascalCase"), "{msg}");
    assert!(msg.contains("`UserCard`"), "{msg}");
}

#[test]
fn a_component_returns_html() {
    let msg = error("fn Badge() { html! { <b>x</b> }; }");
    assert!(msg.contains("returns nothing"), "{msg}");
    assert!(msg.contains("-> Html"), "{msg}");
}

/// Building the markup into a `let` and returning that hides it from the
/// attribute, which then has nothing to name.
#[test]
fn a_component_has_to_end_in_its_markup() {
    let msg = error("fn Badge() -> Html { let out = html! { <b>x</b> }; out }");
    assert!(
        msg.contains("has to end with the markup it renders"),
        "{msg}"
    );
}

#[test]
fn a_component_that_renders_nothing_is_rejected() {
    let msg = error("fn Badge() -> Html { todo!() }");
    assert!(
        msg.contains("has to end with the markup it renders"),
        "{msg}"
    );
}

// ------------------------------------------------------ client components

const CLIENT: &str = r###"pub fn Counter(start: i64, label: &str) -> Html {
    html! { <div><button>{label}</button><script>r##"const [n, setN] = pp.state(pp.props.start); const label = pp.props.label;"##</script></div> }
}"###;

/// A template with a `<script>` is a client component's: its definition is
/// expanded beside the function, not in it, with the parameters it reads.
#[test]
fn a_client_component_has_its_definition_beside_the_function() {
    let out = expanded(CLIENT);
    assert!(
        out.contains(":: rahti :: client :: ClientComponent for Counter"),
        "{out}"
    );
    assert!(
        out.contains("fn definition () -> & 'static :: rahti :: client :: Definition"),
        "{out}"
    );
    // Through the file's own `html`, so its import is the one used.
    assert!(out.contains("Definition { html ! {"), "{out}");
    assert!(
        out.contains(&format!("@ component \"{}\" [start label]", id("Counter"))),
        "{out}"
    );
}

/// Statements before a client component's `html!` stay in the function so
/// computed `@{…}` values in its markup and script see the `let`s they name.
#[test]
fn a_client_component_keeps_statements_before_its_markup() {
    let out = expanded(
        r###"pub fn Toggle(class: &str) -> Html {
            let button_class = format!("btn {class}");
            let seed = class.len();
            html! {
                <button class=@{button_class}>
                    <script>r##"const n = @{seed};"##</script>
                </button>
            }
        }"###,
    );
    assert!(out.contains("let button_class = format !"), "{out}");
    assert!(out.contains("let seed = class . len ()"), "{out}");
    assert!(out.contains("\"rahti-value0\""), "{out}");
    assert!(out.contains("\"rahti-value1\""), "{out}");
}

/// A file that names the macro by its path keeps that path.
#[test]
fn a_client_definition_expands_through_the_path_it_was_written_by() {
    let out = expanded(&CLIENT.replace("    html! {", "    crate::rahti::html! {"));
    assert!(
        out.contains("Definition { crate :: rahti :: html ! {"),
        "{out}"
    );
    let out = expanded(
        &CLIENT
            .replace("    html! {", "    return html! {")
            .replace("</div> }", "</div> };"),
    );
    assert!(out.contains("Definition { html ! {"), "{out}");
}

/// Its function renders its tag, every parameter a prop.
#[test]
fn a_client_components_function_renders_its_tag() {
    let out = expanded(CLIENT);
    assert!(
        out.contains(":: rahti :: client :: render_tag (\"x-counter\""),
        "{out}"
    );
    assert!(
        out.contains("(\"start\" , :: rahti :: client :: ToProp :: to_prop (& start))"),
        "{out}"
    );
    assert!(out.contains(":: rahti :: Html :: empty ()"), "{out}");
}

/// Each `@{…}` of its markup that is not a parameter is worked out where the
/// tag renders, and handed as a prop of its own.
#[test]
fn a_client_components_computed_value_is_a_prop_of_its_tag() {
    let out = expanded(
        r###"pub fn Badge(name: &str) -> Html { html! { <b title=@{name}>@{initials(name)}<script>r##"const a = 1;"##</script></b> } }"###,
    );
    assert!(
        out.contains(
            "(\"rahti-value0\" , :: rahti :: client :: ToProp :: to_prop (& (initials (name))))"
        ),
        "{out}"
    );
    // A component that works one out is placed only where the server
    // renders its tag.
    assert!(!out.contains(":: rahti :: client :: Nests for"), "{out}");
}

/// A nested tag with a callback is checked as a browser call.
#[test]
fn a_component_in_a_client_components_markup_is_checked() {
    let out = expanded(
        r###"pub fn List(name: &str) -> Html { html! { <ul><Row label="a" count=@{name.len()} on_pick={pick} /><script>r##"const pick = () => {};"##</script></ul> } }"###,
    );
    assert!(
        out.contains(":: rahti :: client :: nests :: < Row > ()"),
        "{out}"
    );
    assert!(
        out.contains("Row :: __rahti_call (Row , Row { label : \"a\" , count : (name . len ()) , on_pick : :: rahti :: client :: FromBinding :: __binding (\"\") ,"),
        "{out}"
    ); // And checked to pass what `Row` requires.
    assert!(
        out.contains("require (< Row as :: rahti :: client :: Required > :: PROPS , & [\"label\" , \"count\" , \"on_pick\"] ,)"),
        "{out}"
    );
}

/// The companion is a server component's, one field per parameter, and
/// each prop is checked to be one the browser can read.
#[test]
fn a_client_components_props_are_checked_to_serialize() {
    let out = expanded(CLIENT);
    assert!(
        out.contains("pub start : __RahtiP0 , pub label : __RahtiP1"),
        "{out}"
    );
    // The prop's call is its check, reported once at the parameter's type.
    assert!(
        out.contains("(\"start\" , :: rahti :: client :: ToProp :: to_prop (& start))"),
        "{out}"
    );
    assert!(
        out.contains("(\"label\" , :: rahti :: client :: ToProp :: to_prop (& label))"),
        "{out}"
    );
    assert!(!out.contains("__rahti_prop :: < i64 >"), "{out}");
}

/// Only a server component renders where the server places it: a client
/// component does not implement `RendersOnServer`, and takes client code
/// on its tag.
#[test]
fn a_client_component_takes_client_code_and_a_server_component_does_not() {
    let out = expanded(CLIENT);
    assert!(
        out.contains(":: rahti :: client :: TakesClientCode for Counter"),
        "{out}"
    );
    assert!(!out.contains("RendersOnServer"), "{out}");

    let out = expanded("pub fn Badge(label: &str) -> Html { html! { <b>@{label}</b> } }");
    assert!(
        out.contains(":: rahti :: client :: RendersOnServer for Badge"),
        "{out}"
    );
    assert!(!out.contains("TakesClientCode"), "{out}");
}

#[test]
fn a_client_components_children_are_handed_to_its_tag() {
    let out = expanded(
        r###"pub fn Panel(children: Html) -> Html { html! { <div>@{children}<script>r##"const [a] = pp.state(0);"##</script></div> } }"###,
    );
    assert!(out.contains("& [] , children ,"), "{out}");
    // `children` is a field to fill, and no prop of the tag.
    assert!(out.contains("pub children : __RahtiP0"), "{out}");
    assert!(!out.contains("\"children\""), "{out}");
}

/// A client component's parameter is the type a server component's is:
/// `&str` borrows from the caller, and the tag writes it.
#[test]
fn a_client_prop_may_borrow() {
    let out =
        expanded(r###"pub fn Badge(label: &str) -> Html { html! { <b>{pp.props.label}</b> } }"###);
    assert!(
        out.contains("(\"label\" , :: rahti :: client :: ToProp :: to_prop (& label))"),
        "{out}"
    );
}

/// A parameter Rust spells raw, `r#type`, is a client prop as any other.
#[test]
fn a_raw_parameter_is_a_client_prop() {
    let out = expanded(
        r###"pub fn Field(r#type: &str) -> Html { html! { <div><b>{kind}</b><script>r##"const kind = pp.props.type;"##</script></div> } }"###,
    );
    assert!(
        out.contains("(\"type\" , :: rahti :: client :: ToProp :: to_prop (& r#type))"),
        "{out}"
    );
}

/// Each parameter's type is checked for the `Default` a tag that leaves the
/// prop out is handed, at the parameter, not at a tag.
#[test]
fn each_parameter_is_checked_for_a_default_at_its_type() {
    let out = expanded("pub fn Card(count: u32, item: Item) -> Html { html! { <p>x</p> } }");
    assert!(
        out.contains("a_tag_may_leave_out_this_prop_so_its_type_has_a_default :: < u32 > ()"),
        "{out}"
    );
    assert!(
        out.contains("a_tag_may_leave_out_this_prop_so_its_type_has_a_default :: < Item > ()"),
        "{out}"
    );
    // A borrowed, `impl` or generic parameter is left to a tag that omits it.
    for item in [
        "pub fn Card(user: &User) -> Html { html! { <p>x</p> } }",
        "pub fn Card(run: impl Fn()) -> Html { html! { <p>x</p> } }",
        "pub fn Card<T: Display>(value: T) -> Html { html! { <p>x</p> } }",
    ] {
        let out = expanded(item);
        assert!(
            !out.contains("a_tag_may_leave_out_this_prop_so_its_type_has_a_default"),
            "{item}: {out}"
        );
    }
}

#[test]
fn a_client_component_with_two_templates_is_refused() {
    let msg = error(
        r###"pub fn Badge(on: bool) -> Html { if on { html! { <b>{pp.props.on}</b> } } else { html! { <i>x</i> } } }"###,
    );
    assert!(msg.contains("RAHTI_CLIENT_TEMPLATES"), "{msg}");
}

#[test]
fn a_server_component_is_left_a_server_component() {
    let out = expanded("pub fn Badge(label: &str) -> Html { html! { <b>@{label}</b> } }");
    assert!(!out.contains("__rahti_definition"), "{out}");
    assert!(out.contains("__rahti_call"), "{out}");
}

/// The error is reported alongside the function, so everything that calls it
/// still resolves and the one real problem is the one rustc prints.
#[test]
fn a_failure_is_reported_as_an_item() {
    let err = Error {
        span: proc_macro2::Span::call_site(),
        msg: "boom".into(),
    };
    let out = to_compile_error_item(&err, rahti_js::explain::default::COMPONENT).to_string();
    assert!(out.contains("compile_error !"), "{out}");
    // It leaves with the attribute's code and the command that explains it.
    assert!(out.contains("rahti[RAHTI_COMPONENT_FORM]: boom"), "{out}");
    assert!(
        out.contains("run: cargo rahti explain RAHTI_COMPONENT_FORM"),
        "{out}"
    );
    assert!(
        out.trim_end().ends_with(';'),
        "an item, not an expression: {out}"
    );
}

// ------------------------------------------------------------------- props

/// The refusal an expansion carries beside the component, if any.
fn refusal(item: &str) -> Option<String> {
    let out = expanded(item);
    let at = out.find("compile_error !")?;
    Some(out[at..].to_string())
}

/// What a client component's props struct lists as required, as written.
fn required(item: &str) -> String {
    let out = expanded(item);
    let at = out
        .find("const PROPS")
        .unwrap_or_else(|| panic!("no `Required` in:\n{out}"));
    let end = out[at..].find(';').unwrap() + at;
    out[at..end].trim_end().to_string()
}

#[test]
fn a_prop_or_a_callback_outside_an_option_is_one_a_tag_has_to_pass() {
    let props = required(
        r###"pub fn Counted(label: &str, value: Prop<String>, title: Option<Prop<String>>, on_input: Callback<String>, on_close: Option<Callback>, children: Html) -> Html {
            html! { <label>@{label}{pp.props.value}{pp.props.title}@{children}</label> }
        }"###,
    );
    assert!(props.contains("(\"value\" ,"), "{props}");
    assert!(props.contains("(\"on_input\" ,"), "{props}");
    // Each carries the refusal the tag that leaves it out gets.
    assert!(
        props.contains("rahti[RAHTI_PROP_MISSING]: `<Counted>` is not passed `value`, which `Counted` declares as `value: Prop<String>`"),
        "{props}"
    );
    assert!(
        props.contains("`<Counted on_input={(value) => …} />`"),
        "{props}"
    );
    // An `Option` may be left out, and a value the server knows keeps its
    // default.
    for optional in ["\"title\"", "\"on_close\"", "\"label\"", "\"children\""] {
        assert!(!props.contains(optional), "{optional}: {props}");
    }
}

#[test]
fn a_server_component_requires_nothing() {
    let props = required(
        "pub fn Badge(label: &str, children: Html) -> Html { html! { <b>@{label}@{children}</b> } }",
    );
    assert!(props.ends_with("= & []"), "{props}");
}

#[test]
fn a_prop_a_tag_left_out_is_not_written() {
    let out = expanded(
        r###"pub fn Field(value: Option<Prop<String>>, note: Option<String>) -> Html {
            html! { <input value={pp.props.value} title={pp.props.note} /> }
        }"###,
    );
    assert!(
        out.contains("(\"value\" , :: rahti :: client :: optional_prop (& value))"),
        "{out}"
    );
    // The `Option` of a value is that value's, written `null` when `None`.
    assert!(
        out.contains("(\"note\" , :: rahti :: client :: ToProp :: to_prop (& note))"),
        "{out}"
    );
    // What the browser is sent is checked as the `Prop` itself.
    assert!(
        out.contains("__rahti_prop :: < Prop < String >> ()"),
        "{out}"
    );
}

#[test]
fn a_prop_the_component_reads_and_no_parameter_declares_is_refused() {
    let markup = refusal(
        r###"fn Counted(on_input: Callback<String>) -> Html {
            html! { <input value={pp.props.value} oninput={pp.props.onInput?.(event.currentTarget.value)} /> }
        }"###,
    )
    .expect("a markup read is refused");
    assert!(
        markup.contains("rahti[RAHTI_PROP_UNDECLARED]: `Counted` reads `pp.props.value`, and no parameter of `Counted` declares `value`"),
        "{markup}"
    );
    assert!(markup.contains("It declares `on_input`"), "{markup}");

    // In a script, and named as a tag writes it.
    let script = refusal(
        r###"fn Picker(label: &str) -> Html {
            html! { <div>@{label}<script>r##"const now = pp.props.onlineNow;"##</script></div> }
        }"###,
    )
    .expect("a script read is refused");
    assert!(
        script.contains(
            "reads `pp.props.onlineNow`, and no parameter of `Picker` declares `online_now`"
        ),
        "{script}"
    );
    assert!(script.contains("`online_now: Prop<T>`"), "{script}");
}

/// Children are placed, not read: the refusal names `@{children}` and never
/// offers a prop's types, whether or not the parameter is there.
#[test]
fn children_read_as_a_prop_are_told_where_they_go() {
    let declared = refusal(
        r###"fn Panel(title: &str, children: Html) -> Html {
            html! { <section><h3>{pp.props.title}</h3>{pp.props.children}</section> }
        }"###,
    )
    .expect("children are no prop");
    assert!(
        declared.contains("rahti[RAHTI_CHILDREN_AS_PROP]: `Panel` reads `pp.props.children`"),
        "{declared}"
    );
    assert!(
        declared.contains("Write `@{children}` where they go: its `children: Html` parameter"),
        "{declared}"
    );
    assert!(!declared.contains("Prop<T>"), "{declared}");

    let missing = refusal(
        r###"fn Panel(title: &str) -> Html {
            html! { <section title={pp.props.title}>{pp.props.children}</section> }
        }"###,
    )
    .expect("children are no prop");
    assert!(
        missing.contains("declare a `children: Html` parameter"),
        "{missing}"
    );
}

#[test]
fn every_kind_of_parameter_declares_the_prop_it_names() {
    for item in [
        // A value the server knows, a `Prop`, an optional one and a callback,
        // each read under the name `pp.props` gives it.
        r###"fn Field(label: &str, aria_label: Prop<String>, max: Option<Prop<String>>, on_change: Callback<String>) -> Html {
            html! { <input title={pp.props.label} aria-label={pp.props.ariaLabel} max={pp.props.max} onchange={pp.props.onChange?.("")} /> }
        }"###,
        // A keyword parameter is read without its `r#`.
        r###"fn Input(r#type: &str) -> Html {
            html! { <input type={pp.props.type} /> }
        }"###,
        // `pp.props` used whole is the script check's to type.
        r###"fn Chip(rest: Prop<Attributes>) -> Html {
            html! { <b {...pp.props.rest}>"chip"<script>r##"const all = pp.props;"##</script></b> }
        }"###,
        // A `@{…}` the component works out per tag is its own prop.
        r###"fn Avatar(user_name: &str) -> Html {
            html! { <b title=@{user_name.to_uppercase()}>{pp.props.userName}</b> }
        }"###,
    ] {
        assert_eq!(refusal(item), None, "{item}");
    }
}

#[test]
fn a_server_component_that_declares_a_prop_the_browser_fills_is_refused() {
    for (ty, written) in [
        ("Prop<String>", "Prop<String>"),
        ("Option<Prop<u32>>", "Option<Prop<u32>>"),
        ("Callback<(u32, String)>", "Callback<(u32, String)>"),
    ] {
        let item = format!("pub fn Badge(label: {ty}) -> Html {{ html! {{ <b>\"x\"</b> }} }}");
        let refused = refusal(&item).unwrap_or_else(|| panic!("{ty} is refused"));
        assert!(
            refused.contains(&format!(
                "rahti[RAHTI_BINDING_ON_SERVER_COMPONENT]: `Badge` declares `label: {written}`"
            )),
            "{refused}"
        );
        // The component is still expanded, so its tags resolve.
        assert!(expanded(&item).contains("__rahti_call"), "{ty}");
    }
    // Read in the browser, it is a client component's.
    assert_eq!(
        refusal("pub fn Badge(label: Prop<String>) -> Html { html! { <b>{pp.props.label}</b> } }"),
        None
    );
}

#[test]
fn a_client_component_whose_script_types_its_props_itself_is_refused() {
    let refused = refusal(
        r###"fn Picker(value: Prop<String>) -> Html {
            html! { <b>{pp.props.value}<script>r##"/** @typedef {{ value: string }} Props */"##</script></b> }
        }"###,
    )
    .expect("a `Props` typedef is refused");
    assert!(
        refused.contains(
            "rahti[RAHTI_PROPS_TYPEDEF]: `Picker`'s script declares a type named `Props`"
        ),
        "{refused}"
    );
    assert!(
        refused.contains("`value: Prop<String>` for `value: string`"),
        "{refused}"
    );
    // What it must not catch: a type of the script's own under another name,
    // and a script that only reads `pp.props`.
    for item in [
        r###"fn Picker(value: Prop<String>) -> Html {
            html! { <b>{pp.props.value}<script>r##"/** @typedef {{ id: number }} Row */ const rows = [];"##</script></b> }
        }"###,
        r###"fn Picker(value: Prop<String>) -> Html {
            html! { <b><script>r##"/** @type {string} */ const shown = pp.props.value;"##</script></b> }
        }"###,
    ] {
        assert_eq!(refusal(item), None, "{item}");
    }
}

#[test]
fn placement_reuse_requires_a_proven_body_and_no_omitted_defaults() {
    for src in [
        "fn Badge() -> Html { record(); html! { <p /> } }",
        "fn Badge() -> Html { html! { <p>@{current_user()}</p> } }",
        "fn Badge(_value: String) -> Html { html! { <p /> } }",
        "fn Badge() -> Html { html! { <p>@{current_user()}<script>r##\"\"##</script></p> } }",
    ] {
        assert!(
            expanded(src).contains("const FIXED : bool = false"),
            "{src}"
        );
    }
    assert!(
        expanded("fn Badge() -> Html { html! { <p /> } }").contains("const FIXED : bool = true")
    );
}
