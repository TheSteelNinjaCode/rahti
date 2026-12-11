//! The block `html!` names children that carry a `<script>`.
//!
//! Such children are a block of their own. `html!` gives them an id of their
//! own at compile time, made from the block that wrote them and the line of
//! the component tag they sit in (`writer_c25`), writes it on the page, and
//! records their code under it. So a report from inside them names the block
//! it came from, and a report from the writer never lands in them.

use rahti::client::{ClientKind, ClientOrigin};
use rahti::{Html, component, html};

#[component]
fn NestedFrame(children: Html) -> Html {
    html! {
        <div>
            @{children}
        </div>
    }
}

const ABOVE: u32 = line!();
#[component]
fn NestedHost() -> Html {
    html! {
        <section>
            <p>{nested_host_value}</p>
            <NestedFrame>
                <div>
                    <p>{nested_child_value}</p>
                    <script>r##"
                        const nested_child_value = 2;
                    "##</script>
                </div>
            </NestedFrame>
            <script>r##"
                const nested_host_value = 1;
            "##</script>
        </section>
    }
}

fn recorded(kind: ClientKind, key_has: &str) -> &'static ClientOrigin {
    rahti::inventory::iter::<ClientOrigin>()
        .find(|origin| {
            origin.kind == kind
                && origin.file.ends_with("tests/client_origins_nested.rs")
                && origin.key.contains(key_has)
        })
        .unwrap_or_else(|| panic!("no {kind:?} origin with {key_has}"))
}

#[test]
fn scripted_children_are_a_block_with_an_id_of_their_own() {
    let page = NestedHost();
    if !cfg!(debug_assertions) {
        return;
    }
    let host = recorded(ClientKind::Expression, "nested_host_value");
    let child = recorded(ClientKind::Expression, "nested_child_value");
    assert!(!host.component.is_empty());
    let tag_line = ABOVE + 6;
    assert_eq!(child.component, format!("{}_c{tag_line}", host.component));

    // The page carries the same id, and the child's script is recorded as
    // that block's.
    let stamped = format!("pp-component=\"{}\"", child.component);
    assert!(page.as_str().contains(&stamped), "{}", page.as_str());
    assert!(rahti::inventory::iter::<ClientOrigin>().any(|origin| {
        origin.kind == ClientKind::Script
            && origin.file.ends_with("tests/client_origins_nested.rs")
            && origin.component == child.component
    }));
}

#[component]
fn KeyedRows() -> Html {
    html! {
        <ul>
            <template pp-for="keyed_row in keyed_rows">
                <li key={keyed_row.id} title={keyed_row.label}>{keyed_row.label}</li>
            </template>
            <script>r##"
                const keyed_rows = [{ id: 1, label: "a" }];
            "##</script>
        </ul>
    }
}

/// Each origin records the attribute its code is the value of, so a report
/// about a list's keys can name the `key={…}` its rows are written with.
#[test]
fn an_origin_records_the_attribute_it_is_written_in() {
    let _ = KeyedRows();
    if !cfg!(debug_assertions) {
        return;
    }
    let key = recorded(ClientKind::Expression, "keyed_row.id");
    assert_eq!(key.attribute, "key");
    let labels: Vec<&str> = rahti::inventory::iter::<ClientOrigin>()
        .filter(|origin| {
            origin.file.ends_with("tests/client_origins_nested.rs")
                && origin.key == "keyed_row.label"
        })
        .map(|origin| origin.attribute)
        .collect();
    assert!(
        labels.contains(&"title") && labels.contains(&""),
        "{labels:?}"
    );
    let script = rahti::inventory::iter::<ClientOrigin>()
        .find(|origin| origin.kind == ClientKind::Script && origin.component == key.component)
        .expect("the block's script");
    assert_eq!(script.attribute, "");
}
