use super::*;

/// The fields named in a page whose template is `markup` and `script`.
fn fields(markup: &str, script: &str) -> Vec<String> {
    let source = format!(
        "pub fn page() -> Html {{\n    html! {{\n<section>\n{markup}\n<script>r##\"{script}\"##</script>\n</section>\n    }}\n}}\n"
    );
    named(&source)
}

fn named(source: &str) -> Vec<String> {
    in_source("src/app/page.rs", source)
        .into_iter()
        .map(|field| {
            format!(
                "{}:{} {}={}",
                field.line, field.element, field.attribute, field.source
            )
        })
        .collect()
}

const STATE: &str = "const [name, setName] = pp.state(\"\"); const [on, setOn] = pp.state(false);";

#[test]
fn a_bound_field_nothing_updates_is_named() {
    for (markup, expected) in [
        (r#"<input value={name} />"#, "4:input value=name"),
        (
            r#"<form onsubmit={save(event)}><input type="text" value={row ? row.name : ""} /></form>"#,
            r#"4:input value=row ? row.name : """#,
        ),
        (
            r#"<textarea value={name}></textarea>"#,
            "4:textarea value=name",
        ),
        (
            r#"<select value={name}><option value="a">"A"</option></select>"#,
            "4:select value=name",
        ),
        (
            r#"<input type="checkbox" checked={on} />"#,
            "4:input checked=on",
        ),
        // Editable whenever the condition is false.
        (
            r#"<input value={name} disabled={on} />"#,
            "4:input value=name",
        ),
        // A click handler elsewhere hears no typing.
        (
            r#"<div onclick={open()}><input value={name} /></div>"#,
            "4:input value=name",
        ),
        (
            r#"<Card title="x"><input value={name} /></Card>"#,
            "4:input value=name",
        ),
        // Written inline in the page's own markup.
        (
            r#"@{if admin { html! { <input value={name} /> } } else { Html::empty() }}"#,
            "4:input value=name",
        ),
    ] {
        assert_eq!(fields(markup, STATE), [expected], "{markup}");
    }
}

#[test]
fn a_field_that_keeps_its_edits_is_not() {
    for markup in [
        r#"<input value={name} oninput={setName(event.currentTarget.value)} />"#,
        r#"<select value={name} onchange={setName(event.currentTarget.value)}></select>"#,
        r#"<input value={name} onblur={setName(event.currentTarget.value)} />"#,
        r#"<input type="checkbox" checked={on} onclick={setOn(!on)} />"#,
        // The form, or a component around it, hears the edit.
        r#"<form oninput={edit(event)}><p><input value={name} /></p></form>"#,
        r#"<form onchange={edit(event)}>@{html! { <input value={name} /> }}</form>"#,
        r#"<Fields on_change={edit}><input value={name} /></Fields>"#,
        // Not the user's to edit.
        r#"<input value={name} readonly />"#,
        r#"<input value={name} disabled />"#,
        r#"<input value={name} readonly={true} />"#,
        r#"<input type="hidden" name="id" value={name} />"#,
        r#"<input type="submit" value={name} />"#,
        // A checkbox's `value` is what it submits, not its state.
        r#"<input type="checkbox" value={name} />"#,
        r#"<input type={kind} value={name} />"#,
        // HTML's defaults, and a field that is bound to nothing.
        r#"<input value="Ada" />"#,
        r#"<input value=@{user.name} />"#,
        r#"<input value={undefined} />"#,
        // What a spread carries is not known.
        r#"<input value={name} {...rest} />"#,
        r#"<progress value={done} max="10"></progress>"#,
        r#"<option value={name}>"A"</option>"#,
    ] {
        assert_eq!(fields(markup, STATE), Vec::<String>::new(), "{markup}");
    }
}

/// The script adds the listener itself.
#[test]
fn a_script_that_listens_is_left_alone() {
    let script = "const [name] = pp.state(\"\"); const field = pp.ref(null); \
                  pp.effect(() => { field.current.addEventListener(\"input\", edit); }, []);";
    assert_eq!(
        fields(r#"<input pp-ref={field} value={name} />"#, script),
        Vec::<String>::new()
    );
    // A listener for anything else says nothing about the field.
    let script = "const [name] = pp.state(\"\"); \
                  pp.effect(() => { window.addEventListener(\"online\", check); }, []);";
    assert_eq!(
        fields(r#"<input value={name} />"#, script),
        ["4:input value=name"]
    );
}

/// A component reads its props with no script. A helper's template is placed
/// in one this cannot see.
#[test]
fn a_component_is_read_and_a_helper_is_not() {
    let component = |markup: &str| {
        named(&format!(
            "#[component]\npub fn Field(value: Prop<String>) -> Html {{\n    html! {{ {markup} }}\n}}\n"
        ))
    };
    assert_eq!(
        component("<input value={pp.props.value} />"),
        ["3:input value=pp.props.value"]
    );
    assert_eq!(
        component("<input value={pp.props.value} oninput={pp.props.onInput(event)} />"),
        Vec::<String>::new()
    );
    assert_eq!(
        named("fn field() -> Html {\n    html! { <input value={name} /> }\n}\n"),
        Vec::<String>::new()
    );
}

#[test]
fn a_field_is_placed_at_its_binding() {
    let source = "fn page() -> Html {\n    html! {\n        <p>\n            <input value={name} />\n            <script>r##\"const name = 1;\"##</script>\n        </p>\n    }\n}\n";
    let found = in_source("src/app/page.rs", source);
    let line = source.lines().nth(3).unwrap();
    assert_eq!(
        (found[0].line, found[0].column),
        (4, line.find('{').unwrap() + 1)
    );
    assert_eq!(
        found[0].message(),
        "`<input value={name}>` has no `oninput`, so what the user types is undone by the next \
         render, whatever causes it"
    );
}
