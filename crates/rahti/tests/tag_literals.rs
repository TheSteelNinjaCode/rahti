//! A braced literal on a component's tag, `count={3}`, `open={false}`,
//! `offset={-3}`: one form for a Rust parameter and a `Prop`, as TSX writes
//! it.

use rahti::client::Prop;
use rahti::{Html, component, html};

/// A server component: each literal is the Rust value it names.
#[component]
fn Shown(count: u32, offset: i32, ratio: f64, open: bool, wide: bool, limit: Option<u8>) -> Html {
    let limit = limit.map_or("none".to_string(), |n| n.to_string());
    let summary = format!("{count} {offset} {ratio} {open} {wide} {limit}");
    html! {
        <p>{pp.props.summary}</p>
    }
}

/// A client component: a Rust parameter and a `Prop` take the literal alike.
#[component]
fn Pager(count: u32, offset: Prop<i32>, open: Option<Prop<bool>>, wide: Prop<bool>) -> Html {
    html! {
        <div>
            <b>{shown}</b>
            <script>r##"
                const shown = `${pp.props.count} ${pp.props.offset} ${pp.props.open} ${pp.props.wide}`;
            "##</script>
        </div>
    }
}

#[test]
fn a_server_component_takes_each_literal_as_its_rust_value() {
    let page = html! {
        <div>
            <Shown count={3} offset={-3} ratio={1.5} open={false} wide limit={7} />
        </div>
    };
    assert_eq!(page.as_str(), "<div><p>3 -3 1.5 false true 7</p></div>");
}

#[test]
fn a_client_component_is_handed_each_literal_as_the_browser_reads_it() {
    let page = html! {
        <div>
            <Pager count={3} offset={-3} open={false} wide />
        </div>
    };
    assert_eq!(
        page.as_str(),
        "<div><x-pager count=\"{3}\" offset=\"{-3}\" open=\"{false}\" wide=\"{true}\"></x-pager></div>"
    );
}
