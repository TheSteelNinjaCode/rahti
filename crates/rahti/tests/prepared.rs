//! Exercise both the hot-reload writer and the release-only placement cache.
use rahti::{Html, component, html};
use std::sync::atomic::{AtomicUsize, Ordering};

#[component]
fn Logo() -> Html {
    html! { <b>"Rahti"</b> }
}

#[component]
fn Toggle() -> Html {
    html! {
        <button onclick={setOpen(!open)}>
            {open}
            <script>r##"const [open, setOpen] = pp.state(false);"##</script>
        </button>
    }
}

static CALLS: AtomicUsize = AtomicUsize::new(0);

#[component]
fn User() -> Html {
    let name = if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
        "Ada"
    } else {
        "Lin <{x}>"
    };
    html! { <span>@{name}</span> }
}

fn fixed() -> Html {
    html! { <section><Logo /><Toggle /><Toggle /></section> }
}

fn account() -> Html {
    html! { <main><Logo /><User /><Toggle /></main> }
}

#[test]
fn fixed_instances_share_markup_but_rust_reads_stay_live() {
    const {
        assert!(<Logo as rahti::client::Required>::FIXED);
        assert!(<Toggle as rahti::client::Required>::FIXED);
        assert!(!<User as rahti::client::Required>::FIXED);
    }
    let first = fixed();
    let second = fixed();
    assert_eq!(first, second);
    assert_eq!(first.as_str().matches("<x-toggle>").count(), 2);
    if !cfg!(debug_assertions) {
        assert!(std::ptr::eq(first.as_str(), second.as_str()));
    }
    assert_eq!(
        account().as_str(),
        "<main><b>Rahti</b><span>Ada</span><x-toggle></x-toggle></main>"
    );
    assert_eq!(
        account().as_str(),
        "<main><b>Rahti</b><span>Lin &lt;&#123;x&#125;&gt;</span><x-toggle></x-toggle></main>"
    );
    assert_eq!(CALLS.load(Ordering::SeqCst), 2);
}

struct Serial(usize);

impl Default for Serial {
    fn default() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        Self(NEXT.fetch_add(1, Ordering::SeqCst))
    }
}

#[component]
fn Ticket(serial: Serial) -> Html {
    html! { <i>@{serial.0}</i> }
}

#[component]
fn Audited() -> Html {
    AUDITS.fetch_add(1, Ordering::SeqCst);
    html! { <strong>"Read"</strong> }
}

static AUDITS: AtomicUsize = AtomicUsize::new(0);

#[test]
fn omitted_defaults_and_side_effects_are_observable_each_time() {
    fn render() -> Html {
        html! { <section><Audited /><Ticket /></section> }
    }
    assert!(render().as_str().contains("<i>1</i>"));
    assert!(render().as_str().contains("<i>2</i>"));
    assert_eq!(AUDITS.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn mixed_values_are_evaluated_once_per_request_in_authored_order() {
    use axum::response::IntoResponse;
    fn layout(children: Html) -> Html {
        html! { <html><body>@{children}</body></html> }
    }
    fn page(name: &str, disabled: bool, title: Option<&str>, calls: &mut Vec<u8>) -> Html {
        html! {
            <main>
                <Logo />
                <p>@{{ calls.push(1); name }}</p>
                <button disabled=@{{ calls.push(2); disabled }} title=@{{ calls.push(3); title }}>"Save"</button>
                <Toggle />
            </main>
        }
    }
    for (name, disabled, title) in [("Ada", true, Some("a\"b")), ("Lin <{x}>", false, None)] {
        let mut calls = Vec::new();
        let html = page(name, disabled, title, &mut calls);
        assert_eq!(calls, [1, 2, 3]);
        let expected = html.as_str().to_owned();
        assert_eq!(expected.contains(" disabled=\"\""), disabled);
        assert_eq!(expected.contains(" title=\"a&quot;b\""), title.is_some());
        if !disabled {
            assert!(expected.contains("Lin &lt;&#123;x&#125;&gt;"));
        }
        let res = rahti::apply_root_layout(layout, html.__route("page").into_response()).await;
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let doc = std::str::from_utf8(&bytes).unwrap();
        let payload = doc
            .split_once(" pp-app>")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        let data: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(data["components"]["page"]["template"], expected);
        assert!(data["components"]["page"]["imports"]["x-toggle"].is_string());
        assert_eq!(calls, [1, 2, 3]);
    }
}

#[tokio::test]
async fn projections_and_imports_survive_dynamic_children_and_large_values() {
    use axum::response::IntoResponse;
    fn layout(children: Html) -> Html {
        html! { <html><body>@{children}</body></html> }
    }
    fn render(name: &str, extra: Html) -> Html {
        html! {
            <main>
                <Logo />
                <p>@{name}</p>
                @{extra}
                <strong>@{name}</strong>
                <span>@{name}</span>
            </main>
        }
    }
    let large = "x".repeat(70000);
    for (name, child) in [
        ("Ada", false),
        ("<Lin> 🦀", true),
        (large.as_str(), false),
        ("Kay", false),
    ] {
        let extra = if child {
            html! { <Toggle /> }
        } else {
            Html::empty()
        };
        let page = render(name, extra);
        let expected = page.as_str().to_owned();
        let res = rahti::apply_root_layout(layout, page.__route("page").into_response()).await;
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        let doc = std::str::from_utf8(&bytes).unwrap();
        let payload = doc
            .split_once(" pp-app>")
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        let data: serde_json::Value = serde_json::from_str(payload).unwrap();
        assert_eq!(data["components"]["page"]["template"], expected);
        assert_eq!(
            data["components"]["page"]["imports"]["x-toggle"].is_string(),
            child
        );
        assert_eq!(doc.contains("x-toggle"), child);
    }
}
