//! Where `html!` wrote each piece of client code.
//!
//! A development diagnostic names the `file.rs:line` of a binding, handler
//! or script that failed on a page. That place is recorded by `html!` itself,
//! in a build with debug assertions and in no other, so this test compiles a
//! real template and reads what was recorded for it.

use rahti::client::{ClientKind, ClientOrigin};
use rahti::{Html, component, html};

const ABOVE: u32 = line!();
#[component]
fn OriginProbe() -> Html {
    html! {
        <section>
            <p>{origin_probe.name}</p>
            <button onclick={originProbe()}>"Go"</button>
            <script>r##"
                const origin_probe = { name: "x" };
                function originProbe() {}
            "##</script>
        </section>
    }
}

fn recorded(kind: ClientKind) -> Vec<&'static ClientOrigin> {
    rahti::inventory::iter::<ClientOrigin>()
        .filter(|origin| origin.kind == kind && origin.file.ends_with("tests/client_origins.rs"))
        .collect()
}

#[test]
fn each_binding_handler_and_script_records_its_file_and_line() {
    assert_eq!(
        <OriginProbe as rahti::client::ClientComponent>::definition().key,
        "crates/rahti/tests/client_origins.rs#OriginProbe"
    );
    let expressions = recorded(ClientKind::Expression);
    let handlers = recorded(ClientKind::Handler);
    let scripts = recorded(ClientKind::Script);

    if !cfg!(debug_assertions) {
        // A release build carries no origin at all.
        assert_eq!(rahti::inventory::iter::<ClientOrigin>().count(), 0);
        return;
    }
    let lines = |origins: &[&ClientOrigin]| -> Vec<(&str, u32)> {
        origins
            .iter()
            .map(|origin| (origin.key, origin.line))
            .collect()
    };
    assert_eq!(lines(&expressions), [("origin_probe.name", ABOVE + 5)]);
    assert_eq!(lines(&handlers), [("originProbe()", ABOVE + 6)]);
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0].line, ABOVE + 7);
}
