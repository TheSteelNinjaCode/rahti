use super::*;

#[test]
fn preserves_static_markup_and_escaped_server_braces() {
    let input =
        r#"<header><h1>Hello</h1></header><main><p>Literal &#123;user&#125; text</p></main>"#;
    assert_eq!(sanitize(input), input);
}

#[test]
fn omits_bound_input_date_value_and_url_attrs_to_prevent_browser_warnings() {
    let input = r#"<input type="date" value="{date}" min="{minDate}" name="due" /><img src="{avatar}" srcset="{srcset}" alt="User" /><video poster="{thumb}"></video>"#;
    assert_eq!(
        sanitize(input),
        r#"<input type="date" name="due" /><img alt="User" /><video></video>"#
    );
}

#[test]
fn strips_text_bindings_and_pp_handlers_and_component_scripts() {
    let input = r#"<section><p>Clicked {count} times</p><button pp-onclick="bump()" pp-ref="btn" disabled="{busy}">Go</button><script pp-script="abc" pp-data='[1]'></script></section>"#;
    assert_eq!(
        sanitize(input),
        r#"<section><p>Clicked  times</p><button>Go</button></section>"#
    );
}

#[test]
fn preserves_data_scripts_and_style_blocks() {
    let input = r#"<style>.card { color: red; }</style><script type="application/ld+json">{"@type":"Article"}</script>"#;
    assert_eq!(sanitize(input), input);
}

#[test]
fn keeps_hidden_boolean_and_static_class_tokens() {
    let input = r#"<div class="card {active ? 'on' : ''}" hidden="{!open}"><p>Body</p></div>"#;
    assert_eq!(
        sanitize(input),
        r#"<div class="card" hidden><p>Body</p></div>"#
    );
}

#[test]
fn drops_pp_for_templates_including_nested_templates() {
    let input = r#"<ul><template pp-for="row in rows"><li key="{row.id}"><template pp-for="sub in row.subs"><span>{sub}</span></template></li></template><li>Static</li></ul>"#;
    assert_eq!(sanitize(input), r#"<ul><li>Static</li></ul>"#);
}

#[test]
fn keeps_custom_element_light_dom_in_flow_and_strips_wrapper_inside_tables() {
    let flow = r#"<x-card label="Ada" count="{3}" key="{id}"><p>Hello</p></x-card>"#;
    assert_eq!(
        sanitize(flow),
        r#"<x-card label="Ada"><p>Hello</p></x-card>"#
    );

    let table =
        r#"<table><tbody><x-rows items="{rows}"><tr><td>Cell</td></tr></x-rows></tbody></table>"#;
    assert_eq!(
        sanitize(table),
        r#"<table><tbody><tr><td>Cell</td></tr></tbody></table>"#
    );
}

#[test]
fn strips_element_spread_and_dynamic_href() {
    let input = r#"<a href="{url}" {...rest} class="link">Read</a>"#;
    assert_eq!(sanitize(input), r#"<a class="link">Read</a>"#);
}

#[test]
fn projects_only_resolved_wrapper_classes_on_document_hosts() {
    use crate::definition::Definition;
    let mut uses = Uses::new();
    uses.tag("x-panel", || &Definition {
        key: "panel.rs#Panel",
        template: r#"<div style="{pp.props.rahtiValue0}" class="{pp.props.rahtiValue1}"><slot></slot><script pp-script="s"></script></div>"#,
        imports: &[],
        compose: None,
    });
    let mut out = String::new();
    sanitize_into(
        r#"<x-panel class="extra" rahti-value0="color:red" rahti-value1="flex extra &quot;safe&quot;">Text</x-panel><x-panel class="fallback" rahti-value1="{dynamic}"></x-panel>"#,
        &uses,
        &mut out,
    );
    assert_eq!(
        out,
        r#"<x-panel rahti-value0="color:red" class="flex extra &quot;safe&quot;">Text</x-panel><x-panel class="fallback"></x-panel>"#
    );
}

#[test]
fn leaf_projections_are_inert_and_exclude_slots_resources_and_forms() {
    assert_eq!(leaf_projection(r#"<button type="button" pp-onclick="{go()}">Open {count}<script pp-script="init"></script></button>"#).unwrap(), r#"<button type="button">Open </button>"#);
    for markup in [
        "<slot />",
        "<div><slot /></div>",
        "<form></form>",
        "<button>Submit</button>",
        "<img src=\"/a\">",
        "<x-child></x-child>",
        "<input>",
        "<template pp-for=\"x in xs\"></template>",
        "<style>p{color:red}</style>",
    ] {
        assert!(leaf_projection(markup).is_none(), "{markup}");
    }
}

#[test]
fn projection_runs_stop_at_changes_in_props_children_and_parser_context() {
    use crate::definition::{Definition, RegisteredDefinition};
    static LEAF: Definition = Definition {
        key: "tests/ssr.rs#Leaf",
        template: "<span>Ready</span>",
        imports: &[],
        compose: None,
    };
    inventory::submit! { RegisteredDefinition(&LEAF) }
    let mut uses = Uses::new();
    uses.tag("x-leaf", || &LEAF);
    let host = r#"<x-leaf label="Ada" pp-ref="{el}"></x-leaf>"#;
    let view = r#"<x-leaf label="Ada" pp-ssr><span>Ready</span></x-leaf>"#;
    let mut out = String::from("prefix");
    sanitize_into(
        &format!(
            r#"{host}{host}{host}<x-leaf label="Lin"></x-leaf><x-leaf>slot</x-leaf><table>{host}</table>é"#
        ),
        &uses,
        &mut out,
    );
    assert_eq!(
        out,
        format!(
            r#"prefix{view}{view}{view}<x-leaf label="Lin" pp-ssr><span>Ready</span></x-leaf><x-leaf>slot</x-leaf><table></table>é"#
        )
    );
}

#[tokio::test]
async fn plan_hints_are_bounded_exact_and_request_local() {
    let a = "a".repeat(32);
    let b = "b".repeat(32);
    let mut headers = HeaderMap::new();
    for invalid in [String::new(), "z".repeat(32), a.repeat(5), format!("{a},")] {
        headers.insert("x-pp-plans", invalid.parse().unwrap());
        assert!(known_plans(&headers).is_none());
    }
    headers.insert("x-pp-plans", format!("{a},{b}").parse().unwrap());
    scope_navigation(known_plans(&headers), async {
        assert!(negotiated(Some(&b)));
        assert!(!negotiated(Some("a")));
        scope_navigation(None, async {
            assert!(is_navigation());
            assert!(!negotiated(None));
        })
        .await;
        assert!(negotiated(Some(&a)));
    })
    .await;
    assert!(!is_navigation());
    assert!(!negotiated(None));
}
