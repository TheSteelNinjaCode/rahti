//! Stamping a block with its name, and folding it into writes.

use super::*;
use proc_macro2::TokenStream;
use std::str::FromStr;

/// One attribute of a runtime-built open tag, as it was written.
fn show_tag_attr(attr: &parse::TagAttr) -> String {
    match attr {
        parse::TagAttr::Literal { name, value } => match value {
            Some(value) => format!(" {name}=\"{value}\""),
            None => format!(" {name}"),
        },
        parse::TagAttr::Value { name, .. } => format!(" {name}=\"@{{}}\""),
        parse::TagAttr::Spread(expr) => format!(" @{{..{expr}}}"),
        parse::TagAttr::OwnsEvents => " @owns-events".to_string(),
        parse::TagAttr::OwnScope => " @own-scope".to_string(),
        parse::TagAttr::Carried => " @reads-props".to_string(),
        parse::TagAttr::RootProps => " @root-props".to_string(),
    }
}

/// The tokens `parse` reads for `html! { {src} }`, optionally behind the
/// `@component "id"` that `#[component]` writes. The file only matters to
/// [`stamp`], which names the block after it.
fn template(src: &str, _file: &str, component: Option<&str>) -> Result<TokenStream, String> {
    let directive = component.map_or(String::new(), |id| format!("@component \"{id}\" "));
    TokenStream::from_str(&format!("{directive}{src}")).map_err(|e| e.to_string())
}

/// A component's template, parsed, or the message it is refused with.
fn component_block(id: &str, src: &str) -> Result<Parsed, String> {
    let tokens = template(src, "src/components/widget.rs", Some(id))?;
    parse::parse(tokens).map_err(|e| e.msg)
}

/// `src` is a template, optionally led by `@component <id>` standing for the
/// directive `#[component]` writes in front of it.
fn ops_of(src: &str, file: &str) -> Vec<Op> {
    let (component, src) = match src.strip_prefix("@component ") {
        Some(rest) => {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            (Some(&rest[..end]), &rest[end..])
        }
        None => (None, src),
    };
    let tokens = template(src, file, component).unwrap_or_else(|msg| panic!("{msg}"));
    let parsed = parse::parse(tokens).unwrap_or_else(|e| panic!("{}", e.msg));
    stamp(parsed, file).0
}

/// The code `html!` writes for a `#[component]` named `id` whose template
/// is `src`.
fn component_code(id: &str, src: &str) -> String {
    let tokens = template(src, "src/components/widget.rs", Some(id)).unwrap();
    let parsed = parse::parse(tokens).unwrap_or_else(|e| panic!("{}", e.msg));
    let (ops, late) = stamp(parsed, "src/components/widget.rs");
    emit(ops, late.as_ref(), Finish::Carry(Vec::new(), String::new())).to_string()
}

fn markup(src: &str, file: &str) -> String {
    fn join(ops: &[Op]) -> String {
        ops.iter()
            .map(|op| match op {
                Op::Static(s) => s.clone(),
                Op::Text(_) | Op::ScriptText(_) => "@{}".to_string(),
                Op::ScriptData(_) => " pp-data=\"@{}\"".to_string(),
                Op::Attr { name, .. } => format!("{name}=\"@{{}}\""),
                Op::OpenTag(attrs) => attrs.iter().map(show_tag_attr).collect(),
                Op::Children | Op::DeferredChildren => "@{children}".to_string(),
                Op::DocumentChildren(id) => format!("@{{document children of {id}}}"),
                Op::DollarGuard => String::new(),
                Op::CarryProps(spreads) => spreads
                    .iter()
                    .map(|spread| format!(" @carry({spread})"))
                    .collect(),
                Op::Component(call) => match &call.children {
                    None => format!("<{}/>", call.name),
                    Some(child) => {
                        format!("<{}>{}</{}>", call.name, join(&child.ops), call.name)
                    }
                },
            })
            .collect()
    }
    join(&ops_of(src, file))
}

/// A convention file under `app/` is named after its path when its block
/// has client code.
#[test]
fn a_page_is_stamped_with_its_name() {
    let out = markup(r#"<main class="a">{n}</main>"#, "src/app/users/page.rs");
    let expected =
        component::identifier("src/app/users/page.rs").expect("page.rs is a convention file");
    assert!(
        out.starts_with(&format!("<main pp-component=\"{expected}\" class=\"a\">")),
        "{out}"
    );
}

/// A page's block with no client code is markup, as a component's is: the
/// name is decided when it renders, and only a value it places that is
/// client code writes it.
#[test]
fn a_page_with_no_client_code_is_not_named_as_written() {
    let out = markup(r#"<main title=@{x}>"x"</main>"#, "src/app/users/page.rs");
    assert!(!out.contains("pp-component"), "{out}");
}

/// The name goes on the root element and nowhere else — the client runtime
/// tells blocks apart by it.
#[test]
fn only_the_root_element_is_stamped() {
    let out = markup(r#"<main><article>{x}</article></main>"#, "src/app/page.rs");
    assert_eq!(out.matches("pp-component").count(), 1);
    assert!(out.starts_with("<main pp-component="), "{out}");
}

/// A loop built in its own `html!` and placed with `@{…}` is part of the
/// block that places it: a `<template pp-component>` is the runtime's
/// deferred boundary, which would unwrap the loop out of its template.
#[test]
fn a_template_root_is_never_named() {
    let out = markup(
        r#"<template pp-for="n in bars"><span key={n}>{n}</span></template>"#,
        "src/app/page.rs",
    );
    assert!(!out.contains("pp-component"), "{out}");
    assert!(out.starts_with("<template pp-for="), "{out}");

    // An element root beside it is still named.
    let out = markup(
        r#"<div><template pp-for="n in bars"><i>{n}</i></template></div>"#,
        "src/app/page.rs",
    );
    assert!(out.starts_with("<div pp-component="), "{out}");
}

#[test]
fn a_name_the_author_wrote_wins() {
    let out = markup(r#"<div pp-component="mine">"x"</div>"#, "src/app/page.rs");
    assert_eq!(out, "<div pp-component=\"mine\">x</div>");
}

/// `#[component]` knows which function the block was written in, which the
/// file path cannot say.
#[test]
fn a_forced_name_beats_the_path() {
    let out = markup(
        r#"@component user_card_3b91f0ae <article><b>{count}</b></article>"#,
        "src/app/page.rs",
    );
    assert!(
        out.starts_with("<article pp-component=\"user_card_3b91f0ae\"><b>{count}</b>"),
        "{out}"
    );
}

/// A component with no client code is markup like any other: its root
/// carries no name, so a list of a hundred rows ships no hundred names and
/// the browser mounts no hundred components.
#[test]
fn a_component_with_no_client_code_is_not_named() {
    let out = markup(
        r#"@component row_3b91f0ae <li class="row">"x"</li>"#,
        "src/components/row.rs",
    );
    assert_eq!(out, "<li class=\"row\">x</li>");

    // Nothing is asked of a block that writes no value.
    let code = component_code("row_3b91f0ae", r#"<li class="row">"x"</li>"#);
    assert!(!code.contains("__rahti_markup"), "{code}");
    assert!(!code.contains("pp-component"), "{code}");
}

/// A value is text unless it says otherwise, and markup handed in from
/// elsewhere may hold a binding that reads this component's scope: the name
/// is written when a value the block renders is markup.
#[test]
fn a_static_component_is_named_when_it_renders_markup_it_was_handed() {
    let code = component_code(
        "card_3b91f0ae",
        r#"<article class="card"><h2>@{title}</h2>@{children}</article>"#,
    );
    assert!(code.contains("is_markup"), "{code}");
    // After `<article`, where a name written at compile time goes.
    assert!(
        code.contains(r#"insert_str (8usize , " pp-component=\"card_3b91f0ae\"")"#),
        "{code}"
    );
    // A value inside the children of a component tag is this block's too.
    let code = component_code(
        "card_3b91f0ae",
        r#"<article><Badge><b>@{label}</b></Badge></article>"#,
    );
    assert_eq!(code.matches(":: rahti :: mark (").count(), 1, "{code}");
}

/// A spread may carry a caller's bindings onto the element, and a `{…}`
/// prop on a component tag is client code: both keep the name where it is
/// written at compile time.
#[test]
fn a_component_that_may_carry_client_code_keeps_its_name() {
    for src in [
        r#"<button @{..attrs}>"x"</button>"#,
        r#"<div><button @{..bindings}>"x"</button></div>"#,
        r#"<div><Badge onclick={go()} /></div>"#,
        r#"<div><b>{count}</b></div>"#,
    ] {
        let out = markup(
            &format!("@component widget_3b91f0ae {src}"),
            "src/app/page.rs",
        );
        assert!(
            out.contains("pp-component=\"widget_3b91f0ae\""),
            "{src}: {out}"
        );
    }
}

/// A root layout renders the document, and `<html>` is no place for the name:
/// the client runtime would take the whole document — `<head>` included — for
/// a component to re-render. It goes on a boundary around `@{children}`, which
/// is where the reactive part of the page actually starts; which element that
/// is, `rahti::render_document_children` decides when the page renders.
#[test]
fn a_document_is_named_around_its_children() {
    let out = markup(
        r#"<!DOCTYPE html><html lang="en"><head></head><body>@{children}</body></html>"#,
        "src/app/layout.rs",
    );
    let expected =
        component::identifier("src/app/layout.rs").expect("layout.rs is a convention file");
    assert_eq!(
        out,
        format!(
            "<!DOCTYPE html><html lang=\"en\"><head></head><body>\
             @{{document children of {expected}}}</body></html>"
        )
    );
}

/// The injected name is the same name a non-document block would carry, so
/// the manifest and the response header describe the markup that ships.
#[test]
fn the_injected_name_is_the_one_derived_from_the_path() {
    let ops = ops_of(
        r#"<html><body>@{children}</body></html>"#,
        "src/app/(portal)/layout.rs",
    );
    let expected = component::identifier("src/app/(portal)/layout.rs")
        .expect("layout.rs is a convention file");
    let named: Vec<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::DocumentChildren(id) => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(named, [expected.as_str()]);
}

/// A layout that wants the boundary somewhere else writes its own marker, and
/// then nothing is injected — the same override every other block has.
#[test]
fn a_document_with_its_own_name_is_left_alone() {
    let out = markup(
        r#"<html><body><template pp-component="mine">@{children}</template></body></html>"#,
        "src/app/layout.rs",
    );
    assert_eq!(
        out,
        "<html><body><template pp-component=\"mine\">@{children}</template></body></html>"
    );
}

/// Nothing to own: a document that renders no children gets no boundary.
#[test]
fn a_document_without_children_gets_no_template() {
    let out = markup(r#"<html><body>"x"</body></html>"#, "src/app/layout.rs");
    assert_eq!(out, "<html><body>x</body></html>");
}

/// A helper module has no route, so there is nothing to name it after.
#[test]
fn markup_outside_the_app_directory_is_left_alone() {
    let out = markup(r#"<div>"x"</div>"#, "src/lib/widgets.rs");
    assert_eq!(out, "<div>x</div>");
}

// -------------------------------------------------------------------- emit

/// Adjacent static markup collapses, so a page with no interpolation is one
/// `push_str` into a string sized up front.
#[test]
fn static_markup_folds_into_one_write() {
    let ops = ops_of(r#"<main><p>"hello"</p></main>"#, "src/lib/widgets.rs");
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert_eq!(out.matches("push_str").count(), 1, "{out}");
    assert!(out.contains("with_capacity (25usize)"), "{out}");
    assert!(out.contains("Html :: from_raw"), "{out}");
}

/// Interpolation breaks the run, and each side is written on its own.
#[test]
fn interpolation_splits_the_static_runs() {
    let ops = ops_of(r#"<h1>@{title}</h1>"#, "src/lib/widgets.rs");
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert_eq!(out.matches("push_str").count(), 2, "{out}");
    assert!(
        out.contains("render_into (:: rahti :: unscoped :: see (& (title) , & mut __rahti_seen)"),
        "{out}"
    );
}

/// The name goes into the call with the value, because the value is what
/// decides whether the attribute is written at all.
#[test]
fn an_attribute_expression_writes_the_whole_attribute() {
    let ops = ops_of(r#"<a href=@{url}>"x"</a>"#, "src/lib/widgets.rs");
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(
        out.contains("attribute (\" href\" , & (url) , false ,"),
        "{out}"
    );
    assert!(
        !out.contains("href = \\\""),
        "the name is not static: {out}"
    );
}

/// The same call, with the flag that tells `rahti::attribute` this is a name
/// HTML reads by presence.
#[test]
fn a_boolean_attribute_expression_is_marked_as_one() {
    let ops = ops_of(r#"<input disabled=@{off} />"#, "src/lib/widgets.rs");
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(
        out.contains("attribute (\" disabled\" , & (off) , true ,"),
        "{out}"
    );
}

/// A tag carrying a spread builds its attributes instead of folding them, so
/// that a later one replaces an earlier one.
#[test]
fn a_spread_builds_the_open_tag() {
    let ops = ops_of(
        r#"<div class="a" @{..extra}>"x"</div>"#,
        "src/lib/widgets.rs",
    );
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(out.contains("AttrList :: new ()"), "{out}");
    assert!(out.contains("set_source (\"class\" , \"a\")"), "{out}");
    assert!(
        out.contains(":: rahti :: AttrList :: spread (& mut __rahti_attrs , & (extra))"),
        "{out}"
    );
    assert!(out.contains("write_into (& mut __rahti)"), "{out}");
}

/// And a tag without one does not: the cost of the list is paid only where
/// the feature is used.
#[test]
fn a_tag_without_a_spread_still_folds_into_static_markup() {
    let ops = ops_of(r#"<div class="a" id="b">"x"</div>"#, "src/lib/widgets.rs");
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(!out.contains("AttrList"), "{out}");
    assert_eq!(out.matches("push_str").count(), 1, "{out}");
}

/// `@{children}` is the `children` binding, so a block using one outside a
/// layout fails with rustc's ordinary "cannot find value".
#[test]
fn children_render_the_children_binding() {
    let ops = ops_of(r#"<main>@{children}</main>"#, "src/lib/widgets.rs");
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(
        out.contains("render_into (:: rahti :: unscoped :: see (& children , & mut __rahti_seen)"),
        "{out}"
    );
}

// ------------------------------------------------------ unscoped bindings

/// The code `html!` writes for the template `src` of `file`, with what
/// becomes of the bindings its values carry.
fn traced(src: &str, file: &str) -> String {
    let (component, src) = match src.strip_prefix("@component ") {
        Some(rest) => {
            let end = rest.find(' ').unwrap_or(rest.len());
            (Some(&rest[..end]), &rest[end..])
        }
        None => (None, src),
    };
    let tokens = template(src, file, component).unwrap_or_else(|msg| panic!("{msg}"));
    let parsed = parse::parse(tokens).unwrap_or_else(|e| panic!("{}", e.msg));
    let read = [parsed.client_code.as_slice(), parsed.nested_code.as_slice()].concat();
    let finish = Finish::of(&parsed, &read, component, file);
    let (ops, late) = stamp(parsed, file);
    emit(ops, late.as_ref(), finish).to_string()
}

const SETTLE: &str =
    ":: rahti :: unscoped :: settle (__rahti_seen , & :: rahti :: unscoped :: Placer {";
const CARRY: &str = ":: rahti :: unscoped :: carry (__rahti_html , __rahti_seen)";
const BIND: &str = ":: rahti :: unscoped :: bind (__rahti_html , & [";

/// A script-less template built on its own hands the block that places it
/// the names its bindings read, and what its values carry.
#[test]
fn a_script_less_template_carries_its_names_and_its_values() {
    let out = traced(r#"<p>{tick}</p>"#, "src/lib/widgets.rs");
    assert!(
        out.contains(
            ":: rahti :: unscoped :: Binding { name : \"tick\" , file : \"src/lib/widgets.rs\" , line :"
        ),
        "{out}"
    );
    assert!(out.contains(BIND), "{out}");
    // No value is written, so there is nothing to pass on.
    assert!(!out.contains("Seen"), "{out}");

    let out = traced(r#"<p>@{body}{tick}</p>"#, "src/lib/widgets.rs");
    assert!(out.contains(CARRY) && out.contains(BIND), "{out}");

    // A template with nothing to pass on and no name of its own is its
    // block and nothing else.
    let out = traced(r#"<p>"Hello"</p>"#, "src/lib/widgets.rs");
    assert!(!out.contains("unscoped"), "{out}");
}

/// A `#[component]`'s markup and a template written inline carry what
/// their values carry, and no name of their own.
#[test]
fn a_placed_template_carries_its_values_only() {
    for src in [
        r#"@component card <section>@{children}</section>"#,
        r#"@inline <p>@{body}{tick}</p>"#,
    ] {
        let out = traced(src, "src/lib/widgets.rs");
        assert!(out.contains(CARRY), "{out}");
        assert!(!out.contains("Binding"), "{out}");
        assert!(!out.contains("settle"), "{out}");
    }
}

/// A block with a script answers for the values it writes, with the names
/// a binding rendered there can read; nothing goes on with its markup.
#[test]
fn a_block_with_a_script_settles_the_values_it_places() {
    let out = traced(
        r####"@component frame <div>@{children}<script>r##"const [inner] = pp.state(1);"##</script></div>"####,
        "src/components/frame.rs",
    );
    assert!(out.contains(SETTLE), "{out}");
    assert!(
        out.contains("block : :: core :: option :: Option :: Some (\"frame\") , file : \"src/components/frame.rs\""),
        "{out}"
    );
    assert!(out.contains("names : & [\"inner\"]"), "{out}");
    assert!(!out.contains("carry") && !out.contains("bind"), "{out}");

    // With no value to answer for, nothing is asked.
    let out = traced(
        r####"<div><b>{inner}</b><script>r##"const [inner] = pp.state(1);"##</script></div>"####,
        "src/lib/widgets.rs",
    );
    assert!(!out.contains("unscoped"), "{out}");
}

/// What children place follows where they are rendered: owner-scoped
/// children in the block that wrote them, any others in the component.
#[test]
fn children_note_their_values_for_the_block_that_renders_them() {
    let script = r####"<script>r##"const [tick] = pp.state(0);"##</script>"####;
    // Handed to the component: carried there with the children.
    let out = traced(
        &format!("<main><Frame><Card>@{{shaped}}</Card></Frame>{script}</main>"),
        "src/app/page.rs",
    );
    assert!(
        out.contains("see (& (shaped) , & mut __rahti_seen_2)"),
        "{out}"
    );
    assert!(
        out.contains(":: rahti :: unscoped :: carry (__rahti_children , __rahti_seen_2)"),
        "{out}"
    );
    assert!(
        out.contains(":: rahti :: unscoped :: carry (__rahti_children , __rahti_seen_1)"),
        "{out}"
    );
    // Shipped to this block, which answers for it.
    let out = traced(
        &format!("<main><Frame><em>{{tick}}</em>@{{shaped}}</Frame>{script}</main>"),
        "src/app/page.rs",
    );
    assert!(
        out.contains("see (& (shaped) , & mut __rahti_seen)"),
        "{out}"
    );
    assert!(!out.contains("__rahti_children"), "{out}");
    assert!(out.contains(SETTLE), "{out}");
    // Shipped to a block this template does not write: nobody is asked.
    let out = traced(
        "<section><Frame><em>{tick}</em>@{shaped}</Frame></section>",
        "src/app/page.rs",
    );
    assert!(
        out.contains("see (& (shaped) , & mut __rahti_seen_1)"),
        "{out}"
    );
    assert!(!out.contains("__rahti_children"), "{out}");
}

// -------------------------------------------------------------- components

/// A component tag compiles to a struct literal of the named-props companion
/// `#[component]` generates, handed to `__rahti_call` after the function:
/// the function says what each prop's type is before a value is read, so a
/// value of another type is reported at that value and a `&String` is
/// passed as the `&str` a parameter takes.
#[test]
fn a_component_tag_calls_through_its_companion() {
    let ops = ops_of(
        r#"<main><Card title="Profile" count=@{n} /></main>"#,
        "src/lib/widgets.rs",
    );
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(out.contains("Card {"), "{out}");
    assert!(out.contains("Card :: __rahti_call (Card , Card {"), "{out}");
    assert!(out.contains("title : \"Profile\""), "{out}");
    assert!(out.contains("count : (n)"), "{out}");
    assert!(
        !out.contains("children"),
        "self-closing passes no children: {out}"
    );
}

/// The props literal closes with `..Default::default()` because the call site
/// does not know which props it omitted, so a tag naming every prop must not
/// surface clippy's `needless_update` in the application: the statement
/// carries the allowance.
#[test]
fn a_component_tag_allows_a_needless_update() {
    let ops = ops_of(
        r#"<main><Card title="Profile" /></main>"#,
        "src/lib/widgets.rs",
    );
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(
        out.contains(".. :: core :: default :: Default :: default ()"),
        "{out}"
    );
    assert!(
        out.contains(
            "# [allow (clippy :: needless_update)] :: rahti :: Render :: render_into (:: rahti :: unscoped :: see (& Card :: __rahti_call (Card , Card {"
        ),
        "{out}"
    );
}

/// Children between the tags become the `children` field, built by this same
/// emitter — a nested `Html` the shim passes on.
#[test]
fn component_children_become_the_children_field() {
    let ops = ops_of(
        r#"<main><Card title="x"><p>"hi"</p></Card></main>"#,
        "src/lib/widgets.rs",
    );
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(out.contains("children : {"), "{out}");
    assert!(out.contains("<p>hi</p>"), "{out}");
}

/// In a convention file, children with no client code are markup, as in a
/// component's file: neither they nor the page that writes them are named
/// as written.
#[test]
fn component_children_are_stamped_like_an_inline_block() {
    let out = markup(
        r#"<main><Card title="x"><p>"hi"</p></Card></main>"#,
        "src/app/users/page.rs",
    );
    assert!(!out.contains("pp-component"), "{out}");
}

/// Outside the app directory there is no file name to stamp with — the same
/// rule an inline `html! { … }` block follows in a component file.
#[test]
fn component_children_outside_the_app_directory_are_left_alone() {
    let out = markup(
        r#"<main><Card title="x"><p>"hi"</p></Card></main>"#,
        "src/components/frame.rs",
    );
    assert!(!out.contains("pp-component"), "{out}");
}

/// A `#[component]` has no file name, but its function has one: a child
/// block that is a block of its own — scripted, or fragment-rooted with
/// client code — takes
/// it, so it is a boundary wherever the receiving component puts it.
#[test]
fn a_components_scripted_and_fragment_children_take_its_name() {
    let scripted = markup(
        r###"@component frame_1 <main><Card><section><p>{n}</p><script>r##"const [n] = pp.state(1);"##</script></section></Card></main>"###,
        "src/components/frame.rs",
    );
    // The root, and the scripted child under an id of its own, made from
    // the root's and the line of the tag it sits in.
    assert_eq!(
        scripted.matches("pp-component=\"frame_1\"").count(),
        1,
        "{scripted}"
    );
    assert_eq!(
        scripted.matches("pp-component=\"frame_1_c").count(),
        1,
        "{scripted}"
    );

    let fragment = markup(
        r#"@component frame_1 <main><Card><><b>{pp.props.a}</b><i>"b"</i></></Card></main>"#,
        "src/components/frame.rs",
    );
    assert!(fragment.contains("<!--pp:frame_1-->"), "{fragment}");

    // Static children are markup, not a block: nothing to name — and with
    // no client code anywhere, neither is the component itself.
    let fixed = markup(
        r#"@component frame_1 <main><Card><p>"hi"</p></Card></main>"#,
        "src/components/frame.rs",
    );
    assert_eq!(fixed.matches("pp-component").count(), 0, "{fixed}");

    // Children that read the writer's state stay owner-scoped.
    let owned = markup(
        r###"@component frame_1 <main><Card><p>{n}</p></Card><script>r##"const [n] = pp.state(1);"##</script></main>"###,
        "src/components/frame.rs",
    );
    assert!(owned.contains("<template pp-owner=\"frame_1\">"), "{owned}");
}

/// Several roots match the `Html::concat` shape, which never carried a name.
#[test]
fn multi_rooted_children_are_not_stamped() {
    let out = markup(
        r#"<main>{n}<Card><b>"a"</b><i>"b"</i></Card></main>"#,
        "src/app/page.rs",
    );
    assert_eq!(
        out.matches("pp-component").count(),
        1,
        "only the root: {out}"
    );
}

/// Nested component tags name no static children at any level.
#[test]
fn nested_component_children_are_stamped_too() {
    let out = markup(
        r#"<main><Card><div><Panel><p>"x"</p></Panel></div></Card></main>"#,
        "src/app/page.rs",
    );
    assert!(!out.contains("pp-component"), "{out}");
}

// ------------------------------------------------------------- composition

/// A page rooted in a component tag has no element of its own to name, so
/// no page marker is injected: the component's own stamp — carried inside
/// its markup — is the outermost identity the client runtime sees.
#[test]
fn a_composition_root_dissolves_the_page_stamp() {
    let ops = ops_of(r#"<Card title="x" />"#, "src/app/users/page.rs");
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    assert!(!out.contains("pp-component"), "{out}");
    assert!(out.contains("Card :: __rahti_call (Card , Card {"), "{out}");
}

/// …but children with a script the page writes into that root are still a
/// block of the page, named after the file and its line, exactly as under an
/// element root.
#[test]
fn a_composition_root_still_stamps_its_children() {
    let out = markup(
        r###"<Panel title="x"><p>{n}<script>r##"const [n] = pp.state(1);"##</script></p></Panel>"###,
        "src/app/users/page.rs",
    );
    let expected =
        component::identifier("src/app/users/page.rs").expect("page.rs is a convention file");
    assert!(
        out.contains(&format!("<p pp-component=\"{expected}_c")),
        "{out}"
    );
}

/// A `#[component]` may render another component as its whole output — the
/// forced name simply goes unused, since composition owns no element.
#[test]
fn a_forced_name_on_a_composition_root_goes_unused() {
    let out = markup(
        r#"@component framed_41d26bb9 <Panel title="x"><p>"y"</p></Panel>"#,
        "src/components/panel.rs",
    );
    assert!(!out.contains("pp-component"), "{out}");
    assert!(out.contains("<Panel>"), "{out}");
}

// --------------------------------------------------------------- fragments

/// A fragment-rooted page with client code is named in its open marker,
/// exactly where an element root would carry the name as an attribute.
#[test]
fn a_fragment_root_takes_the_page_stamp() {
    let out = markup(
        r#"<><h1>{title}</h1><p>"b"</p></>"#,
        "src/app/users/page.rs",
    );
    let expected =
        component::identifier("src/app/users/page.rs").expect("page.rs is a convention file");
    assert_eq!(
        out,
        format!("<!--pp:{expected}--><h1>{{title}}</h1><p>b</p><!--/pp-->")
    );
}

/// A `#[component]` rooted in a fragment keeps its own name and scope — the
/// marker pair is where the runtime anchors its script and re-renders.
#[test]
fn a_fragment_root_takes_a_forced_name() {
    let out = markup(
        r#"@component tally_12345678 <><button onclick={up()}>"x"</button><p>"y"</p></>"#,
        "src/components/tally.rs",
    );
    assert!(out.starts_with("<!--pp:tally_12345678-->"), "{out}");
}

/// A fragment with no client code is grouping only and ships unnamed, in a
/// page and in a `#[component]` alike. The runtime refuses a named fragment
/// under `<select>`, `<optgroup>` and `<colgroup>`, where no wrapper element
/// can live; an unnamed one renders there as written.
#[test]
fn a_static_fragment_root_ships_unnamed() {
    for (source, file) in [
        (r#"<><h1>"a"</h1><p>"b"</p></>"#, "src/app/users/page.rs"),
        (
            r#"@component sizes_12345678 <><option value="s">"S"</option><option value="l">"L"</option></>"#,
            "src/components/sizes.rs",
        ),
    ] {
        let out = markup(source, file);
        assert!(out.starts_with("<!--pp:--><"), "{out}");
        assert!(out.ends_with("<!--/pp-->"), "{out}");
    }
}

/// Fragment-rooted children of a component tag that carry client code are
/// their own named block.
#[test]
fn fragment_rooted_children_are_stamped() {
    let out = markup(
        r#"<main><Card><><p>{a}</p><p>"b"</p></></Card></main>"#,
        "src/app/page.rs",
    );
    let expected = component::identifier("src/app/page.rs").expect("a convention file");
    assert!(out.contains(&format!("<!--pp:{expected}-->")), "{out}");
}

/// Static fragment-rooted children are grouping only, like a static fragment
/// root: they ship unnamed.
#[test]
fn static_fragment_rooted_children_ship_unnamed() {
    let out = markup(
        r#"<main><Card><><p>"a"</p><p>"b"</p></></Card></main>"#,
        "src/app/page.rs",
    );
    assert!(
        out.contains("<!--pp:--><p>a</p><p>b</p><!--/pp-->"),
        "{out}"
    );
}

// --------------------------------------------------------- owned children

/// Children that read the page's state ship as an owned template: the client
/// runtime renders `<template pp-owner="…">` content in the owner's scope
/// and re-renders it when that owner's state changes — React's children
/// semantics. Inlined into the component's own boundary instead, a bare
/// `{count}` child would render once and never update.
#[test]
fn binding_children_are_wrapped_for_their_owner() {
    let out = markup(r#"<main><Badge>{count}</Badge></main>"#, "src/app/page.rs");
    let expected = component::identifier("src/app/page.rs").expect("a convention file");
    assert!(
        out.contains(&format!(
            "<template pp-owner=\"{expected}\">{{count}}</template>"
        )),
        "{out}"
    );
}

/// A single-rooted child with a binding is the owner's content, not a block
/// of its own — the owner wrap replaces the `pp-component` stamp.
#[test]
fn a_single_rooted_binding_child_is_owned_not_stamped() {
    let out = markup(
        r#"<main><Card><p>{seen}</p></Card></main>"#,
        "src/app/page.rs",
    );
    let expected = component::identifier("src/app/page.rs").expect("a convention file");
    assert!(
        out.contains(&format!(
            "<template pp-owner=\"{expected}\"><p>{{seen}}</p></template>"
        )),
        "{out}"
    );
    // Only the page root carries a stamp; the child fragment does not.
    assert_eq!(out.matches("pp-component").count(), 1, "{out}");
}

/// An element attribute binding counts the same as a text binding.
#[test]
fn an_attribute_binding_child_is_owned() {
    let out = markup(
        r#"<main><Card><p hidden={done}>"x"</p></Card></main>"#,
        "src/app/page.rs",
    );
    assert!(out.contains("<template pp-owner="), "{out}");
}

/// So does a `{…}` prop on a component tag inside the children: the inner
/// component writes it on its root, which is evaluated in the owner's scope.
#[test]
fn a_component_prop_binding_child_is_owned() {
    let out = markup(
        r#"<main><Card><Input value={query} /></Card></main>"#,
        "src/app/page.rs",
    );
    let expected = component::identifier("src/app/page.rs").expect("a convention file");
    assert!(
        out.contains(&format!("<template pp-owner=\"{expected}\">")),
        "{out}"
    );
}

/// Children written inside a scripted child block read that block's state,
/// so they are owned by its id, not by the page around it: a Dialog's form
/// inside a Card's scripted children reads the names that script declares.
#[test]
fn children_inside_a_scripted_child_block_are_owned_by_it() {
    let out = markup(
        r###"<main><Card><div><Dialog><p>{summary}</p></Dialog><script>r##"const [summary, setSummary] = pp.state("");"##</script></div></Card></main>"###,
        "src/app/page.rs",
    );
    let page = component::identifier("src/app/page.rs").expect("a convention file");
    let opening = "<div pp-component=\"";
    let start = out.find(opening).expect("the child block is named") + opening.len();
    let block = &out[start..start + out[start..].find('"').expect("closing quote")];
    assert_ne!(block, page, "{out}");
    assert!(
        out.contains(&format!(
            "<template pp-owner=\"{block}\"><p>{{summary}}</p></template>"
        )),
        "{out}"
    );
    assert!(!out.contains(&format!("pp-owner=\"{page}\"")), "{out}");
}

/// Children with their own `<script>` are self-contained blocks — their
/// bindings read state they declare themselves, so they keep their own
/// stamp and take no owner wrap.
#[test]
fn scripted_children_stay_their_own_block() {
    let out = markup(
        r###"<main><Card><div><p>{n}</p><script>r##"const [n, setN] = pp.state(0);"##</script></div></Card></main>"###,
        "src/app/page.rs",
    );
    let expected = component::identifier("src/app/page.rs").expect("a convention file");
    assert!(!out.contains("pp-owner"), "{out}");
    assert!(
        out.contains(&format!("<div pp-component=\"{expected}_c")),
        "{out}"
    );
}

/// Static children are served inline, visible without JavaScript — no
/// template hides them, and they are named the way any block is.
#[test]
fn static_children_take_no_owner_wrap() {
    let out = markup(
        r#"<main><Card><p>"hi"</p></Card></main>"#,
        "src/app/page.rs",
    );
    assert!(!out.contains("pp-owner"), "{out}");
}

/// In a `#[component]` function, the children's owner is that function's
/// block — the forced name — not the file the function happens to live in.
#[test]
fn a_forced_name_owns_the_children_written_in_its_block() {
    let out = markup(
        r#"@component shell_12345678 <div><Card>{open}</Card></div>"#,
        "src/components/shell.rs",
    );
    assert!(
        out.contains("<template pp-owner=\"shell_12345678\">{open}</template>"),
        "{out}"
    );
}

/// A binding inside a deeper component tag belongs to that deeper child
/// block — the outer children stay inline, and only the inner block is
/// wrapped, so the wrap sits as close to the content as it can.
#[test]
fn only_the_block_that_holds_the_binding_is_wrapped() {
    let out = markup(
        r#"<main><Card><div><Panel><p>{x}</p></Panel></div></Card></main>"#,
        "src/app/page.rs",
    );
    assert_eq!(out.matches("pp-owner").count(), 1, "{out}");
    assert!(
        out.contains("<template pp-owner=") && out.contains("<p>{x}</p></template>"),
        "{out}"
    );
}

// ------------------------------------------------------ root event ownership

/// A handler a block writes on its own root belongs to that block. The client
/// runtime evaluates a root's attributes in the caller's scope — where
/// forwarded props come from — so the root names its block as event owner,
/// or `<form onsubmit={save(event)}>` throws before `preventDefault()` runs.
#[test]
fn a_root_that_handles_its_own_event_names_its_owner() {
    let out = markup(
        r#"@component form_12345678 <form onsubmit={save(event)}><button>"go"</button></form>"#,
        "src/components/form.rs",
    );
    assert_eq!(
        out,
        "<form pp-component=\"form_12345678\" pp-event-owner=\"form_12345678\" \
         pp-onsubmit=\"{save(event)}\"><button>go</button></form>"
    );
}

/// A page root is a block root like any other.
#[test]
fn a_page_root_owns_its_own_handlers() {
    let out = markup(r#"<main onclick={count()}>"x"</main>"#, "src/app/page.rs");
    let expected = component::identifier("src/app/page.rs").expect("page.rs is a convention file");
    assert!(
        out.starts_with(&format!(
            "<main pp-component=\"{expected}\" pp-event-owner=\"{expected}\""
        )),
        "{out}"
    );
}

/// Only the root: an inner element's handler already runs in the block that
/// holds it, and a callback prop (`on-select`) is not a native event.
#[test]
fn inner_handlers_and_callback_props_leave_the_root_alone() {
    let inner = markup(
        r#"<main><button onclick={go()}>"x"</button></main>"#,
        "src/app/page.rs",
    );
    assert!(!inner.contains("pp-event-owner"), "{inner}");

    let prop = markup(r#"<main on-select={pick}>"x"</main>"#, "src/app/page.rs");
    assert!(!prop.contains("pp-event-owner"), "{prop}");
}

#[test]
fn handlers_travel_in_inert_attributes_without_changing_callback_props() {
    let out = markup(
        r#"<div><button onclick={save()} onlostpointercapture={lost(event)} on-select={pick}>"Save"</button></div>"#,
        "src/app/page.rs",
    );
    assert!(out.contains(" pp-onclick=\"{save()}\""), "{out}");
    assert!(
        out.contains(" pp-onlostpointercapture=\"{lost(event)}\""),
        "{out}"
    );
    assert!(out.contains(" on-select=\"{pick}\""), "{out}");
    assert!(!out.contains(" onclick="), "{out}");
    assert!(!out.contains(" onlostpointercapture="), "{out}");
}

/// Any lowercase, unhyphenated `on…` counts — there is no list of events to
/// keep current. The runtime decides what is native; for anything else the
/// marker is inert.
#[test]
fn events_are_recognized_by_naming_not_a_list() {
    let out = markup(
        r#"@component x_12345678 <div onsomefutureevent={react(event)}>"x"</div>"#,
        "src/components/x.rs",
    );
    assert!(out.contains("pp-event-owner=\"x_12345678\""), "{out}");
}

/// A self-contained child block keeps its own identity, and its root's own
/// handler is its own too.
#[test]
fn a_self_contained_child_block_owns_its_root_handler() {
    let out = markup(
        r###"<main><Card><div onclick={hit()}><script>r##"function hit() {}"##</script></div></Card></main>"###,
        "src/app/page.rs",
    );
    let owners = out.matches("pp-event-owner=").count();
    assert_eq!(owners, 1, "{out}");
    assert!(out.contains("<div pp-component="), "{out}");
}

/// A root with a scope of its own owns every handler on it, so a spread
/// there is marked: a caller's handler it brings is a prop the block calls.
#[test]
fn a_spread_on_a_scoped_root_is_marked() {
    let out = markup(
        r#"@component f_12345678 <form onsubmit={save(event)} @{..attrs}>"x"</form>"#,
        "src/components/f.rs",
    );
    assert!(out.contains("pp-event-owner=\"f_12345678\""), "{out}");
    assert!(out.contains(" @root-props"), "{out}");
    assert!(!out.contains("@owns-events"), "{out}");

    let scripted = markup(
        r###"@component f_12345678 <label @{..bindings}><input /><script>r##"const a = 1;"##</script></label>"###,
        "src/components/f.rs",
    );
    assert!(
        scripted.contains("pp-event-owner=\"f_12345678\""),
        "{scripted}"
    );
    assert!(scripted.contains(" @root-props"), "{scripted}");

    let plain = markup(r#"<div @{..attrs}>"x"</div>"#, "src/app/page.rs");
    assert!(!plain.contains("@root-props"), "{plain}");
    assert!(!plain.contains("pp-event-owner"), "{plain}");
}

/// A script-less component whose own markup binds a client value gets an
/// empty `<script>` before its root closes: the runtime compiles a boundary
/// without one in the caller's scope, and `{pp.props.label}` must read this
/// component's props.
#[test]
fn a_scriptless_component_with_its_own_bindings_claims_its_markup() {
    let out = markup(
        r#"@component label_12345678 <p class="label"><b>{pp.props.label}</b></p>"#,
        "src/components/label.rs",
    );
    assert!(
        out.ends_with("<b>{pp.props.label}</b><script></script></p>"),
        "{out}"
    );

    let fragment = markup(
        r#"@component pair_12345678 <><dt>{pp.props.term}</dt><dd>"x"</dd></>"#,
        "src/components/pair.rs",
    );
    assert!(
        fragment.contains("<dd>x</dd><script></script><!--/pp-->"),
        "{fragment}"
    );
}

/// Markup that is not the component's own keeps the runtime's rule.
#[test]
fn a_component_without_bindings_of_its_own_is_left_alone() {
    let cases = [
        // No client binding at all.
        r#"@component a_12345678 <p>"static"</p>"#,
        // A script of its own already.
        r###"@component b_12345678 <p>{n}<script>r##"const n = 1;"##</script></p>"###,
        // Children between a component tag are a block of their own.
        "@component c_12345678<div><Card><b>{count}</b></Card></div>",
        // A spread below the root may carry the caller's `bindings`.
        "@component d_12345678<label><input @{..bindings} /><span>{pp.props.hint}</span></label>",
        // Only the root's own attributes, which are the caller's.
        r#"@component e_12345678 <button onclick={pp.props.onPick()}>"go"</button>"#,
    ];
    for src in cases {
        let out = markup(src, "src/components/x.rs");
        assert!(!out.contains("<script></script>"), "{src} -> {out}");
    }
}

/// A page is not a component and is not claimed.
#[test]
fn a_page_is_not_claimed() {
    let out = markup(r#"<main><p>{count}</p></main>"#, "src/app/page.rs");
    assert!(!out.contains("<script></script>"), "{out}");
}

/// A client binding a component writes on its own root is evaluated in the
/// caller's scope, so it can never read the component's own state: refused.
#[test]
fn a_component_binding_on_its_own_root_is_refused() {
    let Err(msg) = component_block(
        "dialog_12345678",
        r###"<section hidden={!open}><script>r##"const { open } = pp.props;"##</script></section>"###,
    ) else {
        panic!("a root binding in a component must not compile");
    };
    assert!(msg.contains("`hidden={!open}`"), "{msg}");
    assert!(msg.contains("caller's scope"), "{msg}");
}

/// A binding that begins with a string is still a binding: only a quoted
/// value may be JSON data.
#[test]
fn a_root_binding_that_starts_with_a_string_is_refused() {
    for src in [
        r###"<span class={"badge " + kind}><script>r##"const { kind } = pp.props;"##</script></span>"###,
        r###"<span title={"Hello " + name}><script>r##"const { name } = pp.props;"##</script></span>"###,
    ] {
        let Err(msg) = component_block("badge_12345678", src) else {
            panic!("a root binding in a component must not compile: {src}");
        };
        assert!(msg.contains("caller's scope"), "{msg}");
    }
}

/// What is allowed on a component root: handlers, JSON data, runtime-managed
/// attributes, server values — and any binding on an inner element.
#[test]
fn allowed_root_attributes_still_compile() {
    let cases = [
        r#"<form onsubmit={save(event)}>"x"</form>"#,
        r#"<div data-config="{\"a\": 1}">"x"</div>"#,
        r#"<div pp-ref={root}>"x"</div>"#,
        r#"<div class=@{cls}>"x"</div>"#,
        r###"<section><div hidden={!open}>"x"</div><script>r##"const { open } = pp.props;"##</script></section>"###,
    ];
    for src in cases {
        assert!(component_block("a_12345678", src).is_ok(), "{src}");
    }
}

/// A page's root is not a component's and is not checked.
#[test]
fn a_page_root_binding_compiles() {
    let tokens = template(r#"<main class={theme}>"x"</main>"#, "src/app/page.rs", None).unwrap();
    assert!(parse::parse(tokens).is_ok());
}

/// Children handed on (`<Panel>@{children}</Panel>`) are opaque `Html`
/// already wrapped for their owner at the caller: the passing block adds no
/// owner wrap of its own.
#[test]
fn children_handed_on_are_not_wrapped_again() {
    let out = markup(
        r#"@component framed_12345678 <div><Panel title="t">@{children}</Panel></div>"#,
        "src/components/panel.rs",
    );
    assert!(!out.contains("pp-owner"), "{out}");
}

/// A document's `@{children}` inside a template the layout wrote is written
/// through `rahti::render_deferred_children`; with no boundary of the
/// layout's own, through `rahti::render_document_children`, which writes one.
#[test]
fn a_documents_children_raise_their_brace_references() {
    for (src, deferred) in [
        ("<html><body>@{children}</body></html>", false),
        (
            "<html><body><template pp-component=\"mine\">@{children}</template></body></html>",
            true,
        ),
    ] {
        let ops = ops_of(src, "src/app/layout.rs");
        assert_eq!(
            ops.iter().any(|op| matches!(op, Op::DeferredChildren)),
            deferred,
            "{src}"
        );
        assert_eq!(
            ops.iter().any(|op| matches!(op, Op::DocumentChildren(_))),
            !deferred,
            "{src}"
        );
        assert!(!ops.iter().any(|op| matches!(op, Op::Children)), "{src}");
    }
    let ops = ops_of(r#"<main>@{children}</main>"#, "src/app/dashboard/layout.rs");
    assert!(ops.iter().any(|op| matches!(op, Op::Children)));
}

/// A document's `@{children}` written between a component's tags — a
/// provider around every page — gets the document's boundary all the same.
/// Placed raw, a value's `&#123;` reached the runtime as a bare brace, and
/// text a user wrote was compiled as a binding of the page.
#[test]
fn a_documents_children_inside_a_component_get_its_boundary() {
    fn children_ops(ops: &[Op]) -> Vec<&Op> {
        ops.iter()
            .flat_map(|op| match op {
                Op::Component(call) => call
                    .children
                    .as_ref()
                    .map(|child| children_ops(&child.ops))
                    .unwrap_or_default(),
                op @ (Op::Children | Op::DeferredChildren | Op::DocumentChildren(_)) => {
                    vec![op]
                }
                _ => Vec::new(),
            })
            .collect()
    }
    let expected =
        component::identifier("src/app/layout.rs").expect("layout.rs is a convention file");
    let ops = ops_of(
        r#"<html><body><div id="content"><Toasts><Shelf>@{children}</Shelf></Toasts></div></body></html>"#,
        "src/app/layout.rs",
    );
    match children_ops(&ops).as_slice() {
        [Op::DocumentChildren(id)] => assert_eq!(id, &expected),
        other => panic!("{} placements, not one document boundary", other.len()),
    }

    // Written directly as well: the direct one is the boundary, and the one
    // in the component is raised like any other placement.
    let ops = ops_of(
        r#"<html><body>@{children}<Toasts>@{children}</Toasts></body></html>"#,
        "src/app/layout.rs",
    );
    let placed = children_ops(&ops);
    assert!(
        matches!(placed[0], Op::DocumentChildren(_)),
        "{}",
        placed.len()
    );
    assert!(matches!(placed[1], Op::DeferredChildren));
}

/// A question about a server value is written around that value, where it
/// is evaluated, and around no other.
#[test]
fn a_question_about_a_server_value_wraps_that_value() {
    let tokens = TokenStream::from_str(
        "<div><script>r##\"const [a, setA] = pp.state(@{first}); const [b, setB] = pp.state(@{Json(&second)});\"##</script></div>",
    )
    .unwrap();
    let mut parsed = parse::parse(tokens).ok().unwrap();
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
            match ::core::convert::identity(Json(&second)) {
                __rahti_seed => {
                    question();
                    __rahti_seed
                }
            }
        }
        .to_string()
    );
}

/// What `register` answers for a block's client code: the tokens it emits,
/// as text, whether they register the code or refuse it.
fn registered(src: &str) -> String {
    let tokens = template(src, "src/app/page.rs", None).unwrap_or_else(|msg| panic!("{msg}"));
    let parsed = parse::parse(tokens).unwrap_or_else(|e| panic!("{}", e.msg));
    match register(&parsed.client_code, None, &[]) {
        Ok(tokens) | Err(tokens) => tokens.to_string(),
    }
}

/// A component script runs on every render and cannot wait, so `await` at
/// its top level is refused with the form to write.
#[test]
fn a_script_awaiting_at_its_top_level_is_refused_with_the_fix() {
    let out = registered(
        r###"<section><script>r##"const rows = await pp.rpc("rows", {});"##</script></section>"###,
    );
    assert!(out.contains("compile_error"), "{out}");
    assert!(
        out.contains("`await` at its top level is not allowed"),
        "{out}"
    );
    assert!(out.contains("call that from an effect"), "{out}");
    assert!(
        !out.contains("is not JavaScript the browser can run"),
        "{out}"
    );
}

/// The same call inside an async function, started from an effect, is the
/// ordinary way to load data and registers as any script does.
#[test]
fn a_script_awaiting_inside_a_function_is_registered() {
    let out = registered(
        r###"<section><script>r##"
            const [rows, setRows] = pp.state([]);
            async function load() { setRows(await pp.rpc("rows", {})); }
            pp.effect(() => { load(); }, []);
        "##</script></section>"###,
    );
    assert!(!out.contains("compile_error"), "{out}");
    assert!(out.contains("ClientCode"), "{out}");
}

/// A spread below the root is marked once the block has a script: the
/// element then reads the block's own names, and the tag built at runtime
/// refuses a caller's value binding the spread would bring. Without a script
/// the block renders in its caller's scope and the spread is left alone, and
/// a root's spread is the caller's either way.
#[test]
fn a_spread_below_a_scripted_root_is_marked() {
    let scripted = markup(
        r###"@component f_12345678 <label><input @{..bindings} /><script>r##"const [n] = pp.state(0);"##</script></label>"###,
        "src/components/f.rs",
    );
    // The root carries the caller's values as props, and the element reads
    // them: nothing is refused.
    assert!(
        scripted.contains(
            "<label pp-component=\"f_12345678\" @carry(bindings)><input @reads-props @{..bindings}"
        ),
        "{scripted}"
    );

    // A spread the root cannot read a second time keeps the refusal.
    let computed = markup(
        r###"@component f_12345678 <label><input @{..pick(bindings)} /><script>r##"const [n] = pp.state(0);"##</script></label>"###,
        "src/components/f.rs",
    );
    assert!(computed.contains(" @own-scope"), "{computed}");
    assert!(!computed.contains("@carry"), "{computed}");

    let plain = markup(
        r#"@component f_12345678 <label><input @{..bindings} /></label>"#,
        "src/components/f.rs",
    );
    assert!(!plain.contains("@own-scope"), "{plain}");
    assert!(!plain.contains("@carry"), "{plain}");

    let root = markup(
        r###"@component f_12345678 <label @{..bindings}><script>r##"const [n] = pp.state(0);"##</script></label>"###,
        "src/components/f.rs",
    );
    assert!(!root.contains("@own-scope"), "{root}");
    assert!(!root.contains("@carry"), "{root}");

    // A root with attributes of its own carries the props after them.
    let both = markup(
        r###"@component f_12345678 <label class="a" @{..attrs}><input @{..bindings} /><script>r##"const [n] = pp.state(0);"##</script></label>"###,
        "src/components/f.rs",
    );
    assert!(
        both.contains(" class=\"a\" @{..attrs} @carry(bindings)><input @reads-props"),
        "{both}"
    );

    // Children between tags read their writer's scope, so the same root
    // serves them.
    let children = markup(
        r###"@component f_12345678 <section><Card><input @{..bindings} /></Card><script>r##"const [n] = pp.state(0);"##</script></section>"###,
        "src/components/f.rs",
    );
    assert!(
        children.contains("@carry(bindings)") && children.contains("<input @reads-props"),
        "{children}"
    );

    // Children with a script of their own are a block with no such root.
    let own = markup(
        r###"@component f_12345678 <section><Card><div><input @{..bindings} /><script>r##"const [m] = pp.state(0);"##</script></div></Card></section>"###,
        "src/components/f.rs",
    );
    assert!(own.contains(" @own-scope"), "{own}");
    assert!(!own.contains("@carry"), "{own}");
}

/// Where a binding was written is recorded for development diagnostics, and
/// only in a build with debug assertions: a release binary carries none.
#[test]
fn an_origin_names_the_file_and_line_and_is_left_out_of_a_release_build() {
    let tokens = template(
        r###"<section><p>{team.name}</p></section>"###,
        "src/app/page.rs",
        None,
    )
    .unwrap_or_else(|msg| panic!("{msg}"));
    let parsed = parse::parse(tokens).unwrap_or_else(|e| panic!("{}", e.msg));
    let out = origin(
        &parsed.client_code[0],
        "src/app/teams/page.rs",
        42,
        Some("page_teams"),
    )
    .to_string();
    assert!(out.contains("# [cfg (debug_assertions)]"), "{out}");
    assert!(out.contains("ClientOrigin"), "{out}");
    assert!(out.contains("key : \"team.name\""), "{out}");
    assert!(out.contains("file : \"src/app/teams/page.rs\""), "{out}");
    assert!(out.contains("line : 42u32"), "{out}");
    // The block that wrote it, which the runtime names when the code fails.
    assert!(out.contains("component : \"page_teams\""), "{out}");
}

/// A build with debug assertions writes each piece of static markup through
/// the template's record, where a development server can replace it, and a
/// release build writes the literal.
#[test]
fn static_markup_is_written_through_the_template_record_in_a_debug_build() {
    STATICS.take();
    let ops = ops_of(
        r#"<main><p>"hello "@{name}"."</p></main>"#,
        "src/lib/widgets.rs",
    );
    let out = emit(ops, None, Finish::Carry(Vec::new(), String::new())).to_string();
    let record = template_record(None).to_string();
    assert_eq!(out.matches(":: rahti :: hot :: fixed").count(), 2, "{out}");
    assert_eq!(
        out.matches("# [cfg (not (debug_assertions))] __rahti . push_str")
            .count(),
        2,
        "{out}"
    );
    assert!(out.contains("& __RAHTI_TEMPLATE , 0usize"), "{out}");
    assert!(out.contains("& __RAHTI_TEMPLATE , 1usize"), "{out}");
    // The record holds the pieces in the order they are written, and
    // nothing of it exists in a release build.
    let (first, second) = (record.find("hello").unwrap(), record.find(".</p>").unwrap());
    assert!(first < second, "{record}");
    assert_eq!(
        record.matches("# [cfg (debug_assertions)]").count(),
        2,
        "{record}"
    );
    assert!(
        record.contains(":: rahti :: hot :: Registered (& __RAHTI_TEMPLATE)"),
        "{record}"
    );
    assert!(STATICS.take().is_empty());
}

/// A block that is one component tag is the component's markup, handed on
/// as it was returned: no buffer of its own to copy it into, which doubled
/// the cost of a row written as a tag.
#[test]
fn a_block_of_one_component_tag_is_its_value() {
    let code = component_code("rows", "<Cell n=@{n} />");
    assert!(code.contains("__rahti_call"), "{code}");
    assert!(!code.contains("with_capacity"), "{code}");
    let code = component_code("rows", "<li><Cell n=@{n} /></li>");
    assert!(code.contains("with_capacity"), "{code}");
}
