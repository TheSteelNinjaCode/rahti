//! The component each piece of client code is recorded under.
//!
//! A runtime message names a component by the key its route's description
//! gave it: a client component's `file#Function`. `html!` records that key
//! with each place, so a report narrows to the component that wrote it, and
//! the attribute the code is the value of, so a report about a list's keys
//! names the `key={…}` its rows are written with.

use rahti::client::{ClientKind, ClientOrigin};
use rahti::{Html, component, html};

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
fn an_origin_records_its_component_and_attribute() {
    let key = <KeyedRows as rahti::client::ClientComponent>::definition().key;
    if !cfg!(debug_assertions) {
        return;
    }
    let row_key = recorded(ClientKind::Expression, "keyed_row.id");
    assert_eq!(row_key.component, key);
    assert_eq!(row_key.attribute, "key");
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
    let script = recorded(ClientKind::Script, "");
    assert_eq!(script.component, key);
    assert_eq!(script.attribute, "");
}
