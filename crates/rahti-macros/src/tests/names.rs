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

/// What `html!` says about `src`: nothing, or the refusal.
fn checked(src: &str) -> Result<(), String> {
    let tokens = TokenStream::from_str(src).expect("test source does not tokenize");
    let parsed = match parse(tokens) {
        Ok(parsed) => parsed,
        Err(err) => panic!("expected `{src}` to parse, got:\n{}", err.msg),
    };
    check(&[parsed.client_code, parsed.nested_code].concat()).map_err(|error| error.msg)
}

/// The names the markup of `src` reads from a scope the template does not
/// write, which go with it to the block that places it.
fn carried(src: &str) -> Vec<String> {
    let tokens = TokenStream::from_str(src).expect("test source does not tokenize");
    let parsed = match parse(tokens) {
        Ok(parsed) => parsed,
        Err(err) => panic!("expected `{src}` to parse, got:\n{}", err.msg),
    };
    unscoped(&[parsed.client_code, parsed.nested_code].concat())
        .into_iter()
        .map(|unknown| unknown.name)
        .collect()
}

/// What a value placed in the block of `src` can read there.
fn scope(src: &str) -> Option<Vec<String>> {
    let tokens = TokenStream::from_str(src).expect("test source does not tokenize");
    let parsed = match parse(tokens) {
        Ok(parsed) => parsed,
        Err(err) => panic!("expected `{src}` to parse, got:\n{}", err.msg),
    };
    placing_scope(&parsed.client_code, &parsed.loops, parsed.own_scope)
}

/// The refusal of `src`, which has to carry `code` and name `name`.
fn refusal(src: &str, code: &str, name: &str) {
    let message = match checked(src) {
        Ok(()) => panic!("expected `{src}` to be refused"),
        Err(message) => message,
    };
    assert!(message.contains(&format!("rahti[{code}]")), "{message}");
    assert!(message.contains(&format!("reads `{name}`")), "{message}");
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
        <input oninput={setOpen(event.target.value !== "" && e && el && currentTarget)} />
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

#[test]
fn a_block_without_one_script_of_its_own_has_no_names_to_check() {
    // No script: the block renders in the scope of the block that places
    // it, so none of its names is unknown. Reading one is `unscoped`.
    assert!(unknown_in("<p hidden={!open}>{label}</p>").is_empty());
    // Two scripts in one block never get here: `html!` refuses the second
    // (`RAHTI_SECOND_SCRIPT`, see the parse tests).
    // Fragment-rooted children read the component they are passed to.
    assert!(
        unknown_in(
            "<div><Card><><p>{theirs}</p><p>{alsoTheirs}</p></></Card>
                <script>r##\"const mine = 1;\"##</script>
             </div>"
        )
        .is_empty()
    );
    // Element-rooted children read this block.
    assert_eq!(
        unknown_in(
            "<div><Card><p>{mine + theirs}</p></Card>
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

/// Children between component tags that carry a `<script>` are a block of
/// their own. Each block's markup is checked against its own script.
#[test]
fn scripted_children_and_the_block_around_them_are_each_checked() {
    let src = "<div>
            <p>{mine}{theirs}</p>
            <Card>
                <section>
                    <b>{inner}{mine}</b>
                    <script>r##\"const inner = 1;\"##</script>
                </section>
            </Card>
            <script>r##\"const mine = 1;\"##</script>
        </div>";
    assert_eq!(unknown_in(src), ["binding theirs", "binding mine"]);

    // Two of them, and children without a script between: each reads its own.
    let src = "<div>
            <Card><section><b>{a}</b><script>r##\"const a = 1;\"##</script></section></Card>
            <Card><p>{mine}</p></Card>
            <Card><section><b>{b}{a}</b><script>r##\"const b = 1;\"##</script></section></Card>
            <script>r##\"const mine = 1;\"##</script>
        </div>";
    assert_eq!(unknown_in(src), ["binding a"]);
}

/// A script-less component that binds below its root is given a scope of its
/// own, which declares nothing: only `pp`, loop rows and the window are names
/// there. Anything else would render nothing.
#[test]
fn a_script_less_component_declares_nothing() {
    let component = |markup: &str| unknown_in(&format!("@component \"Badge\" {markup}"));
    assert_eq!(component("<span><b>{title}</b></span>"), ["binding title"]);
    assert_eq!(
        component(
            "<span><button onclick={pick(event)}>\"Go\"</button><b>{pp.props.label}</b></span>"
        ),
        ["handler pick"]
    );
    // What such a component can read.
    assert!(component("<span><b>{pp.props.label}</b></span>").is_empty());
    assert!(
        component(
            "<ul><template pp-for=\"item in pp.props.items\"><li key={item.id}>{item.name}</li></template></ul>"
        )
        .is_empty()
    );
    assert!(component("<span><b>{Math.round(pp.props.value)}</b></span>").is_empty());
    // A spread below the root may carry the caller's bindings, so the block
    // keeps the caller's scope and is not this template's to check.
    assert!(component("<span><b @{..bindings}>{title}</b></span>").is_empty());
    // An empty script written out is the same scope.
    assert_eq!(
        unknown_in("<span><b>{title}</b><script></script></span>"),
        ["binding title"]
    );
    // A template with no script and no scope of its own declares nothing
    // and is given nothing: its names are another block's.
    assert!(unknown_in("<main><b>{title}</b></main>").is_empty());
}

const TICK: &str = r###"<script>r##"
    const [tick, setTick] = pp.state(0);
    const rows = [{ id: 1, name: "a" }];
    function bump() { setTick(tick + 1); }
"##</script>"###;

/// A template with no script, which is not a component's markup and is not
/// written inline in another, renders in the scope of whichever block places
/// it. It compiles, and the names it reads go with its markup to that block.
#[test]
fn a_script_less_template_built_on_its_own_carries_the_names_it_reads() {
    for (src, names) in [
        // The field tests' shape: `let shaped = html! { … };`.
        (
            r#"<p class="shape">"element child, page tick "{tick}</p>"#,
            vec!["tick"],
        ),
        (r#"<button onclick={save()}>"Save"</button>"#, vec!["save"]),
        // A prop is read where the tag is rendered.
        (
            r#"<section><Button onclick={save()}>"Save"</Button></section>"#,
            vec!["save"],
        ),
        (
            r#"<section><Input value={query} /></section>"#,
            vec!["query"],
        ),
        // A root attribute, and the collection of a loop.
        (r#"<circle cx={points[0].x}></circle>"#, vec!["points"]),
        (
            r#"<template pp-for="row in rows"><li key={row.id}>{row.name}</li></template>"#,
            vec!["rows"],
        ),
        // A window member named like state is the block's, as everywhere.
        (r#"<p hidden={!open}>"More"</p>"#, vec!["open"]),
        // Every name, in the order written.
        (
            r#"<p title={label}>{tick + step}</p>"#,
            vec!["label", "tick", "step"],
        ),
        // Written inline in a template whose own block is not known, the
        // names are that template's to carry.
        (
            r#"<section>@{html! { <b>{tick}</b> }}</section>"#,
            vec!["tick"],
        ),
    ] {
        assert_eq!(checked(src), Ok(()), "{src}");
        assert_eq!(carried(src), names, "{src}");
    }
}

/// What is the same in every scope is no block's name, and neither is what
/// a template does not leave to the block that places it.
#[test]
fn a_script_less_template_carries_no_name_every_scope_has() {
    for src in [
        r#"<p>"Hello"</p>"#,
        r#"<p>{pp.props.label}</p>"#,
        r#"<button onclick={history.back()}>"Back"</button>"#,
        r#"<form onsubmit={event.preventDefault()}><input oninput={el.blur()} /></form>"#,
        r#"<p title={document.title}>{Math.round(window.devicePixelRatio)}{typeof gtag}</p>"#,
        r#"<p class={twMerge("p-2", pp.props.class)}></p>"#,
        r#"<ul><template pp-for="(item, index) in pp.props.items"><li key={item.id}>{index + item.name}</li></template></ul>"#,
        // Children written between a component's tags are shipped to the
        // block that wrote them, or are the component's to read.
        r#"<Card><b>{count}</b></Card>"#,
        r#"<section><Card><b>{count}</b><i onclick={save()}></i></Card></section>"#,
        r#"<div><Card><><p>{theirs}</p></></Card></div>"#,
        // A block with a script reads that script.
        r####"<div><b>{own}</b><script>r##"const own = 1;"##</script></div>"####,
        r####"<div><Card><p>{own}<script>r##"const own = 1;"##</script></p></Card></div>"####,
    ] {
        assert_eq!(checked(src), Ok(()), "{src}");
        assert_eq!(carried(src), Vec::<String>::new(), "{src}");
    }
}

/// A block with a scope answers for the values it places with the names
/// its script declares and the rows of its loops; a block with none leaves
/// them to the block that places it.
#[test]
fn a_block_with_a_scope_names_what_a_placed_value_can_read() {
    let names = |names: &[&str]| Some(names.iter().map(|name| name.to_string()).collect());
    assert_eq!(
        scope(&format!("<main>@{{body}}{TICK}</main>")),
        names(&["bump", "rows", "setTick", "tick"])
    );
    assert_eq!(
        scope(&format!(
            r#"<main><template pp-for="(row, index) in rows"><li key={{row.id}}>@{{cell}}</li></template>{TICK}</main>"#
        )),
        names(&["bump", "index", "row", "rows", "setTick", "tick"])
    );
    // An empty script, and a script-less component `html!` gave a scope,
    // declare nothing.
    assert_eq!(scope("<main>@{body}<script></script></main>"), names(&[]));
    assert_eq!(
        scope(r#"@component "Badge" <span><b>{pp.props.label}</b>@{children}</span>"#),
        names(&[])
    );
    // No scope of its own: the values go on with the markup.
    assert_eq!(scope("<section>@{children}</section>"), None);
    assert_eq!(
        scope(r#"@component "Card" <section>@{children}</section>"#),
        None
    );
    // Rows that are not known leave the scope uncertain.
    assert_eq!(
        scope(&format!(
            r#"<main><template pp-for="row of rows"><li>@{{cell}}</li></template>{TICK}</main>"#
        )),
        None
    );
}

/// A template written inside a server value of a block's own markup renders
/// in that block: its bindings and handlers are that block's, and are read
/// against its script like the markup around them.
#[test]
fn a_template_written_inline_reads_the_block_it_is_written_in() {
    let page = |markup: &str| format!("<main>{markup}{TICK}</main>");
    for markup in [
        r#"@{if admin { html! { <button onclick={bump()}>{tick}</button> } } else { Html::empty() }}"#,
        // Rows built in Rust, one template each.
        r#"<ul>@{Html::concat(items.iter().map(|item| html! { <li><button onclick={bump()}>@{item}</button></li> }))}</ul>"#,
        // Inside a loop of the block, the row is a name too.
        r#"<template pp-for="row in rows"><li key={row.id}>@{html! { <b>{row.name + tick}</b> }}</li></template>"#,
        // A template inside a template inside the block.
        r#"@{html! { <section>@{html! { <b>{tick}</b> }}</section> }}"#,
        // One with a script is a block of its own, and reads its own names.
        r####"@{html! { <div><b>{own}</b><script>r##"const own = 1;"##</script></div> }}"####,
    ] {
        if let Err(message) = checked(&page(markup)) {
            panic!("expected `{markup}` to compile, got:\n{message}");
        }
    }
    // A name the block's script does not declare is unknown there.
    refusal(
        &page(
            r#"@{if admin { html! { <button onclick={bmup()}>"+"</button> } } else { Html::empty() }}"#,
        ),
        "RAHTI_UNKNOWN_NAME",
        "bmup",
    );
    refusal(
        &page(r#"@{html! { <section>@{html! { <b>{tikc}</b> }}</section> }}"#),
        "RAHTI_UNKNOWN_NAME",
        "tikc",
    );
    // The row of a loop the value is not written in is no name.
    refusal(
        &page(r#"@{html! { <b>{row.name}</b> }}"#),
        "RAHTI_UNKNOWN_NAME",
        "row",
    );
    // In a script-less component given a scope of its own, nothing is
    // declared.
    refusal(
        r#"@component "Badge" <span><b>{pp.props.label}</b>@{html! { <i>{title}</i> }}</span>"#,
        "RAHTI_UNKNOWN_NAME",
        "title",
    );
}

/// Between a component's tags, and as a prop, a server value is handed to
/// that component, which places it in its own scope: a template written
/// there is not part of this block, and carries its own names there.
#[test]
fn a_template_handed_to_a_component_is_not_this_blocks() {
    for markup in [
        r#"<Frame>@{html! { <p>{tick}</p> }}</Frame>"#,
        r#"<Frame><div>@{html! { <p>{tick}</p> }}</div></Frame>"#,
        r#"<Frame body=@{html! { <p>{tick}</p> }} />"#,
    ] {
        let src = format!("<main>{markup}{TICK}</main>");
        let tokens = TokenStream::from_str(&src).expect("test source does not tokenize");
        let parsed = parse(tokens).ok().expect("the block parses");
        assert!(parsed.nested_code.is_empty(), "{markup}");
        assert_eq!(checked(&src), Ok(()), "{markup}");
    }
    // The template itself, as its own `html!` reads it.
    assert_eq!(carried("<p>{tick}</p>"), ["tick"]);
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
