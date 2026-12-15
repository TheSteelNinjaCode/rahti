use super::*;
use std::str::FromStr;

/// The markup lines of the one scripted block in `source`.
fn lines(source: &str) -> Vec<String> {
    let found = by_script(TokenStream::from_str(source).unwrap());
    assert_eq!(found.len(), 1, "one block with a script of its own");
    found
        .into_values()
        .next()
        .unwrap()
        .into_iter()
        .map(|item| item.code)
        .collect()
}

const PAGE: &str = r###"
pub fn page() -> Html {
    html! {
        <section>
            <p hidden={domains.length > 0}>"No domains yet."</p>
            <input value={query} oninput={setQuery(event.currentTarget.value)} />
            <ul>
                <template pp-for="domain in shown()">
                    <li key={domain.id}>
                        {domain.name}
                        <template pp-for="(record, index) in domain.records">
                            <span onclick={pick(record, index)}>{record.value}</span>
                        </template>
                    </li>
                </template>
            </ul>
            <script>r##"
                const [domains, setDomains] = pp.state([]);
                const [query, setQuery] = pp.state("");
                function shown() { return domains; }
                function pick(record, index) {}
            "##</script>
        </section>
    }
}
"###;

#[test]
fn a_binding_is_one_line_in_its_scripts_scope() {
    let lines = lines(PAGE);
    assert!(
        lines.contains(&"void (domains.length > 0);".to_string()),
        "{lines:#?}"
    );
    assert!(lines.contains(&"void (query);".to_string()));
    // A `pp-for` collection is read where the loop is written, and a row
    // inside the loop it belongs to.
    assert!(lines.contains(&"void (shown());".to_string()));
    assert!(lines.contains(&"for (const domain of (shown())) { void (domain.id);}".to_string()));
    assert!(lines.contains(&"for (const domain of (shown())) { ((/** @param {Rahti.Text} __text */ (__text) => {})(domain.name));}".to_string()));
    assert!(
        lines.contains(&"for (const domain of (shown())) { void (domain.records);}".to_string())
    );
    assert!(
        lines.contains(
            &"for (const domain of (shown())) { for (const [index, record] of \
          Array.from(domain.records).entries()) { ((/** @param {Rahti.Text} __text */ (__text) => {})(record.value));}}"
                .to_string()
        )
    );
}

#[test]
fn a_handler_is_the_function_the_runtime_calls() {
    let lines = lines(PAGE);
    let input = lines
        .iter()
        .find(|line| line.contains("setQuery(event"))
        .unwrap();
    assert_eq!(
        input,
        "(/** @this {Rahti.ElementOf<\"input\">} @param {Rahti.On<\"input\", \"input\">} event */ \
         function (event) { ((/** @param {Rahti.Handled<\"input\", \"input\">} __handled */ \
         (__handled) => {})(setQuery(event.currentTarget.value))); });"
    );
    let row = lines
        .iter()
        .find(|line| line.contains("pick(record"))
        .unwrap();
    assert!(row.starts_with(
        "for (const domain of (shown())) { for (const [index, record] of \
         Array.from(domain.records).entries()) { (/** @this {Rahti.ElementOf<\"span\">} \
         @param {Rahti.On<\"span\", \"click\">} event */"
    ));
    assert!(row.ends_with("(__handled) => {})(pick(record, index))); });}}"));
}

#[test]
fn a_name_the_script_declares_is_not_given_to_a_handler_as_the_event() {
    let lines = lines(
        r###"fn page() -> Html { html! {
            <section>
                <button onclick={close(el, currentTarget, target)}>"Close"</button>
                <script>r##"
                    const el = pp.ref(null);
                    const target = "panel";
                    function close(ref, button, name) {}
                "##</script>
            </section>
        } }"###,
    );
    let handler = lines.iter().find(|line| line.contains("close(el")).unwrap();
    assert!(
        // Only the names the handler uses, and of those only the event's own.
        handler
            .contains("function (event) { const currentTarget = event.currentTarget; ((/** @param")
            && handler.ends_with("(close(el, currentTarget, target))); });"),
        "{handler}"
    );
}

#[test]
fn a_component_tags_props_are_read_in_the_writing_blocks_scope() {
    let lines = lines(
        r###"fn page() -> Html { html! {
            <section>
                <Picker value={chosen} on_pick={choose}>
                    <p>{chosen.label}</p>
                </Picker>
                <script>r##"
                    const [chosen, setChosen] = pp.state(null);
                    function choose(event) {}
                "##</script>
            </section>
        } }"###,
    );
    assert!(lines.contains(&"void (chosen);".to_string()), "{lines:#?}");
    // Children between the tags read the block that wrote them.
    assert!(lines.contains(
        &"((/** @param {Rahti.Text} __text */ (__text) => {})(chosen.label));".to_string()
    ));
    assert!(lines.contains(&"void (choose);".to_string()), "{lines:#?}");
}

#[test]
fn markup_with_no_script_is_found_where_its_template_starts() {
    // No script: a client component's markup, read against its props, at
    // its template's first token. Only a component's module looks it up; a
    // block that renders in the scope around it is never asked for.
    let scriptless = "fn row() -> Html { html! { <li>{row.name}</li> } }";
    let found = by_script(TokenStream::from_str(scriptless).unwrap());
    let column = scriptless.find("<li>").unwrap();
    let keys: Vec<_> = found.keys().collect();
    assert_eq!(keys, [&(1, column)]);
}

#[test]
fn a_template_bound_in_a_let_is_its_own_block() {
    let source = r###"fn page(rows: Vec<Row>) -> Html {
    let articles = Html::concat(rows.iter().map(|row| html! {
        <article>
            <p>{inner}</p>
            <script>r##"const inner = 1;"##</script>
        </article>
    }));
    html! {
        <section>
            {pp.props.articles}
            <p>{outer}</p>
            <script>r##"const outer = 1;"##</script>
        </section>
    } }"###;
    let found = by_script(TokenStream::from_str(source).unwrap());
    let mut blocks: Vec<Vec<String>> = found
        .into_values()
        .map(|items| items.into_iter().map(|item| item.code).collect())
        .collect();
    blocks.sort();
    assert_eq!(
        blocks,
        [
            ["((/** @param {Rahti.Text} __text */ (__text) => {})(inner));"],
            ["((/** @param {Rahti.Text} __text */ (__text) => {})(outer));"]
        ]
    );
}

#[test]
fn code_that_cannot_stand_on_one_line_is_left_out() {
    let lines = lines(
        r###"fn page() -> Html { html! {
            <section>
                <a href={"https://example.com/" + id}>"Open"</a>
                <p>{id}</p>
                <script>r##"const id = 1;"##</script>
            </section>
        } }"###,
    );
    assert_eq!(
        lines,
        ["((/** @param {Rahti.Text} __text */ (__text) => {})(id));"]
    );
}

#[test]
fn a_binding_is_placed_where_it_is_written() {
    let found = by_script(TokenStream::from_str(PAGE).unwrap());
    let items = found.into_values().next().unwrap();
    let hidden = items
        .iter()
        .find(|item| item.code == "void (domains.length > 0);")
        .unwrap();
    let line = PAGE.lines().nth(hidden.line - 1).unwrap();
    assert!(
        line[hidden.column..].starts_with("{domains.length > 0}"),
        "{line}"
    );
    // A `pp-for` is a quoted attribute: it is placed at its opening quote.
    let collection = items
        .iter()
        .find(|item| item.code == "void (shown());")
        .unwrap();
    let line = PAGE.lines().nth(collection.line - 1).unwrap();
    assert!(
        line[collection.column..].starts_with("\"domain in shown()\""),
        "{line}"
    );
}

/// A handler written as a function's name is called with the event, so it
/// is held to a function the event can be handed to; any other expression
/// is checked as the value it is.
#[test]
fn a_handler_written_as_a_name_is_held_to_the_event() {
    let lines = lines(
        r###"fn page() -> Html { html! {
            <section>
                <button onclick={save}>"Save"</button>
                <button onclick={pp.props.onPick}>"Pick"</button>
                <button onclick={save(id)}>"Call"</button>
                <script>r##"const id = 1; function save() {}"##</script>
            </section>
        } }"###,
    );
    let held = |name: &str| {
        format!(
            "((/** @template T @param {{T & Rahti.HandlerOf<T, \"button\", \"click\">}} __handled */ (__handled) => {{}})({name}));"
        )
    };
    assert!(lines[0].contains(&held("save")), "{}", lines[0]);
    assert!(lines[1].contains(&held("pp.props.onPick")), "{}", lines[1]);
    assert!(
        lines[2].contains("Rahti.Handled<\"button\", \"click\">"),
        "{}",
        lines[2]
    );
    assert!(!lines[2].contains("HandlerOf"), "{}", lines[2]);
}

/// What a binding shows as text is held to `Rahti.Text`, so an object, a
/// function or a symbol is a type error where it is written; a binding in
/// an attribute is not.
#[test]
fn a_binding_shown_as_text_is_held_to_text() {
    let lines = lines(
        r###"fn page() -> Html { html! {
            <section title={info}>
                <p>{info}</p>
                <script>r##"const info = { a: 1 };"##</script>
            </section>
        } }"###,
    );
    assert!(lines[0].contains("void (info);"), "{}", lines[0]);
    assert!(
        lines[1].contains("((/** @param {Rahti.Text} __text */ (__text) => {})(info));"),
        "{}",
        lines[1]
    );
}
