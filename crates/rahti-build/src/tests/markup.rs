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
    assert!(lines.contains(&"for (const domain of (shown())) { void (domain.name);}".to_string()));
    assert!(
        lines.contains(&"for (const domain of (shown())) { void (domain.records);}".to_string())
    );
    assert!(
        lines.contains(
            &"for (const domain of (shown())) { for (const [index, record] of \
          Array.from(domain.records).entries()) { void (record.value);}}"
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
                <Picker value={chosen} onclick={choose(event)}>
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
    assert!(lines.contains(&"void (chosen.label);".to_string()));
    // The caller does not write the component's root element.
    assert!(lines.iter().any(|line| {
        line.contains("@this {Rahti.ElementOf<\"\">} @param {Rahti.On<\"\", \"click\">} event")
    }));
}

#[test]
fn markup_with_no_certain_scope_is_not_written() {
    // No script: the block renders in the scope of the block around it.
    let scriptless = "fn row() -> Html { html! { <li>{row.name}</li> } }";
    assert!(by_script(TokenStream::from_str(scriptless).unwrap()).is_empty());

    // Fragment-rooted children read the component they are passed to.
    let lines = lines(
        r###"fn page() -> Html { html! {
            <section>
                <Panel>
                    <>
                        <p>{panelOnly}</p>
                    </>
                </Panel>
                <p>{own}</p>
                <script>r##"const own = 1;"##</script>
            </section>
        } }"###,
    );
    assert_eq!(lines, ["void (own);"]);
}

#[test]
fn a_template_inside_anothers_server_value_is_its_own_block() {
    let source = r###"fn page(rows: Vec<Row>) -> Html { html! {
        <section>
            @{rows.iter().map(|row| html! {
                <article>
                    <p>{inner}</p>
                    <script>r##"const inner = 1;"##</script>
                </article>
            })}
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
    assert_eq!(blocks, [["void (inner);"], ["void (outer);"]]);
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
    assert_eq!(lines, ["void (id);"]);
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

/// Children between component tags that carry a `<script>` are a block of
/// their own, paired with that script; a template holding two is checked in
/// both, and code the page writes outside them reads neither.
#[test]
fn each_scripted_child_block_is_paired_with_its_own_script() {
    let source = r###"fn page() -> Html { html! {
        <main>
            <p>{outside}</p>
            <Card>
                <form onsubmit={submit(event)}>
                    <input value={draft} />
                    <script>r##"const [draft, setDraft] = pp.state(""); function submit(event) {}"##</script>
                </form>
            </Card>
            <Card>
                <ul>
                    <template pp-for="request in requests">
                        <li><button onclick={decide(request, true)}>{request.name}</button></li>
                    </template>
                    <script>r##"const [requests] = pp.state([]); function decide(request, ok) {}"##</script>
                </ul>
            </Card>
        </main>
    } }"###;
    let found = by_script(TokenStream::from_str(source).unwrap());
    assert_eq!(found.len(), 2, "one entry per scripted block");
    let mut blocks: Vec<(usize, Vec<String>)> = found
        .into_iter()
        .map(|((line, _), items)| (line, items.into_iter().map(|i| i.code).collect()))
        .collect();
    blocks.sort();
    let (first, second) = (&blocks[0].1, &blocks[1].1);
    assert!(first.contains(&"void (draft);".to_string()), "{first:#?}");
    assert!(
        first.iter().any(|line| line.contains("submit(event)")),
        "{first:#?}"
    );
    assert!(
        !first.iter().any(|line| line.contains("request")),
        "{first:#?}"
    );
    assert!(
        second.contains(&"void (requests);".to_string()),
        "{second:#?}"
    );
    assert!(
        second
            .iter()
            .any(|line| line.contains("decide(request, true)")),
        "{second:#?}"
    );
    assert!(
        !second.iter().any(|line| line.contains("draft")),
        "{second:#?}"
    );
    assert!(
        !blocks
            .iter()
            .flat_map(|(_, lines)| lines)
            .any(|line| line.contains("outside")),
        "{blocks:#?}"
    );
}

/// Children with a script of their own, written in a row of the writer's
/// `pp-for`, read the row's variable but not the writer's collection: the
/// loop's variable is declared, and the collection is the writer's to check.
#[test]
fn a_scripted_child_in_the_writers_loop_declares_the_row_variable() {
    let source = r###"fn page() -> Html { html! {
        <main>
            <template pp-for="team in teams">
                <div key={team.id}>
                    <Shell>
                        <div>
                            <span>{team.name}{local}</span>
                            <script>r##"const [local] = pp.state(0);"##</script>
                        </div>
                    </Shell>
                </div>
            </template>
            <script>r##"const teams = [{ id: 1, name: "a" }];"##</script>
        </main>
    } }"###;
    let found = by_script(TokenStream::from_str(source).unwrap());
    let child = found
        .values()
        .find(|items| items.iter().any(|item| item.code.contains("local")))
        .expect("the child block");
    for item in child {
        assert!(!item.code.contains("of (teams)"), "{}", item.code);
    }
    assert!(
        child.iter().any(|item| item
            .code
            .contains("const team = /** @type {any} */ (undefined)")
            && item.code.contains("team.name")),
        "{:#?}",
        child.iter().map(|item| &item.code).collect::<Vec<_>>()
    );
    let writer = found
        .values()
        .find(|items| items.iter().any(|item| item.code.contains("team.id")))
        .expect("the writer");
    assert!(
        writer
            .iter()
            .any(|item| item.code.contains("for (const team of (teams))")),
        "{:#?}",
        writer.iter().map(|item| &item.code).collect::<Vec<_>>()
    );
}
