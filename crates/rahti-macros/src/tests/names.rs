//! The names a block's code reads that nothing supplies.
//!
//! Each name that is reported is paired with the ordinary code that must not
//! be: a name is only a mistake when it is certain nothing gives it.

use super::*;
use crate::parse::parse;
use proc_macro2::TokenStream;
use std::str::FromStr;

const LOAD: &str = r#"
    const [domains, setDomains] = pp.state([]);
    const [open, setOpen] = pp.state(false);
    async function load() {
        setDomains(await pp.rpc("list_domains", {}));
    }
"#;

/// Each unknown name of `src`, as `place name`.
fn unknown_in(src: &str) -> Vec<String> {
    let tokens = TokenStream::from_str(src).expect("test source does not tokenize");
    let parsed = match parse(tokens) {
        Ok(parsed) => parsed,
        Err(err) => panic!("expected `{src}` to parse, got:\n{}", err.msg),
    };
    unknown(&parsed.client_code)
        .into_iter()
        .map(|unknown| format!("{} {}", unknown.place, unknown.name))
        .collect()
}

/// Each unknown name of a block with this markup and this script.
fn found(markup: &str, script: &str) -> Vec<String> {
    unknown_in(&format!(
        "<div>{markup}<script>r##\"{script}\"##</script></div>"
    ))
}

#[test]
fn a_name_the_script_does_not_declare_is_unknown() {
    assert_eq!(
        found(r#"<p hidden={domians.length === 0}>"None"</p>"#, LOAD),
        ["binding domians"]
    );
    assert_eq!(
        found(r#"<button onclick={laod()}>"Reload"</button>"#, LOAD),
        ["handler laod"]
    );
    assert_eq!(
        found(
            "",
            &format!("{LOAD}\nfunction clear() {{ setDomians([]); }}")
        ),
        ["script setDomians"]
    );
    assert_eq!(
        found(
            r#"<template pp-for="domain in domains"><li key={domain.id}>{domian.name}</li></template>"#,
            LOAD
        ),
        ["binding domian"]
    );
    // The collection a loop reads is a binding too.
    assert_eq!(
        found(
            r#"<template pp-for="domain in domians"><li key={domain.id}></li></template>"#,
            LOAD
        ),
        ["binding domians"]
    );
}

#[test]
fn what_the_block_supplies_is_known() {
    let markup = r#"
        <p hidden={domains.length === 0 || !open}>{pp.props.title}</p>
        <button onclick={setOpen(!open)}>"Toggle"</button>
        <button onclick={load()}>"Reload"</button>
        <input oninput={setOpen(event.target.value !== "" && event.currentTarget)} />
        <template pp-for="(domain, index) in domains.filter((domain) => domain.name)">
            <li key={domain.id} onclick={setOpen(index > 0)}>
                {index}
                <template pp-for="record in domain.records">
                    <span key={record.kind}>{record.value + domain.name}</span>
                </template>
            </li>
        </template>
    "#;
    assert!(found(markup, LOAD).is_empty());
}

#[test]
fn the_window_is_known() {
    let script = r#"
        const [width, setWidth] = pp.state(window.innerWidth);
        pp.effect(() => {
            const timer = setTimeout(() => setWidth(innerWidth), 100);
            const chart = typeof Chart === "undefined" ? null : new Chart(document.body);
            console.log(JSON.stringify(navigator.userAgent), Math.max(1, 2), chart);
            return () => clearTimeout(timer);
        }, []);
    "#;
    let markup = r#"<p class={twMerge("p-2", width > 600 ? "p-4" : "")}>{Math.round(width)}</p>"#;
    assert!(found(markup, script).is_empty());
    // A lower-case name no window has is not one.
    assert_eq!(found("", r#"gtag("event", "load");"#), ["script gtag"]);
    assert!(found("", r#"window.gtag("event", "load");"#).is_empty());
}

/// Only the Tailwind scaffold's `main.js` publishes `twMerge`, so under any
/// other engine the bare name is one nothing supplies.
#[test]
fn tw_merge_is_published_only_by_the_tailwind_engine() {
    let src = r###"<div><p class={twMerge("p-2", wide ? "p-4" : "")}>"x"</p><script>r##"const [wide] = pp.state(false);"##</script></div>"###;
    let tokens = TokenStream::from_str(src).expect("test source does not tokenize");
    let parsed = parse(tokens).ok().expect("the block parses");
    let names = |engine: Option<&str>| -> Vec<String> {
        unknown_under(&parsed.client_code, engine)
            .into_iter()
            .map(|unknown| format!("{} {}", unknown.place, unknown.name))
            .collect()
    };
    // A component library has no engine of its own to consult.
    assert!(names(None).is_empty());
    assert!(names(Some("tailwind")).is_empty());
    assert_eq!(names(Some("plain")), ["binding twMerge"]);
    assert_eq!(names(Some("none")), ["binding twMerge"]);

    // The window is still readable under every engine.
    let src = r###"<div><p class={window.twMerge("p-2")}>"x"</p><script>r##"const [wide] = pp.state(false);"##</script></div>"###;
    let tokens = TokenStream::from_str(src).expect("test source does not tokenize");
    let parsed = parse(tokens).ok().expect("the block parses");
    assert!(unknown_under(&parsed.client_code, Some("plain")).is_empty());
}

/// Children between a component's tags are written in this file and read
/// its scope, whatever their root.
#[test]
fn children_between_component_tags_read_this_files_scope() {
    assert_eq!(
        unknown_in(
            "<div><Card><p>{mine + theirs}</p></Card>
                <script>r##\"const mine = 1;\"##</script>
             </div>"
        ),
        ["binding theirs"]
    );
    assert_eq!(
        unknown_in(
            "<div><Card><p>{mine}</p><p>{theirs}</p></Card>
                <script>r##\"const mine = 1;\"##</script>
             </div>"
        ),
        ["binding theirs"]
    );
}

/// The window has members named like an application's own state. A binding
/// that reads one bare, with nothing declaring it, would read the window's —
/// `hidden={!open}` never hides, because `window.open` is a function.
#[test]
fn a_window_member_named_like_state_is_not_read_bare() {
    assert_eq!(
        found(r#"<p hidden={!open}>"x"</p>"#, "const ready = true;"),
        ["binding open"]
    );
    for name in [
        "close", "closed", "stop", "focus", "blur", "print", "scroll", "top", "parent", "self",
        "origin", "frames", "opener",
    ] {
        assert_eq!(
            found(
                &format!("<p hidden={{!{name}}}>\"x\"</p>"),
                "const ready = true;"
            ),
            [format!("binding {name}")],
        );
    }
    // Declared, it is the block's own; through the window, it is the window's.
    assert!(found(r#"<p hidden={!open}>"x"</p>"#, LOAD).is_empty());
    assert!(
        found(
            "",
            r#"window.open("/help"); window.print(); window.scrollTo(0, 0);"#
        )
        .is_empty()
    );
    // The names nobody uses for state stay bare.
    assert!(
        found(
            "",
            r#"const here = location.pathname; history.back(); scrollTo(0, 0); alert(here);"#
        )
        .is_empty()
    );
}

/// A handler's event is `event`. Another name for it, or for the element, is
/// a name nothing supplies, and the refusal gives what to write. A function
/// written as the handler names its own parameter, and a name the script
/// declares is the script's.
#[test]
fn a_handler_reads_its_event_as_event_only() {
    let markup = r#"<input oninput={setOpen(e && $event && target && currentTarget && el)} />"#;
    assert_eq!(
        found(markup, LOAD),
        [
            "handler e",
            "handler $event",
            "handler target",
            "handler currentTarget",
            "handler el"
        ]
    );
    for (name, written) in [
        ("e", "`event`"),
        ("$event", "`event`"),
        ("target", "`event.target`"),
        ("currentTarget", "`event.currentTarget`"),
        ("el", "`event.currentTarget`"),
    ] {
        let message = crate::authoring::unknown_name("handler", name, &[], "");
        assert!(message.contains("RAHTI_UNKNOWN_NAME"), "{message}");
        assert!(message.contains(&format!("write {written}.")), "{message}");
    }
    // In a binding the name is an ordinary one.
    let message = crate::authoring::unknown_name("binding", "target", &[], "");
    assert!(!message.contains("A handler's event"), "{message}");

    assert!(
        found(
            r#"<input oninput={(e) => setOpen(e.target.value !== "")} />"#,
            LOAD
        )
        .is_empty()
    );
    assert!(
        found(
            r#"<input oninput={setOpen(target === "panel")} />"#,
            "const [open, setOpen] = pp.state(false); const target = \"panel\";"
        )
        .is_empty()
    );
}

#[test]
fn the_refusal_names_the_nearest_known_name() {
    let known = [
        "domains".to_string(),
        "load".to_string(),
        "open".to_string(),
    ];
    let message = crate::authoring::unknown_name("binding", "domians", &known, "");
    assert!(message.contains("RAHTI_UNKNOWN_NAME"), "{message}");
    assert!(message.contains("Did you mean `domains`?"), "{message}");
    let message = crate::authoring::unknown_name("handler", "refresh", &known, "");
    assert!(!message.contains("Did you mean"), "{message}");
    assert!(message.contains("`domains`, `load`, `open`"), "{message}");
    // A long scope is cut short.
    let many: Vec<String> = (0..20).map(|index| format!("name{index:02}")).collect();
    let message = crate::authoring::unknown_name("binding", "refresh", &many, "");
    assert!(message.contains("`name11`, and 8 more"), "{message}");
}
