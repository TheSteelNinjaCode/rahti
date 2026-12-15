use super::*;

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "rahti-template-scripts-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/app")).unwrap();
    root
}

/// The text at a 1-based line and column of `source`, to the end of the line.
fn at(source: &str, line: u64, column: u64) -> String {
    source
        .lines()
        .nth(line as usize - 1)
        .unwrap()
        .chars()
        .skip(column as usize - 1)
        .collect()
}

/// The 1-based line and column of the first `needle` in `text`.
fn find(text: &str, needle: &str) -> (u64, u64) {
    let (row, line) = text
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(needle))
        .unwrap_or_else(|| panic!("`{needle}` is not in:\n{text}"));
    let column = line[..line.find(needle).unwrap()].chars().count();
    (row as u64 + 1, column as u64 + 1)
}

const PAGE: &str = r###"use rahti::prelude::*;

pub async fn page() -> Html {
    let rows = load().await;
    let title = load_title();
    let config = Config {
        limit: 10,
        open: true,
    };
    html! {
        <section>
            <p>{rows.length}</p>
            <script>r##"const [rows, setRows] = pp.state(pp.props.rows);
                const label = pp.props.title + rows.lenght;
                const config = pp.props.config; const after = config.limti;
                const literal = "@{not a slot}" + rows.nmae;
                async function reload() {
                    setRows(await pp.rpc("list", {}));
                }
            "##</script>
        </section>
    }
}
"###;

#[test]
fn a_script_is_written_as_the_function_the_runtime_runs() {
    let root = project("written");
    fs::write(root.join("src/app/page.rs"), PAGE).unwrap();
    let scripts = write(&root);
    assert_eq!(scripts.len(), 1);
    let script = &scripts[0];
    assert_eq!(script.file, "src/app/page.rs");
    assert_eq!(script.generated, ".rahti/check/src_app_page_rs.0.js");
    assert_eq!(
        fs::read_to_string(root.join(&script.generated)).unwrap(),
        script.text
    );
    // A Rust value is read from `pp.props`, as the script writes it.
    assert!(script.text.starts_with(
        "// @ts-check\n/** @param {PulsePoint.ComponentRuntime} pp */ \
         export function __script(pp) {const [rows, setRows] = pp.state(pp.props.rows);\n"
    ));
    assert!(
        script
            .text
            .contains("const label = pp.props.title + rows.lenght;\n")
    );
    assert!(
        script
            .text
            .contains("const literal = \"@{not a slot}\" + rows.nmae;\n")
    );
    assert!(script.text.ends_with("\n}\n"));
}

#[test]
fn the_runtime_is_typed_with_the_files_contracts_once_they_exist() {
    let root = project("contracts");
    fs::write(root.join("src/app/page.rs"), PAGE).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    let script = &collect(&root)[0];
    // A route file's `pp.props` is the Rust values its JavaScript reads.
    assert!(
        script.text.contains(
            "{PulsePoint.ComponentRuntime<{ rows: any, title: any, config: any }, \
             Rahti.RpcsOf<\"src/app/page.rs\">, Rahti.Sockets>} pp"
        ),
        "{}",
        script.text
    );
}

/// A client component's `pp.props` are its parameters: each typed, under
/// the name the runtime gives it, and any other name open for a callback
/// prop. A route file's parameters are not props.
#[test]
fn a_client_components_props_are_typed_from_its_parameters() {
    let root = project("parameter-props");
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::write(
        root.join("src/components/counter.rs"),
        r####"use rahti::{Html, component, html};

#[component]
pub fn Counter(
    label: &str,
    start_count: i32,
    value: Prop<String>,
    note: Option<Prop<Option<String>>>,
    on_close: Option<Callback>,
    on_change: Callback<String>,
    on_pick: Callback<(u32, String)>,
    children: Html,
) -> Html {
    html! {
        <div>
            {pp.props.children}
            <script>r##"
                const [count, setCount] = pp.state(pp.props.startCount);
            "##</script>
        </div>
    }
}
"####,
    )
    .unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        PAGE.replace("pub async fn page()", "pub async fn page(id: i32)"),
    )
    .unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    let scripts = collect(&root);
    let counter = scripts
        .iter()
        .find(|script| script.file == "src/components/counter.rs")
        .unwrap();
    assert!(
        counter.text.contains(
            "/** @typedef {{ label: string; startCount: number; \
             value: string; note?: string | null; \
             onClose?: () => void; \
             onChange: (value: string) => void; \
             onPick: (value0: number, value1: string) => void; \
             [value: `rahtiValue${number}`]: any }} Props */\n\
             /** @param {PulsePoint.ComponentRuntime<Props, "
        ),
        "{}",
        counter.text
    );
    let page = scripts
        .iter()
        .find(|script| script.file == "src/app/page.rs")
        .unwrap();
    assert!(
        page.text
            .contains("ComponentRuntime<{ rows: any, title: any, config: any }, "),
        "{}",
        page.text
    );
}

#[test]
fn a_position_in_the_written_file_is_the_position_the_author_wrote() {
    let root = project("positions");
    fs::write(root.join("src/app/page.rs"), PAGE).unwrap();
    let script = &collect(&root)[0];
    for needle in [
        // On the script's first line, after the function's own header.
        "setRows] = pp.state(",
        // After a server value on the same line.
        "rows.lenght",
        "config.limti",
        // After a literal `@{`.
        "rows.nmae",
        // On a line no server value touches.
        "pp.rpc(\"list\"",
    ] {
        let (line, column) = find(&script.text, needle);
        let (source_line, source_column) = script.source_position(line, column);
        assert!(
            at(PAGE, source_line, source_column).starts_with(needle),
            "`{needle}` at {line}:{column} was placed at {source_line}:{source_column}"
        );
    }
}

#[test]
fn a_position_outside_the_script_is_where_the_script_starts() {
    let root = project("outside");
    fs::write(root.join("src/app/page.rs"), PAGE).unwrap();
    let script = &collect(&root)[0];
    let start = find(PAGE, "r##\"const [rows");
    // The function's own header, and the brace that closes it.
    assert_eq!(script.source_position(2, 5), start);
    assert_eq!(script.source_position(1, 1), start);
    let last = script.text.lines().count() as u64;
    assert_eq!(script.source_position(last + 3, 1), start);
}

#[test]
fn every_script_of_a_file_is_found_and_tests_are_left_alone() {
    let root = project("several");
    fs::write(
        root.join("src/app/page.rs"),
        r####"
macro_rules! panel {
    () => {
        html! { <div><script>r##"const inMacro = 1;"##</script></div> }
    };
}
pub fn a() -> Html {
    html! { <div><script>r##"const first = 1;"##</script></div> }
}
pub fn b() -> Html {
    let inner = html! { <p><script>r###"const nested = "##";"###</script></p> };
    html! { <div>{pp.props.inner}<script>r##"
        // @ts-nocheck
        const skipped = 1;
    "##</script></div> }
}
"####,
    )
    .unwrap();
    fs::create_dir_all(root.join("src/tests")).unwrap();
    fs::write(
        root.join("src/tests/pages.rs"),
        r###"fn broken() -> Html { html! { <div><script>r##"const inTest = 1;"##</script></div> } }"###,
    )
    .unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "// <script> in a comment is not one\n",
    )
    .unwrap();

    let scripts = write(&root);
    let bodies: Vec<&str> = scripts
        .iter()
        .map(|script| script.text.lines().nth(1).unwrap())
        .collect();
    assert_eq!(scripts.len(), 3, "{bodies:?}");
    assert!(bodies[0].ends_with("{const inMacro = 1;"));
    assert!(bodies[1].ends_with("{const first = 1;"));
    assert!(bodies[2].ends_with("{const nested = \"##\";"));
    assert_eq!(scripts[2].generated, ".rahti/check/src_app_page_rs.2.js");
}

#[test]
fn a_script_that_is_gone_takes_its_file_with_it() {
    let root = project("removed");
    fs::write(root.join("src/app/page.rs"), PAGE).unwrap();
    let written = root.join(&write(&root)[0].generated);
    assert!(written.is_file());
    fs::write(root.join("src/app/page.rs"), "pub fn page() {}\n").unwrap();
    assert!(write(&root).is_empty());
    assert!(!written.exists());
}

const TYPED_PAGE: &str = "#[derive(Serialize)]\npub struct Row { pub id: i32, pub label: Option<String> }\n\npub fn page(rows: Vec<Row>, title: String) -> Html {\n    html! {\n        <section>\n            <script>r##\"\n                const rows = pp.props.rows;\n                const title = pp.props.title + rows[0].lable;\n                const size = pp.props.rows.length;\n            \"##</script>\n        </section>\n    }\n}\n";

#[test]
fn a_server_value_the_function_types_is_typed_in_the_written_file() {
    let root = project("typed-values");
    fs::write(root.join("src/lib.rs"), "pub mod app { pub mod page; }\n").unwrap();
    fs::write(root.join("src/app/page.rs"), TYPED_PAGE).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    let script = &collect(&root)[0];
    assert_eq!((script.typed_values, script.open_values.len()), (2, 0));
    assert!(script.text.starts_with(
        "// @ts-check\n/** @typedef {{ id: number; label: string | null }} Row */\n/** @param {"
    ));
    assert!(
        script
            .text
            .contains("@param {PulsePoint.ComponentRuntime<{ rows: Row[], title: string }, "),
        "{}",
        script.text
    );

    // The lines above the function do not move what is below it.
    let (line, column) = find(&script.text, "rows[0].lable");
    let (source_line, source_column) = script.source_position(line, column);
    assert!(
        at(TYPED_PAGE, source_line, source_column).starts_with("rows[0].lable"),
        "placed at {source_line}:{source_column}"
    );
}

const OPEN_PAGE: &str = "pub fn page(session: Session) -> Html {\n    let rows = session.projects();\n    let limit = session.limit();\n    let page_size: u32 = 20;\n    html! {\n        <section>\n            <script>r##\"const limit = pp.props.limit;\n                const literal = \"@{not a value}\";\n                const size = pp.props.pageSize; const rows = pp.props.rows;\n                const again = pp.props.rows;\n            \"##</script>\n        </section>\n    }\n}\n";

/// An open value is placed where the script first reads it: on the script's
/// first line, after the function's own header, and after a literal `@{`.
#[test]
fn an_open_server_value_is_placed_where_it_is_written() {
    let root = project("open-values");
    fs::write(root.join("src/lib.rs"), "pub mod app { pub mod page; }\n").unwrap();
    fs::write(root.join("src/app/page.rs"), OPEN_PAGE).unwrap();
    let script = &collect(&root)[0];
    assert_eq!(script.typed_values, 1);
    let mut open = script.open_values.clone();
    open.sort_by_key(|value| (value.line, value.column));
    assert_eq!(open.len(), 2, "{open:?}");
    for value in &open {
        assert!(
            at(OPEN_PAGE, value.line as u64, value.column as u64).starts_with(&value.expression),
            "{value:?}"
        );
    }
    assert_eq!(
        (open[0].line, open[0].expression.as_str()),
        (7, "pp.props.limit")
    );
    assert_eq!(open[0].why.bound_line, Some(3));
    assert_eq!(
        (open[1].line, open[1].expression.as_str()),
        (9, "pp.props.rows")
    );
    assert_eq!(open[1].why.name.as_deref(), Some("rows"));
    assert_eq!(open[1].why.bound_line, Some(2));
    assert!(open[1].why.reason.contains("on line 2 from a method call"));
}

const COMPONENT_IN_PAGE: &str = "pub fn page() -> Html {\n    html! {\n        <main><Row cells={[]} /></main>\n    }\n}\n\n#[component]\nfn Row(cells: Prop<Vec<Cell>>) -> Html {\n    html! {\n        <tr>\n            <script>r##\"const cells = pp.props.cells ?? [];\"##</script>\n        </tr>\n    }\n}\n";

/// A component written in a route file reads its own parameters as
/// `pp.props`, which are typed as its props: none of them is a route value
/// left open.
#[test]
fn a_component_in_a_route_file_reads_its_props_not_the_routes() {
    let root = project("component-in-page");
    fs::write(root.join("src/lib.rs"), "pub mod app { pub mod page; }\n").unwrap();
    fs::write(root.join("src/app/page.rs"), COMPONENT_IN_PAGE).unwrap();
    let scripts = collect(&root);
    let row = scripts
        .iter()
        .find(|script| script.text.contains("pp.props.cells"))
        .expect("the component's script is written");
    assert!(row.open_values.is_empty(), "{:?}", row.open_values);
    assert!(row.declares_props, "{}", row.text);
}

const MARKUP_PAGE: &str = "pub fn page() -> Html {\n    html! {\n        <section>\n            <p hidden={rows.lenght > 0}>\"Empty\"</p>\n            <template pp-for=\"row in rows\">\n                <button onclick={pick(row.idd)}>{row.name}</button>\n            </template>\n            <script>r##\"\n                const [rows, setRows] = pp.state([]);\n                function pick(id) {}\n            \"##</script>\n        </section>\n    }\n}\n";

#[test]
fn the_blocks_markup_follows_its_script_and_is_placed_where_it_was_written() {
    let root = project("markup");
    fs::write(root.join("src/app/page.rs"), MARKUP_PAGE).unwrap();
    // Before the first build nothing declares what a handler is called with.
    assert_eq!(collect(&root)[0].markup, 0);

    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    let script = &collect(&root)[0];
    // `hidden`, the `pp-for` collection, the handler and the row's text.
    assert_eq!(script.markup, 4);
    assert!(script.text.contains("\nvoid (rows.lenght > 0);\n"));
    assert!(
        script
            .text
            .contains("\nfor (const row of (rows)) { ((/** @param {Rahti.Text} __text */ (__text) => {})(row.name));}\n")
    );
    assert!(script.text.ends_with("\n}\n"));

    for (written, source) in [
        ("void (rows.lenght > 0);", "{rows.lenght > 0}"),
        ("pick(row.idd)", "{pick(row.idd)}"),
        (
            "((/** @param {Rahti.Text} __text */ (__text) => {})(row.name));",
            "{row.name}",
        ),
        ("void (rows);", "\"row in rows\""),
    ] {
        // An error anywhere on the line is at the binding.
        let (line, column) = find(&script.text, written);
        let (source_line, source_column) = script.source_position(line, column + 3);
        assert!(
            at(MARKUP_PAGE, source_line, source_column).starts_with(source),
            "`{written}` was placed at {source_line}:{source_column}"
        );
    }
    // The script's own lines are still its own.
    let (line, column) = find(&script.text, "function pick");
    let (source_line, source_column) = script.source_position(line, column);
    assert!(at(MARKUP_PAGE, source_line, source_column).starts_with("function pick"));
}

/// A component typed by its Rust parameters alone exports them as `Props`,
/// so a function handed to its `Callback<T>` takes its parameters' types
/// from `T`, and is checked once, as that prop.
#[test]
fn a_callers_function_is_typed_by_the_callback_it_is_handed_to() {
    let root = project("callback");
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "pub mod app { pub mod page; }\npub mod components { pub mod picker; }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/components/picker.rs"),
        "use crate::rahti::client::Callback;\n\n#[component]\npub fn Picker(on_pick: Callback<u32>) -> Html {\n    html! {\n        <button onclick={chosen()}>\"One\"\n            <script>r##\"\n                function chosen() { pp.props.onPick?.(1); }\n            \"##</script>\n        </button>\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        "use crate::components::picker::Picker;\n\npub fn page() -> Html {\n    html! {\n        <section>\n            <Picker on_pick={(value) => setPicked(value)} />\n            <script>r##\"\n                const [picked, setPicked] = pp.state(0);\n            \"##</script>\n        </section>\n    }\n}\n",
    )
    .unwrap();
    let scripts = collect(&root);
    let picker = scripts
        .iter()
        .find(|s| s.file == "src/components/picker.rs")
        .unwrap();
    let page = scripts
        .iter()
        .find(|s| s.file == "src/app/page.rs")
        .unwrap();

    assert!(
        picker.text.contains("onPick: (value: number) => void;"),
        "{}",
        picker.text
    );
    assert!(
        picker
            .text
            .contains("} Props */\n/** @param {PulsePoint.ComponentRuntime<Props, ")
    );
    assert_eq!(page.checked_props, 1);
    assert!(page.text.contains(
        "((/** @param {Rahti.Prop<import(\"./src_components_picker_rs.0.js\").Props, \"onPick\">} __prop */ (__prop) => {})((value) => setPicked(value)));"
    ));
    assert!(!page.text.contains("void ((value)"), "{}", page.text);
}

/// An object spread on a component's tag is handed to a function of any
/// part of the component's props, so each key is checked against the type
/// the component declares for it.
#[test]
fn a_spread_object_is_typed_by_the_props_it_fills() {
    let root = project("spread");
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "pub mod app { pub mod page; }\npub mod components { pub mod tag; }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/components/tag.rs"),
        "use crate::rahti::client::Prop;\n\n#[component]\npub fn Tag(count: Option<Prop<u32>>) -> Html {\n    html! {\n        <b>{shown}\n            <script>r##\"\n                const shown = pp.props.count;\n            \"##</script>\n        </b>\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        "use crate::components::tag::Tag;\n\npub fn page() -> Html {\n    html! {\n        <section>\n            <Tag {...opts} />\n            <script>r##\"\n                const opts = { count: 2 };\n            \"##</script>\n        </section>\n    }\n}\n",
    )
    .unwrap();
    let scripts = collect(&root);
    let page = scripts
        .iter()
        .find(|s| s.file == "src/app/page.rs")
        .unwrap();
    assert_eq!(page.checked_props, 1, "{}", page.text);
    assert!(
        page.text.contains(
            "((/** @param {Rahti.Spread<import(\"./src_components_tag_rs.0.js\").Props>} __prop */ (__prop) => {})(opts));"
        ),
        "{}",
        page.text
    );
}

fn props_project(name: &str, picker_params: &str, picker_script: &str) -> PathBuf {
    let root = project(name);
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "pub mod app { pub mod page; }\npub mod components { pub mod picker; }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/components/picker.rs"),
        format!(
            "#[component]\npub fn Picker({picker_params}) -> Html {{\n    html! {{\n        <div>\n            <p>{{pp.props.value}}</p>\n            <script>r##\"{picker_script}\"##</script>\n        </div>\n    }}\n}}\n"
        ),
    )
    .unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        "use crate::components::picker::Picker;\n\npub fn page() -> Html {\n    html! {\n        <section>\n            <template pp-for=\"row in rows\">\n                <Picker value={row.id} online_now={busy} />\n            </template>\n            <script>r##\"\n                const [rows, setRows] = pp.state([]);\n                const [busy, setBusy] = pp.state(false);\n                function pick(row) {}\n            \"##</script>\n        </section>\n    }\n}\n",
    )
    .unwrap();
    root
}

/// A component's `pp.props` are its parameters and no others: a `Prop<T>`
/// is `T`, one in an `Option` may be missing, and each tag of it is checked
/// against that type.
#[test]
fn a_component_types_its_props_from_its_signature_and_its_callers() {
    let root = props_project(
        "props",
        "value: Prop<u32>, online_now: Option<Prop<bool>>, on_pick: Callback<String>",
        "\n                /**\n                 * @typedef {object} Option\n                 * @property {string} id\n                 */\n                const shown = pp.props.value;\n            ",
    );
    let scripts = collect(&root);
    let page = scripts
        .iter()
        .find(|s| s.file == "src/app/page.rs")
        .unwrap();
    let picker = scripts
        .iter()
        .find(|s| s.file == "src/components/picker.rs")
        .unwrap();

    // The component: `pp.props` is `Props`, the signature's type, closed.
    assert!(picker.declares_props);
    assert!(
        picker.text.contains(
            "/** @typedef {{ value: number; onlineNow?: boolean; onPick: (value: string) => void; [value: `rahtiValue${number}`]: any }} Props */\n/** @param {PulsePoint.ComponentRuntime<Props, "
        ),
        "{}",
        picker.text
    );
    assert!(!picker.text.contains("[name: string]"), "{}", picker.text);
    // A type the script declares stays where it is written.
    assert!(picker.text.contains("export function __script(pp) {\n                /**\n                 * @typedef {object} Option"));
    let (line, column) = find(&picker.text, "const shown");
    let source = fs::read_to_string(root.join("src/components/picker.rs")).unwrap();
    let (source_line, source_column) = picker.source_position(line, column);
    assert!(at(&source, source_line, source_column).starts_with("const shown"));

    // The caller: each `{…}` prop is checked against it, in the loop it is
    // written in, under the name the component reads.
    assert_eq!(page.checked_props, 2);
    assert!(page.text.contains(
        "\nfor (const row of (rows)) { ((/** @param {Rahti.Prop<import(\"./src_components_picker_rs.0.js\").Props, \"value\">} __prop */ (__prop) => {})(row.id));}\n"
    ));
    assert!(
        page.text
            .contains(", \"onlineNow\">} __prop */ (__prop) => {})(busy));}\n")
    );
    assert!(!page.text.contains("\"onclick\">"));

    // An error in the check is at the prop.
    let page_source = fs::read_to_string(root.join("src/app/page.rs")).unwrap();
    let (line, column) = find(&page.text, "\"onlineNow\">");
    let (source_line, source_column) = page.source_position(line, column);
    assert!(at(&page_source, source_line, source_column).starts_with("{busy}"));
}

/// A component with no parameter has no props: `pp.props` names none.
#[test]
fn a_component_with_no_parameter_has_no_props() {
    let root = props_project("props-none", "", "const all = pp.props;");
    let scripts = collect(&root);
    let picker = scripts
        .iter()
        .find(|s| s.file == "src/components/picker.rs")
        .unwrap();
    assert!(
        picker
            .text
            .contains("/** @typedef {{ [value: `rahtiValue${number}`]: any }} Props */"),
        "{}",
        picker.text
    );
    assert!(
        !picker.text.contains("Record<string, any>"),
        "{}",
        picker.text
    );
}

#[test]
fn a_name_a_script_publishes_on_the_window_is_declared_for_the_checker() {
    let root = project("globals");
    fs::create_dir_all(root.join("public/js")).unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        "pub fn page() -> Html {\n    html! {\n        <section>\n            <script>r##\"\n                window.toast = { add() {} };\n                globalThis.SharedContext ??= pp.createContext(0);\n                if (window.ready === true) {}\n                const pick = (x) => window.scrollY;\n                mywindow.other = 1;\n            \"##</script>\n        </section>\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("public/js/store.js"),
        "globalThis.driveStore = makeStore();\nwindow.typedStore = makeStore();\n",
    )
    .unwrap();
    // A name the project declares itself keeps the type it was given there.
    fs::write(
        root.join("public/js/globals.d.ts"),
        "declare var typedStore: { get(): number };\n",
    )
    .unwrap();

    write(&root);
    let globals = fs::read_to_string(root.join(GLOBALS)).unwrap();
    let declared: Vec<&str> = globals
        .lines()
        .filter_map(|line| line.strip_prefix("/** @type {any} */ "))
        .collect();
    assert_eq!(
        declared,
        ["var SharedContext;", "var driveStore;", "var toast;"],
        "{globals}"
    );
    // It declares and is never itself checked.
    assert!(!globals.contains("@ts-check"));
}

/// A rewrite reads as a change to an editor watching the directory, so a
/// script whose text is the same keeps its file as it was.
#[test]
fn an_unchanged_script_is_not_written_again_and_a_removed_one_is_deleted() {
    let root = project("stable");
    fs::write(root.join("src/app/page.rs"), PAGE).unwrap();
    let scripts = write(&root);
    let written = root.join(&scripts[0].generated);
    let globals = root.join(GLOBALS);
    let stale = root.join(DIR).join("src_app_gone_rs.0.js");
    fs::write(&stale, "// a script whose template was deleted\n").unwrap();
    let modified = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    let (first, first_globals) = (modified(&written), modified(&globals));

    std::thread::sleep(std::time::Duration::from_millis(30));
    write(&root);

    assert_eq!(modified(&written), first);
    assert_eq!(modified(&globals), first_globals);
    assert!(!stale.exists());

    // An edit to the script is written.
    fs::write(
        root.join("src/app/page.rs"),
        PAGE.replace("pp.state", "pp.state /* edited */"),
    )
    .unwrap();
    let scripts = write(&root);
    assert_eq!(fs::read_to_string(&written).unwrap(), scripts[0].text);
    assert!(scripts[0].text.contains("/* edited */"));

    // With no scripts left, nothing stays behind.
    fs::remove_file(root.join("src/app/page.rs")).unwrap();
    assert!(write(&root).is_empty());
    assert!(!written.exists());
    assert!(!globals.exists());
}

const INFERRED_PAGE: &str = "pub fn page() -> Html {\n    html! {\n        <section>\n            <form onsubmit={add(event)}>\n                <input name=\"title\" oninput={track(e)} />\n                <select onchange={track(event)}></select>\n            </form>\n            <button onclick={typed(event)}>\"Go\"</button>\n            <script>r##\"\n                const [n, setN] = pp.state(pp.props.count);\n                async function add(event) {\n                    try {\n                        await pp.rpc(\"add\", {});\n                    } catch (failure) { setN(failure.status); }\n                }\n                const track = (event) => setN(event.currentTarget.value.length);\n                /** @param {MouseEvent} event */\n                function typed(event) {}\n            \"##</script>\n        </section>\n    }\n}\n";

/// A function a handler hands its event to takes that event's type, and the
/// `catch` around a `pp.rpc` call the error it rejects with, without the
/// script saying either; what the author typed is left as written.
#[test]
fn a_handlers_event_and_an_rpcs_error_are_typed_for_the_script() {
    let root = project("inferred");
    fs::write(root.join("src/app/page.rs"), INFERRED_PAGE).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    let script = &collect(&root)[0];
    let text = &script.text;

    assert!(
        text.contains("async function add(/** @type {Rahti.On<\"form\", \"submit\">} */ event) {"),
        "{text}"
    );
    // Called from two elements: the event of either.
    assert!(
        text.contains(
            "const track = (/** @type {Rahti.On<\"input\", \"input\"> | \
             Rahti.On<\"select\", \"change\">} */ event) =>"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "} catch (__rahti_caught_0) { const failure = /** @type \
             {PulsePoint.RuntimeRpcError} */ (__rahti_caught_0); setN(failure.status); }"
        ),
        "{text}"
    );
    // The author's own type stands.
    assert!(text.contains("function typed(event) {}"), "{text}");

    // What follows an inserted type on its line is still placed where the
    // author wrote it.
    for needle in [
        "setN(failure.status)",
        "setN(event.currentTarget",
        "event) {\n",
    ] {
        let (line, column) = find(text, needle.trim_end());
        let (source_line, source_column) = script.source_position(line, column);
        assert!(
            at(INFERRED_PAGE, source_line, source_column).starts_with(needle.trim_end()),
            "`{needle}` was placed at {source_line}:{source_column}: {}",
            at(INFERRED_PAGE, source_line, source_column)
        );
    }
}

/// Before the first build nothing declares an event's type, so none is
/// written; and a function no handler hands its event to is left untyped,
/// for the checker to ask for its `@param`.
#[test]
fn nothing_is_inferred_that_the_template_does_not_state() {
    let root = project("not-inferred");
    fs::write(root.join("src/app/page.rs"), INFERRED_PAGE).unwrap();
    assert!(!collect(&root)[0].text.contains("Rahti.On"));

    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        "pub fn page() -> Html {\n    html! {\n        <section>\n            <button onclick={pick(row.id)}>\"Go\"</button>\n            <script>r##\"\n                function pick(id) {}\n                function other(event) {}\n            \"##</script>\n        </section>\n    }\n}\n",
    )
    .unwrap();
    let text = &collect(&root)[0].text;
    assert!(text.contains("function pick(id) {}"), "{text}");
    assert!(text.contains("function other(event) {}"), "{text}");
}

/// A client component with no `<script>` still has props: its module types
/// its own markup with them, and exports them for its tags.
#[test]
fn a_component_with_no_script_is_typed_and_checked_by_its_props() {
    let root = project("props-scriptless");
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "pub mod app { pub mod page; }\npub mod components { pub mod field; }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/components/field.rs"),
        "use crate::rahti::client::{Callback, Prop};\n\n#[component]\npub fn Field(value: Option<Prop<String>>, on_change: Callback<String>) -> Html {\n    html! {\n        <input value={pp.props.value ?? \"\"} oninput={pp.props.onChange(event.currentTarget.value)} />\n    }\n}\n\n/// A server component: no props a script reads, so no module.\n#[component]\npub fn Plain() -> Html {\n    html! { <b>\"plain\"</b> }\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        "use crate::components::field::Field;\n\npub fn page() -> Html {\n    html! {\n        <section>\n            <Field value={email} on_change={setEmail} />\n            <script>r##\"\n                const [email, setEmail] = pp.state(\"\");\n            \"##</script>\n        </section>\n    }\n}\n",
    )
    .unwrap();
    let scripts = collect(&root);
    let fields: Vec<_> = scripts
        .iter()
        .filter(|s| s.file == "src/components/field.rs")
        .collect();
    assert_eq!(fields.len(), 1, "one module, for `Field` and not `Plain`");
    let field = fields[0];
    assert!(
        field.text.contains(
            "/** @typedef {{ value?: string; onChange: (value: string) => void; [value: `rahtiValue${number}`]: any }} Props */"
        ),
        "{}",
        field.text
    );
    // Its markup is read against them, at the place it is written.
    let (line, column) = find(&field.text, "pp.props.onChange(event");
    let source = fs::read_to_string(root.join("src/components/field.rs")).unwrap();
    let (source_line, source_column) = field.source_position(line, column);
    assert!(
        at(&source, source_line, source_column).starts_with("{pp.props.onChange(event"),
        "{}\n{line}:{column} -> {source_line}:{source_column}",
        field.text
    );

    // Its tag is checked against the module's `Props`.
    let page = scripts
        .iter()
        .find(|s| s.file == "src/app/page.rs")
        .unwrap();
    // `value`, and the arrow handed to `on_change`.
    assert_eq!(page.checked_props, 2);
    assert!(
        page.text
            .contains("import(\"./src_components_field_rs.0.js\").Props, \"value\">"),
        "{}",
        page.text
    );
}

/// A field of a `Prop` written alone in a component's markup is the
/// browser's to read, so it is checked with the script's types; one of a
/// value the server knows is Rust's, which rustc checks.
#[test]
fn a_props_field_written_alone_is_checked_when_the_browser_holds_it() {
    let root = project("alone-field");
    fs::create_dir_all(root.join("src/components")).unwrap();
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(
        root.join(crate::script_check::CONTRACTS_PATH),
        "declare namespace Rahti {}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/lib.rs"),
        "pub mod components { pub mod card; }\n",
    )
    .unwrap();
    let source = "#[component]\npub fn Card(card: Prop<Item>, info: Item) -> Html {\n    html! {\n        <p title={pp.props.card.titel}>{pp.props.card.title}\" \"{pp.props.info.title}\" \"{pp.props.card}</p>\n    }\n}\n";
    fs::write(root.join("src/components/card.rs"), source).unwrap();

    let scripts = collect(&root);
    let card = scripts
        .iter()
        .find(|s| s.file == "src/components/card.rs")
        .unwrap();
    assert!(
        card.text.contains("\nvoid (pp.props.card.titel);"),
        "{}",
        card.text
    );
    assert!(
        card.text.contains("\nvoid (pp.props.card.title);"),
        "{}",
        card.text
    );
    assert!(!card.text.contains("pp.props.info.title"), "{}", card.text);
    assert!(
        !card.text.contains("void (pp.props.card);"),
        "{}",
        card.text
    );

    // An error in it is at the value's name, where it is written.
    let (line, column) = find(&card.text, "pp.props.card.titel");
    let (source_line, source_column) = card.source_position(line, column);
    assert!(at(source, source_line, source_column).starts_with("card.titel}"));
}
