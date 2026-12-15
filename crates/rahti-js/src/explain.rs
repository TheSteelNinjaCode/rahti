//! What each `RAHTI_…` code means.
//!
//! A refusal has room for one case: the name that was wrong and the form to
//! write. This is the rest — what the rule is, a wrong form beside the right
//! one, and the section of the convention documents that teaches it — kept
//! here once so the compiler's message, `cargo rahti explain` and the MCP
//! `explain` tool say the same thing.
//!
//! Every refusal carries its code as `rahti[CODE]: …` and ends with the
//! command that prints its entry. [`coded`] is where both are written, so a
//! refusal cannot leave without them.

/// One code's entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub code: &'static str,
    /// What the rule is, in a sentence or two.
    pub meaning: &'static str,
    /// Code that is refused.
    pub wrong: &'static str,
    /// The same thing, written the way it is accepted.
    pub right: &'static str,
    /// The convention document that teaches it: `pulsepoint.md`.
    pub document: &'static str,
    /// The heading of the section in that document.
    pub section: &'static str,
}

/// The code a refusal with none of its own is given, by what refused it.
pub mod default {
    /// `html!`: markup that does not parse.
    pub const MARKUP: &str = "RAHTI_MARKUP";
    /// `#[component]` on something that is not a component.
    pub const COMPONENT: &str = "RAHTI_COMPONENT_FORM";
    /// `#[rpc]` on something that is not an rpc.
    pub const RPC: &str = "RAHTI_RPC_FORM";
    /// `#[job]` on something that is not a job.
    pub const JOB: &str = "RAHTI_JOB_FORM";
    /// `#[socket]` on something that is not a socket.
    pub const SOCKET: &str = "RAHTI_SOCKET_FORM";
}

/// The codes `cargo rahti check` reports itself, where no compiler refusal
/// carries them.
pub mod check {
    /// A script function, or a block of markup with its handlers, written
    /// in more than one place.
    pub const DUPLICATE_CLIENT_CODE: &str = "RAHTI_DUPLICATE_CLIENT_CODE";
}

/// The command that prints a code's entry, as a refusal's last line.
pub fn run_line(code: &str) -> String {
    format!("run: cargo rahti explain {code}")
}

/// The `RAHTI_…` code a message carries: `rahti[CODE]: …` at its start, or
/// `cargo rahti explain CODE` anywhere in it.
pub fn code_of(text: &str) -> Option<&str> {
    let code = |rest: &'_ str| -> Option<usize> {
        let end = rest
            .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
            .unwrap_or(rest.len());
        (end > "RAHTI_".len() && rest.starts_with("RAHTI_")).then_some(end)
    };
    for marker in ["rahti[", "cargo rahti explain "] {
        if let Some(at) = text.find(marker) {
            let rest = &text[at + marker.len()..];
            if let Some(end) = code(rest) {
                return Some(&rest[..end]);
            }
        }
    }
    None
}

/// A refusal as it leaves: `rahti[CODE]: …`, ending with the command that
/// explains the code. A message that names no code is given `default`.
pub fn coded(message: &str, default: &str) -> String {
    let (code, mut out) = match code_of(message) {
        Some(code) => (code.to_string(), message.to_string()),
        None => {
            let body = message.strip_prefix("rahti: ").unwrap_or(message);
            (default.to_string(), format!("rahti[{default}]: {body}"))
        }
    };
    let line = run_line(&code);
    if !out.contains(&line) {
        out.push_str("\n  ");
        out.push_str(&line);
    }
    out
}

/// The entry for a code, however it is cased.
pub fn entry(code: &str) -> Option<&'static Entry> {
    let code = code.trim().to_ascii_uppercase();
    let code = if code.starts_with("RAHTI_") {
        code
    } else {
        format!("RAHTI_{code}")
    };
    ENTRIES.iter().find(|entry| entry.code == code)
}

/// An entry as text for a terminal.
pub fn describe(entry: &Entry) -> String {
    let block = |text: &str| -> String {
        text.lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>()
    };
    // The meaning is one paragraph, wrapped for a terminal.
    let mut meaning = String::new();
    let mut width = 0;
    for word in entry.meaning.split_whitespace() {
        let length = word.chars().count();
        if width > 0 && width + 1 + length > 76 {
            meaning.push('\n');
            width = 0;
        } else if width > 0 {
            meaning.push(' ');
            width += 1;
        }
        meaning.push_str(word);
        width += length;
    }
    format!(
        "{}\n\n{}\n\nWrong:\n\n{}\nRight:\n\n{}\nRead \"{}\" in docs/conventions/{}\n  cargo rahti docs {} --in {}\n",
        entry.code,
        meaning,
        block(entry.wrong),
        block(entry.right),
        entry.section,
        entry.document,
        entry.section.replace('`', ""),
        entry.document.trim_end_matches(".md"),
    )
}

const PP: &str = "pulsepoint.md";
const RENDER: &str = "rendering-and-components.md";
const RPC: &str = "rpc-and-uploads.md";

/// Every code, in the order `cargo rahti explain` lists them.
pub const ENTRIES: &[Entry] = &[
    // ---------------------------------------------------------- markup
    Entry {
        code: "RAHTI_MARKUP",
        meaning: "The template is not well-formed markup: a tag that is never closed, a \
                  closing tag with no opening one, an attribute with no value. `html!` reads \
                  HTML written as Rust tokens: text is a quoted string, a literal attribute \
                  is quoted, a client binding is `{…}` and a server value is `{pp.props.…}`.",
        wrong: "html! {\n    <section class=card>\n        <p>Hello\n    </section>\n}",
        right: "html! {\n    <section class=\"card\">\n        <p>\"Hello\"</p>\n    </section>\n}",
        document: RENDER,
        section: "Templates",
    },
    Entry {
        code: "RAHTI_ONE_ROOT",
        meaning: "A block renders one parent element. Several siblings, text beside the \
                  root, or an empty `html!` have no single element for the block's script \
                  and state to belong to. Wrap them, or write a `<>…</>` fragment.",
        wrong: "html! {\n    <h1>\"Title\"</h1>\n    <p>\"Body\"</p>\n}",
        right: "html! {\n    <section>\n        <h1>\"Title\"</h1>\n        <p>\"Body\"</p>\n    </section>\n}",
        document: RENDER,
        section: "Roots, Raw-Text Elements, and Attributes",
    },
    Entry {
        code: "RAHTI_DOCUMENT_ROOT",
        meaning: "A root layout writes its document element literally: a doctype, then \
                  `<html>`. A component cannot stand where `<html>` goes; components go \
                  inside it.",
        wrong: "html! {\n    <!DOCTYPE html>\n    <Document>{pp.props.children}</Document>\n}",
        right: "html! {\n    <!DOCTYPE html>\n    <html lang=\"en\">\n        <body>{pp.props.children}</body>\n    </html>\n}",
        document: RENDER,
        section: "Roots, Raw-Text Elements, and Attributes",
    },
    Entry {
        code: "RAHTI_FRAGMENT",
        meaning: "`<>…</>` is a block's root, for a block that renders several siblings, or \
                  the children between a component's tags. Inside an element siblings need \
                  no wrapper, so a fragment there is refused. A literal less-than sign in \
                  text is `&lt;`.",
        wrong: "html! {\n    <ul>\n        <>\n            <li>\"One\"</li>\n            <li>\"Two\"</li>\n        </>\n    </ul>\n}",
        right: "html! {\n    <ul>\n        <li>\"One\"</li>\n        <li>\"Two\"</li>\n    </ul>\n}",
        document: RENDER,
        section: "Fragments",
    },
    Entry {
        code: "RAHTI_TEMPLATE_STRING",
        meaning: "A template is markup written as tokens, not a string of HTML. Only the \
                  body of a `<script>` or `<style>` is a string.",
        wrong: "html! { r#\"<section class=\"page\">Hello</section>\"# }",
        right: "html! {\n    <section class=\"page\">\"Hello\"</section>\n}",
        document: RENDER,
        section: "Templates",
    },
    Entry {
        code: "RAHTI_SCRIPT_BODY",
        meaning: "The body of a `<script>` or `<style>` is one raw string with two `#`s. It \
                  reaches the browser exactly as written, so quotes, `\"#fff\"`, template \
                  literals and comments need no escaping. A body written as tokens, or with \
                  fewer `#`s, is refused.",
        wrong: "<script>\n    const [open, setOpen] = pp.state(false);\n</script>",
        right: "<script>r##\"\n    const [open, setOpen] = pp.state(false);\n\"##</script>",
        document: RENDER,
        section: "Scripts",
    },
    Entry {
        code: "RAHTI_SECOND_SCRIPT",
        meaning: "A block has one scope and carries one `<script>`. Merge two scripts into \
                  one, or move the second with the markup it serves into a `#[component]` \
                  of its own.",
        wrong: "<section>\n    <script>r##\"const [a, setA] = pp.state(0);\"##</script>\n    <script>r##\"const [b, setB] = pp.state(0);\"##</script>\n</section>",
        right: "<section>\n    <script>r##\"\n        const [a, setA] = pp.state(0);\n        const [b, setB] = pp.state(0);\n    \"##</script>\n</section>",
        document: RENDER,
        section: "One Script, Inside Its Block",
    },
    Entry {
        code: "RAHTI_DUPLICATE_CLIENT_CODE",
        meaning: "Client code is written once. `cargo rahti check` reports two things written \
                  the same in more than one place. A script function: its parameters and body \
                  match, whatever each copy is called, with a body of 32 characters or more \
                  written twice, or a shorter one of two statements written three times. A \
                  body is wiring, and never long, when every statement is one call of a \
                  bare-named function (`setOpen(false)`, not `window.format.money(…)` or \
                  `input.current.focus()`) whose arguments are names, dotted paths, numbers \
                  or plain strings; a call inside the call, as in \
                  `setSorts(window.tables.next(sorts, key))`, or an operator, as in \
                  `setCount(count + 1)`, computes, and is compared. A block of markup: an \
                  element that holds a handler and three client `{…}` expressions in all, \
                  written twice. Markup with its handlers, the state they change and the \
                  functions they call moves into a `#[component]`. A function that renders \
                  nothing — a formatter, a slice of a list — moves into a module under \
                  `public/js/` that publishes it on the window; see \"Shared Client \
                  Helpers\" in pulsepoint.md. The same one-line wrapper around such a helper \
                  in two scripts is still a copy: when both blocks are the same control, the \
                  element, its state and the wrapper become one `#[component]`; when they \
                  differ, drop the wrapper and write the call in the handler, \
                  `onclick={setSorts(window.tables.next(sorts, \"name\"))}`. Never rename or \
                  reshape a function to get past the check.",
        wrong: "// src/app/sales/page.rs and src/app/users/page.rs, each:
<script>r##\"
    function money(value) {
        return new Intl.NumberFormat(\"en-US\", { style: \"currency\", currency: \"USD\" }).format(value);
    }
\"##</script>",
        right: "// public/js/format.js, imported by public/js/app.js
// @ts-check
window.format = {
    /** @param {number} value */
    money(value) {
        return new Intl.NumberFormat(\"en-US\", { style: \"currency\", currency: \"USD\" }).format(value);
    },
};

// each page
<td>{window.format.money(row.total)}</td>",
        document: RENDER,
        section: "Write It Once",
    },
    Entry {
        code: "RAHTI_SLOT",
        meaning: "Every component takes its children as an explicit `children: Html` \
                  parameter, placed with `{pp.props.children}`. A client component's is sent to the \
                  browser as a `<slot>`, which `html!` writes; an authored `<slot>` is \
                  refused.",
        wrong: "#[component]\npub fn Card() -> Html {\n    html! { <section class=\"card\"><slot /></section> }\n}",
        right: "#[component]\npub fn Card(children: Html) -> Html {\n    html! { <section class=\"card\">{pp.props.children}</section> }\n}",
        document: RENDER,
        section: "Children",
    },
    Entry {
        code: "RAHTI_SERVER_VALUE_IN_CLIENT",
        meaning: "A client component's markup is sent once and rendered in the browser, \
                  and what differs per tag arrives as a prop: `{pp.props.param}` reads a \
                  parameter or a `let` of the function's body, each handed on the tag. A \
                  data `<script>` holding a Rust value, and a spread of server \
                  attributes, cannot be handed that way: take the value as a parameter \
                  and read it as `pp.props.name`.",
        wrong: "#[component]\npub fn Badge(label: &str) -> Html {\n    html! {\n        <span>\n            <script type=\"application/json\">{pp.props.label}</script>\n        </span>\n    }\n}",
        right: "#[component]\npub fn Badge(label: &str) -> Html {\n    html! {\n        <span>\n            {pp.props.label}\n            <script>r##\"const text = pp.props.label;\"##</script>\n        </span>\n    }\n}",
        document: RENDER,
        section: "Server and Client Components",
    },
    Entry {
        code: "RAHTI_SCRIPT_IN_SERVER_MARKUP",
        meaning: "A `<script>` belongs to a file: a route file's template, or a client \
                  component. Markup that renders wherever it is placed, a component with \
                  no client code or a helper's `html!`, has no scope of its own to hold one.",
        wrong: "fn counter() -> Html {\n    html! {\n        <div>\n            <script>r##\"const [n] = pp.state(0);\"##</script>\n        </div>\n    }\n}",
        right: "#[component]\npub fn Counter() -> Html {\n    html! {\n        <div>\n            <script>r##\"const [n] = pp.state(0);\"##</script>\n        </div>\n    }\n}\n\n// where it goes:\n<Counter />",
        document: RENDER,
        section: "Server and Client Components",
    },
    Entry {
        code: "RAHTI_RUST_IN_BINDING",
        meaning: "`{…}` holds JavaScript, and reads a Rust value as `pp.props.name`, sent to \
                  the browser as data. A Rust call, a macro, a `::` path, a borrow or a `?` \
                  cannot run there: the browser has the value, never the code. Work it out \
                  in a `let` above the template and read the `let`.",
        wrong: "<h1>{t(\"title\")}</h1>\n<p>{format!(\"{} items\", rows.len())}</p>",
        right: "let title = t(\"title\");\nlet count = format!(\"{} items\", rows.len());\nhtml! {\n    <h1>{pp.props.title}</h1>\n    <p>{pp.props.count}</p>\n}",
        document: PP,
        section: "Server Values and Client Code",
    },
    Entry {
        code: "RAHTI_PROPS_LENGTH",
        meaning: "`{pp.props.rows.length}` alone in a route file or server markup is a Rust \
                  value, the field `rows.length`, which a `Vec`, a slice or a string does not \
                  have. Count it in Rust above the template and read the count by its name.",
        wrong: "<p>{pp.props.rows.length}\" rows\"</p>",
        right: "let count = rows.len();\n<p>{pp.props.count}\" rows\"</p>",
        document: PP,
        section: "Server Values and Client Code",
    },
    Entry {
        code: "RAHTI_RUST_READ_PLACE",
        meaning: "A Rust value read inside JavaScript (`{pp.props.rows.length > 0}`, \
                  `{pp.props.label + count}`) reaches the browser through the template's \
                  `<script>`. A template with no script is given one at the end of its root \
                  element; a root that is a component tag has no place for it.",
        wrong: "<Shell>\n    <p>{pp.props.rows.length + \" rows\"}</p>\n</Shell>",
        right: "<main>\n    <Shell>\n        <p>{pp.props.rows.length + \" rows\"}</p>\n    </Shell>\n</main>",
        document: PP,
        section: "Server Values and Client Code",
    },
    Entry {
        code: "RAHTI_ROUTE_PROPS_WHOLE",
        meaning: "A route file's `pp.props` holds the Rust values its code names, each sent \
                  once, cut down to the fields read. Code that reads the whole `pp.props` \
                  names none of them, so it is refused: read each value by its name.",
        wrong: "<script>r##\"\n    const { rows, title } = pp.props;\n\"##</script>",
        right: "<script>r##\"\n    const rows = pp.props.rows;\n    const title = pp.props.title;\n\"##</script>",
        document: PP,
        section: "Server Values and Client Code",
    },
    Entry {
        code: "RAHTI_DATA_SCRIPT",
        meaning: "A data `<script>`, one whose `type` is not JavaScript, holds text written \
                  as `r##\"…\"##`, or exactly one Rust value, `{pp.props.data}`, which the \
                  server writes as JSON. It takes no JavaScript binding: a value worked out \
                  from an expression is bound above the template with a `let`.",
        wrong: "<script type=\"application/ld+json\">{JSON.stringify(data)}</script>",
        right: "let data = serde_json::json!({ \"@type\": \"Article\" });\nhtml! {\n    <main>\n        <script type=\"application/ld+json\">{pp.props.data}</script>\n    </main>\n}",
        document: PP,
        section: "Server Values and Client Code",
    },
    Entry {
        code: "RAHTI_SCRIPT_PLACE",
        meaning: "A file has one `<script>`, inside its root. Children written between a \
                  component's tags and a loop's rows read the script of the file that \
                  writes them, so a `<script>` among them is refused. Markup that needs a \
                  scope of its own is a client component.",
        wrong: "<Shell>\n    <p>{count}</p>\n    <script>r##\"const [count] = pp.state(0);\"##</script>\n</Shell>",
        right: "<main>\n    <Shell>\n        <p>{count}</p>\n    </Shell>\n    <script>r##\"const [count] = pp.state(0);\"##</script>\n</main>",
        document: RENDER,
        section: "One Script, Inside Its Block",
    },
    Entry {
        code: "RAHTI_SCRIPT_ATTRIBUTES",
        meaning: "A `<script>` in a template is the file's own, written bare, or a data \
                  block whose `type` the browser never runs. Code the browser loads, a \
                  module or a `src`, is imported by `public/js/app.js`; the root layout's \
                  `<head>` is served as written and loads the entry module there.",
        wrong: "<script src=\"/js/chart.js\"></script>",
        right: "<script type=\"application/json\">r##\"{\"rows\": 3}\"##</script>",
        document: PP,
        section: "Role in Rahti",
    },
    Entry {
        code: "RAHTI_HANDLER_ON_COMPONENT",
        meaning: "Everything on a component's tag is a prop, so a native handler there \
                  handles nothing. A component tells its writer through a callback: a \
                  `rahti::client::Callback<T>` parameter, `T` being what it is called with, \
                  written by its Rust name on the tag and called as `pp.props.onName?.(…)` in \
                  the component's script.",
        wrong: "<Picker onclick={choose()} />",
        right: "<Picker on_pick={(value) => choose(value)} />\n\n// Picker:\npub fn Picker(on_pick: Callback<u32>) -> Html\n// its script:\npp.props.onPick?.(value);",
        document: PP,
        section: "Callback props",
    },
    Entry {
        code: "RAHTI_CLIENT_CODE_ON_SERVER_COMPONENT",
        meaning: "A server component renders on the server and has no scope of its own, so \
                  its tag takes no `{…}`, `{...object}`, `key` or `pp-ref`: the compiler reports the tag \
                  as failing `rahti::client::TakesClientCode`. Write the code in the markup it \
                  places, which reads its writer's scope, or give the component a `<script>`.",
        wrong: "<Card title={count + \" items\"} />",
        right: "let heading = format!(\"{} items\", rows.len());\n<Card title={pp.props.heading} />",
        document: RENDER,
        section: "Server and Client Components",
    },
    Entry {
        code: "RAHTI_MOVED_TAG",
        meaning: "The browser's parser moves a custom element out of a `<select>`, an \
                  `<optgroup>` and a `<colgroup>`, and a `loading.rs` runs nothing, so a \
                  component placed there must render on the server: a client component \
                  fails `rahti::client::RendersOnServer`. Write the options or columns \
                  themselves.",
        wrong: "<select>\n    <Choice value=\"a\" />\n</select>",
        right: "<select>\n    <template pp-for=\"choice in choices\">\n        <option key={choice.id} value={choice.id}>{choice.label}</option>\n    </template>\n</select>",
        document: PP,
        section: "Lists",
    },
    Entry {
        code: "RAHTI_DYNAMIC_IS",
        meaning: "`<x-dynamic>` renders the client component its `is` prop names, so it \
                  takes one.",
        wrong: "<x-dynamic />",
        right: "<x-dynamic is={tab === \"list\" ? \"x-list\" : \"x-grid\"} />",
        document: RENDER,
        section: "Server and Client Components",
    },
    Entry {
        code: "RAHTI_TAG_TWO_COMPONENTS",
        meaning: "A client component's tag is its function's name, `Row` is `<x-row>`, and \
                  the browser defines one element per tag. Two client components of one \
                  name that reach the same page, from a layout and its page or through a \
                  component either writes, would both render as the first. Said in \
                  development, in `.rahti/dev.log`, when such a page is served.",
        wrong: "// src/components/row.rs\n#[component]\npub fn Row(label: &str) -> Html { … }\n\n// src/components/admin/row.rs, written on the same page\n#[component]\npub fn Row(label: &str) -> Html { … }",
        right: "// src/components/admin/row.rs\n#[component]\npub fn AdminRow(label: &str) -> Html { … }   // `<x-admin-row>`",
        document: RENDER,
        section: "Server and Client Components",
    },
    Entry {
        code: "RAHTI_DOTTED_TAG",
        meaning: "The only tag with a `.` in its name is a context provider, \
                  `<Theme.Provider>`, written with its case. Every component, server or \
                  client, is written by its PascalCase function name.",
        wrong: "<Theme.Value value={theme}>…</Theme.Value>",
        right: "<Theme.Provider value={theme}>…</Theme.Provider>",
        document: PP,
        section: "Context",
    },
    Entry {
        code: "RAHTI_CLIENT_TEMPLATES",
        meaning: "A client component is one template, sent to the browser once and \
                  rendered there. A function that returns one `html!` or another by a \
                  Rust condition has no one template to send: the browser chooses, with \
                  `hidden={…}` or a `<template pp-for>`.",
        wrong: "if open { html! { <div>…</div> } } else { html! { <p>…</p> } }",
        right: "html! { <div><p hidden={!open}>…</p></div> }",
        document: PP,
        section: "Server and Client Components",
    },
    Entry {
        code: "RAHTI_CLIENT_COMPONENT_NAME",
        meaning: "A component is written by its function's name, `<DialogContent />`, server \
                  or client alike; `<x-dialog-content>` is the tag `html!` writes for a \
                  client one, and is not authored. A client component's name is ASCII \
                  words, so that tag names it back.",
        wrong: "<x-dialog-content open={shown} />\n\npub fn Größe() -> Html",
        right: "<DialogContent open={shown} />\n\npub fn Size() -> Html",
        document: RENDER,
        section: "Components",
    },
    Entry {
        code: "RAHTI_CLIENT_PROP_TYPE",
        meaning: "A client component's parameters are its props, sent to the browser on its \
                  tag: each is a type that serializes (`&str`, a number, a `bool`, a slice, \
                  an `Option`, a `Serialize` struct), a `rahti::client::Prop<T>` or a \
                  `rahti::client::Callback<T>`. Markup is `children: Html`, placed with \
                  `{pp.props.children}`. A set of attributes, `Attrs`, is a server \
                  component's: a client component takes the writer's JavaScript object as \
                  a `Prop` of a map and spreads it.",
        wrong: "pub fn Badge(icon: Html) -> Html\npub fn Chip(attrs: Attrs) -> Html",
        right: "pub fn Badge(label: &str, children: Html) -> Html\n\
                pub fn Chip(rest: Prop<BTreeMap<String, serde_json::Value>>) -> Html\n\n\
                // in Chip:\n\
                <span {...pp.props.rest}>\"…\"</span>",
        document: RENDER,
        section: "Server and Client Components",
    },
    Entry {
        code: "RAHTI_LOADING_CODE",
        meaning: "A `loading.rs` is shown as written while its page is on its way: HTML \
                  and styles, and nothing to run. A binding, a handler, a `<script>` or a \
                  client component's tag is refused there.",
        wrong: "pub fn loading() -> Html {\n    html! { <p>{message}</p> }\n}",
        right: "pub fn loading() -> Html {\n    html! { <p class=\"loading\">\"Loading…\"</p> }\n}",
        document: "routing.md",
        section: "Loading Regions",
    },
    Entry {
        code: "RAHTI_SPREAD_SYNTAX",
        meaning: "An element takes one spread, written where an attribute name goes: \
                  `{...pp.props.attrs}` spreads a set of attributes worked out in Rust, \
                  and `{...object}` a JavaScript object from the block's script. Braces \
                  where a name goes are a spread, so they hold three dots.",
        wrong: "<div {object}></div>\n<div {...pp.props.attrs} {...object}></div>",
        right: "<div {...object}></div>\n<div {...pp.props.attrs}></div>",
        document: RENDER,
        section: "Spreading Attributes",
    },
    Entry {
        code: "RAHTI_MACRO_VARIABLE",
        meaning: "A `macro_rules!` variable that stands for one value substitutes inside a                   `{…}` binding, as it does in the rest of the markup. A repetition                   `$(…)*` inside a binding does not, and neither does a binding with a                   comment in it: `html!` cannot place what the macro substituted. Pass the                   whole binding, braces included, as one `tt` variable. Nothing is                   substituted inside a string: a `<script>` body, quoted text, a quoted                   attribute value.",
        wrong: "macro_rules! total {
    ($($n:literal),*) => { html! { <p title={sum($($n),*)}></p> } };
}
total!(1, 2)",
        right: "macro_rules! total {
    ($title:tt) => { html! { <p title=$title></p> } };
}
total!({sum(1, 2)})",
        document: RENDER,
        section: "Templates",
    },
    Entry {
        code: "RAHTI_SPREAD_ON_COMPONENT",
        meaning: "A component's props are Rust parameters, and a set of attributes computed \
                  in Rust, `{...pp.props.attrs}`, cannot say which of them it fills, so it \
                  goes on no component's tag. Give the component an `attrs: Attrs` prop, \
                  pass it by name, and spread it inside onto the element it renders. A \
                  JavaScript object, `{...rest}`, does spread on a client component's tag: \
                  every key is a prop it may leave out.",
        wrong: "<Card {...pp.props.attrs} />",
        right: "#[component]\n\
                fn Card(attrs: Attrs, children: Html) -> Html {\n    \
                html! { <section {...pp.props.attrs}>{pp.props.children}</section> }\n\
                }\n\
                <Card attrs={pp.props.attrs}>\"…\"</Card>",
        document: RENDER,
        section: "Spreading Attributes",
    },
    Entry {
        code: "RAHTI_COMPONENT_ATTRIBUTE",
        meaning: "A prop on a component's tag is named as Rust names the parameter it fills, \
                  or as the browser reads a `{…}` prop: `aria_label={label}` is read as \
                  `pp.props.ariaLabel`. An HTML spelling such as `data-id` is refused; pass \
                  a set of attributes through an `attrs` prop.",
        wrong: "<Card data-id=\"7\" />\n<Card aria-label={label} />",
        right: "let attrs = Attrs::new().set(\"data-id\", \"7\");\n<Card attrs={pp.props.attrs} />\n<Card aria_label={label} />",
        document: RENDER,
        section: "Spreading Attributes",
    },
    Entry {
        code: "RAHTI_RAW_PROP_NAME",
        meaning: "A tag writes a prop's name bare, also when it is a Rust keyword. The raw \
                  identifier belongs only in the component's declaration and body.",
        wrong: "<Input r#type=\"number\" />",
        right: "<Input type=\"number\" />\n\n// the declaration keeps it:\npub fn Input(r#type: &str) -> Html { … }",
        document: RENDER,
        section: "Components",
    },
    Entry {
        code: "RAHTI_UNBRACED_LITERAL",
        meaning: "A component's tag writes values as TSX does: text quoted, everything else \
                  in braces. A braced number or `bool` fills a Rust parameter, `count: u32`, \
                  and a `Prop<u32>` alike, since the literal means the same in Rust and in \
                  JavaScript. A float parameter takes a float literal, `{1.0}`.",
        wrong: "<Pager count=3 wide=false offset=-1 />",
        right: "<Pager count={3} wide={false} offset={-1} />",
        document: RENDER,
        section: "Components",
    },
    // ------------------------------------------------------- not JSX
    Entry {
        code: "RAHTI_JSX_ATTRIBUTE",
        meaning: "Markup is HTML, not JSX. Attribute names are HTML's: `class`, `for`, and \
                  lowercase event names. On a component tag a callback is named as its \
                  parameter is, `on_row_pick={…}`, read as `pp.props.onRowPick`.",
        wrong: "<button className=\"primary\" onClick={save()}>\"Save\"</button>",
        right: "<button class=\"primary\" onclick={save()}>\"Save\"</button>",
        document: PP,
        section: "PulsePoint Is Not JSX",
    },
    Entry {
        code: "RAHTI_INNER_HTML",
        meaning: "There is no `dangerouslySetInnerHTML`, and a `{…}` binding is always \
                  escaped. Trusted markup is rendered on the server with `Html::from_raw`, \
                  which never carries request data.",
        wrong: "<div dangerouslySetInnerHTML={body}></div>",
        right: "let body = Html::from_raw(trusted_markup);\n<div>{pp.props.body}</div>",
        document: RENDER,
        section: "Escaping and Trusted Markup",
    },
    Entry {
        code: "RAHTI_UNKNOWN_DIRECTIVE",
        meaning: "PulsePoint's directive list is closed, and it has no `pp-if`, `pp-show`, \
                  `pp-else`, `pp-model`, `pp-bind`, `pp-class`, `pp-text`, `pp-html`, `pp-on` \
                  or `pp-key`. A condition is \
                  `hidden={…}`, a field is `value={…}` with `oninput`, a class is \
                  `class={…}`, a style is `style={…}`, and an object is spread as \
                  `{...object}`.",
        wrong: "<p pp-if=\"open\">\"Details\"</p>\n<input pp-model=\"name\" />",
        right: "<p hidden={!open}>\"Details\"</p>\n<input value={name} oninput={setName(event.currentTarget.value)} />",
        document: PP,
        section: "Complete Directive and API Surface",
    },
    Entry {
        code: "RAHTI_RUNTIME_ATTRIBUTE",
        meaning: "A template writes two `pp-` attributes, `pp-for` on a `<template>` and \
                  `pp-ref`; every other `pp-` name, and any name holding `__pp_`, is the \
                  runtime's.",
        wrong: "<div pp-owner=\"card\"></div>",
        right: "<div pp-ref={card}></div>",
        document: PP,
        section: "Runtime-managed — never author",
    },
    Entry {
        code: "RAHTI_BOUND_SELECTED",
        meaning: "`selected` on an `<option>` is HTML's default selection, which the \
                  select's value replaces as soon as it is set. Bind the value on the \
                  `<select>`.",
        wrong: "<option value=\"a\" selected={choice === \"a\"}>\"A\"</option>",
        right: "<select value={choice}>\n    <option value=\"a\">\"A\"</option>\n</select>",
        document: PP,
        section: "Form Controls",
    },
    Entry {
        code: "RAHTI_UNKNOWN_HOOK",
        meaning: "A script's `pp` holds ten hooks (`state`, `memo`, `effect`, \
                  `layoutEffect`, `ref`, `imperativeHandle`, `context`, `errorBoundary`, \
                  `id`, `props`) and four utilities (`createContext`, `redirect`, `rpc`, \
                  `socket`). A web API is used directly. A callback is a plain function, \
                  reducer-style updates are `pp.state` with a function, and a modal or a \
                  menu is a native `<dialog>` or popover; the refusal says what `pp` \
                  offers for a React hook's work.",
        wrong: "pp.fetch(\"/data\");\nconst save = pp.callback(() => send(), []);",
        right: "fetch(\"/data\");\nfunction save() {\n    send();\n}",
        document: "pulsepoint-hooks.md",
        section: "Hooks",
    },
    Entry {
        code: "RAHTI_OWNED_ATTRIBUTE",
        meaning: "`pp-on…` attributes are written by `html!`, which compiles each handler \
                  and registers it. Write the native event attribute as a binding and \
                  leave the metadata to the compiler.",
        wrong: "<button pp-onclick=\"save()\">\"Save\"</button>",
        right: "<button onclick={save()}>\"Save\"</button>",
        document: PP,
        section: "Runtime-managed — never author",
    },
    Entry {
        code: "RAHTI_FOR_OFF_TEMPLATE",
        meaning: "A list is a `<template pp-for=\"item in items\">` around the repeated \
                  element, which carries a `key`. `pp-for` on the element itself is \
                  refused.",
        wrong: "<li pp-for=\"task in tasks\">{task.title}</li>",
        right: "<template pp-for=\"task in tasks\">\n    <li key={task.id}>{task.title}</li>\n</template>",
        document: PP,
        section: "Lists",
    },
    Entry {
        code: "RAHTI_MARKUP_IN_BINDING",
        meaning: "A `{…}` binding renders text, never elements. There is no \
                  `{cond && <p/>}` and no `.map()` that returns markup: show or hide an \
                  element with `hidden={…}` on the element, and repeat one with \
                  `<template pp-for>`.",
        wrong: "<div>{open && <p>\"Details\"</p>}</div>",
        right: "<div>\n    <p hidden={!open}>\"Details\"</p>\n</div>",
        document: PP,
        section: "Conditional Rendering",
    },
    Entry {
        code: "RAHTI_STYLE_OBJECT",
        meaning: "A `style` binding is CSS text, not an object.",
        wrong: "<div style={{ color: color }}></div>",
        right: "<div style={\"color: \" + color}></div>",
        document: PP,
        section: "Template syntax",
    },
    Entry {
        code: "RAHTI_QUOTED_HANDLER",
        meaning: "A handler is client code, and client code in a template is a `{…}` \
                  binding. A quoted value is text and is never run.",
        wrong: "<button onclick=\"save()\">\"Save\"</button>",
        right: "<button onclick={save()}>\"Save\"</button>",
        document: PP,
        section: "Events",
    },
    Entry {
        code: "RAHTI_BRACE_IN_TEXT",
        meaning: "A `{` inside quoted text or a quoted attribute value would be read by \
                  the browser runtime as client code, and only code written as a binding \
                  is compiled into the page. Write the binding outside the quotes, or a \
                  literal brace as `&#123;` and `&#125;`.",
        wrong: "<p>\"Hi {name}\"</p>\n<li class=\"row {state}\"></li>",
        right: "<p>\"Hi \"{name}</p>\n<li class={\"row \" + state}></li>",
        document: PP,
        section: "Server Values and Client Code",
    },
    // ------------------------------------------- server and client values
    Entry {
        code: "RAHTI_SERVER_VALUE_IN_TEXT",
        meaning: "`{pp.props.…}` inside a quoted attribute value is text, never interpolated. A \
                  Rust value is the whole value, unquoted, `title={pp.props.title}`; \
                  build text that mixes with literal words in a `let` above the \
                  template.",
        wrong: "<a title=\"Open {pp.props.name}\">\"Open\"</a>",
        right: "let title = format!(\"Open {name}\");\n<a title={pp.props.title}>\"Open\"</a>",
        document: RENDER,
        section: "Whether an Attribute Is Written",
    },
    Entry {
        code: "RAHTI_NOT_JAVASCRIPT",
        meaning: "A binding, handler or script is compiled into the page ahead of time, \
                  so it has to be JavaScript that parses. In markup a binding must also \
                  pass the Rust lexer: double-quoted strings, no template literals. Longer \
                  logic is a named function in the script.",
        wrong: "<p title={'Hello ' + name}>{rows.length > 0 ? rows.length : }</p>",
        right: "<p title={\"Hello \" + name}>{rows.length > 0 ? rows.length : \"\"}</p>",
        document: PP,
        section: "Template Literals",
    },
    Entry {
        code: "RAHTI_TOP_LEVEL_AWAIT",
        meaning: "A component script runs from top to bottom on every render and cannot \
                  wait, so `await` at its top level is refused. Put the call in an async \
                  function and call that from an effect.",
        wrong: "<script>r##\"\n    const [rows, setRows] = pp.state([]);\n    setRows(await pp.rpc(\"rows\", {}));\n\"##</script>",
        right: "<script>r##\"\n    const [rows, setRows] = pp.state(pp.props.rows);\n\n    async function load() {\n        setRows(await pp.rpc(\"rows\", {}));\n    }\n    pp.effect(() => { load(); }, []);\n\"##</script>",
        document: PP,
        section: "Authoring Model",
    },
    Entry {
        code: "RAHTI_UNKNOWN_NAME",
        meaning: "Client code reads a name nothing gives it. A file's markup, the children \
                  it writes between a component's tags included, reads what the file's \
                  `<script>` declares at the top level, the rows of an enclosing `pp-for`, \
                  `pp`, a handler's `event`, and \
                  the window. A Rust value is read as `pp.props.name`, and a `pp.props` name \
                  a route file binds nowhere in Rust is refused as the misspelling it is. A \
                  global another script published is read as `window.name`.",
        wrong: "<p>{total}</p>\n<script>r##\"\n    const [count, setCount] = pp.state(0);\n\"##</script>",
        right: "<p>{total}</p>\n<script>r##\"\n    const [count, setCount] = pp.state(0);\n    const total = count * 2;\n\"##</script>",
        document: PP,
        section: "Names a Block Can Read",
    },
    // --------------------------------------------------------------- props
    Entry {
        code: "RAHTI_PROP_CALLED",
        meaning: "A `{…}` prop on a client component's tag is a call that can never give a \
                  function: a setter of the file's `pp.state`, or, in a callback \
                  (`on_…`), a function of the script that returns no value. A prop is \
                  evaluated as the tag renders, so the call runs then, once. Pass the \
                  function, or an arrow that calls it later.",
        wrong: "<Dialog on_close={setOpen(false)} />",
        right: "<Dialog on_close={() => setOpen(false)} />",
        document: PP,
        section: "A callback prop is a function",
    },
    Entry {
        code: "RAHTI_CALLBACK_AS_VALUE",
        meaning: "A client component writes a `Callback<T>` parameter alone in its markup, \
                  in text or as an attribute no event names. A callback is a function the \
                  component calls, and a function is no text or attribute a page can show. \
                  Call it from a handler with what the writer is told, and show a value \
                  where one is shown.",
        wrong: "#[component]\nfn Pick(on_pick: Callback<u32>) -> Html {\n    html! { <p>{pp.props.onPick}</p> }\n}",
        right: "#[component]\nfn Pick(on_pick: Callback<u32>) -> Html {\n    html! { <button onclick={pp.props.onPick(1)}>\"Pick\"</button> }\n}",
        document: PP,
        section: "A callback prop is a function",
    },
    Entry {
        code: "RAHTI_UNRENDERABLE",
        meaning: "The template holds markup the browser runtime cannot render, so the whole \
                  block would stay unrendered and only the browser console would say why. \
                  Four shapes: a `<frame>` (write an `<iframe>`); a `<template pp-for>` \
                  carrying another attribute (put it on the element the loop repeats); a \
                  binding inside a `<template>` that is no loop (an inert template is never \
                  read); and text beside the elements of a provider at the top of a loop \
                  row (put the text in an element).",
        wrong: "<ul>\n    <template pp-for=\"row in rows\" class=\"row\">\n        <li key={row.id}>{row.name}</li>\n    </template>\n</ul>",
        right: "<ul>\n    <template pp-for=\"row in rows\">\n        <li key={row.id} class=\"row\">{row.name}</li>\n    </template>\n</ul>",
        document: PP,
        section: "Markup the Renderer Cannot Write",
    },
    Entry {
        code: "RAHTI_PROP_MISSING",
        meaning: "A component's tag leaves out a prop its signature requires: a `Prop<T>` or \
                  a `Callback<T>` that is not in an `Option`. Pass it on the tag, or declare \
                  it `Option<…>` when a tag may leave it out.",
        wrong: "<Counted on_input={setWord} />\n\n// Counted:\nfn Counted(value: Prop<String>, on_input: Callback<String>) -> Html",
        right: "<Counted value={word} on_input={setWord} />",
        document: PP,
        section: "Typed props",
    },
    Entry {
        code: "RAHTI_PROP_UNDECLARED",
        meaning: "A client component reads `pp.props.name`, and none of its parameters \
                  declares that prop. Every prop a component reads is a parameter, so its \
                  tag is checked against the signature: a `Prop<T>` for a value the writer \
                  works out in the browser, a `Callback<T>` for a function the component \
                  calls, an `Option` around either when a tag may leave it out, or a Rust \
                  type for a value the server knows.",
        wrong: "#[component]\nfn Counted(on_input: Callback<String>) -> Html {\n    html! { <input value={pp.props.value} /> }\n}",
        right: "#[component]\nfn Counted(value: Prop<String>, on_input: Callback<String>) -> Html {\n    html! { <input value={pp.props.value} /> }\n}",
        document: PP,
        section: "Typed props",
    },
    Entry {
        code: "RAHTI_PROPS_TYPEDEF",
        meaning: "A client component's script declares a JSDoc type named `Props`. A \
                  component's props are its parameters, and `pp.props` is typed from its \
                  signature, so every tag is checked by rustc and the script check alike. \
                  Declare each prop as a parameter and delete the `@typedef`.",
        wrong: "#[component]\nfn Picker(on_update: Callback<String>) -> Html\n// its script:\n/** @typedef {{ value: string, onlineNow?: boolean }} Props */",
        right: "#[component]\nfn Picker(\n    value: Prop<String>,\n    online_now: Option<Prop<bool>>,\n    on_update: Callback<String>,\n) -> Html",
        document: PP,
        section: "Typed props",
    },
    Entry {
        code: "RAHTI_BINDING_ON_SERVER_COMPONENT",
        meaning: "A server component declares a `Prop<T>` or a `Callback<T>`, which the \
                  browser fills, and nothing in the browser reads it: a server component \
                  has no `<script>` and reads no `pp.props`. Read the prop as \
                  `pp.props.name`, which makes it a client component, or take a value the \
                  server knows.",
        wrong: "#[component]\npub fn Badge(label: Prop<String>) -> Html {\n    html! { <span>\"…\"</span> }\n}",
        right: "#[component]\npub fn Badge(label: &str) -> Html {\n    html! { <span>{pp.props.label}</span> }\n}",
        document: RENDER,
        section: "Server and Client Components",
    },
    // ----------------------------------------------------------------- rpc
    Entry {
        code: "RAHTI_RPC_NAME_LITERAL",
        meaning: "`pp.rpc` names its `#[rpc]` with a string literal, because the call is \
                  checked at compile time against that function. A call that chooses \
                  between rpcs is one literal call per branch.",
        wrong: "await pp.rpc(editing ? \"update\" : \"create\", { title });",
        right: "await (editing ? pp.rpc(\"update\", { title }) : pp.rpc(\"create\", { title }));",
        document: RPC,
        section: "Compile-Time Call Checking",
    },
    Entry {
        code: "RAHTI_RPC_NAME_MISSING",
        meaning: "`pp.rpc()` was called with no name. The first argument is the rpc \
                  function's name as a string literal, the second its arguments.",
        wrong: "await pp.rpc();",
        right: "await pp.rpc(\"save\", { title });",
        document: RPC,
        section: "Compile-Time Call Checking",
    },
    Entry {
        code: "RAHTI_RPC_UNKNOWN",
        meaning: "The name given to `pp.rpc` cannot be a Rust function's name, so it \
                  names no `#[rpc]`. An rpc is called by its function's name, not by a URL \
                  or a dotted path.",
        wrong: "await pp.rpc(\"/api/save-contact\", { name });",
        right: "await pp.rpc(\"save_contact\", { name });",
        document: RPC,
        section: "Compile-Time Call Checking",
    },
    Entry {
        code: "RAHTI_RPC_OTHER_FILE",
        meaning: "A template calls only the `#[rpc]`s declared in its own file. A page's \
                  rpc answers on that page's URL, and a component's rpc is checked where it \
                  is declared. Move the call beside the rpc and pass what it needs as \
                  props, or declare the rpc in this file.",
        wrong: "// src/app/board/page.rs\nawait pp.rpc(\"move_card\", { id });   // declared in src/app/cards/page.rs",
        right: "// src/app/board/page.rs\nawait pp.rpc(\"move_card\", { id });\n\n#[rpc]\npub async fn move_card(id: i64) -> rahti::Result<()> { … }",
        document: RPC,
        section: "RPC Placement and Dispatch",
    },
    Entry {
        code: "RAHTI_RPC_UNKNOWN_ARGUMENT",
        meaning: "A `pp.rpc` call passes a key the `#[rpc]` has no parameter for. Payload \
                  keys are the function's parameter names.",
        wrong: "await pp.rpc(\"rename\", { id, nmae });\n\n#[rpc]\npub async fn rename(id: i64, name: String) -> rahti::Result<()> { … }",
        right: "await pp.rpc(\"rename\", { id, name });",
        document: RPC,
        section: "Compile-Time Call Checking",
    },
    Entry {
        code: "RAHTI_RPC_MISSING_ARGUMENT",
        meaning: "A `pp.rpc` call leaves out a parameter the `#[rpc]` requires. Every \
                  parameter that is not an `Option` has to be in the payload.",
        wrong: "await pp.rpc(\"rename\", { id });\n\n#[rpc]\npub async fn rename(id: i64, name: String) -> rahti::Result<()> { … }",
        right: "await pp.rpc(\"rename\", { id, name });",
        document: RPC,
        section: "Compile-Time Call Checking",
    },
    Entry {
        code: "RAHTI_RPC_ARGUMENT_TYPE",
        meaning: "A `pp.rpc` call passes a literal whose type the parameter cannot be \
                  read from: a string where the `#[rpc]` takes a number, and the like.",
        wrong: "await pp.rpc(\"set_done\", { id: \"7\", done: true });\n\n#[rpc]\npub async fn set_done(id: i64, done: bool) -> rahti::Result<()> { … }",
        right: "await pp.rpc(\"set_done\", { id: 7, done: true });",
        document: RPC,
        section: "Compile-Time Call Checking",
    },
    Entry {
        code: "RAHTI_RPC_CALL",
        meaning: "A `pp.rpc` call does not match the `#[rpc]` it names: a key the \
                  function has no parameter for, a parameter left out, or a literal of the \
                  wrong type. Read the rpc's `payload` in `.rahti/manifest.json` and write \
                  the call's keys from it.",
        wrong: "await pp.rpc(\"rename\", { ident: 7 });",
        right: "await pp.rpc(\"rename\", { id: 7, name });",
        document: RPC,
        section: "Compile-Time Call Checking",
    },
    Entry {
        code: "RAHTI_RPC_RESPONSE_FIELD",
        meaning: "A field is read off an awaited `pp.rpc` result that the rpc's response \
                  does not have. The shape is the JSON Serde writes, not the Rust \
                  spelling: read the rpc's `response` in `.rahti/manifest.json`. \
                  `result.cancelled`, the marker of a cancelled call, is never \
                  refused.",
        wrong: "const saved = await pp.rpc(\"save_contact\", { name });\nsetId(saved.contact_id);   // the response has `id`",
        right: "const saved = await pp.rpc(\"save_contact\", { name });\nsetId(saved.id);",
        document: RPC,
        section: "Response Reads",
    },
    Entry {
        code: "RAHTI_STATE_FIELD",
        meaning: "A state that only ever holds one rpc's response, or the server value it \
                  starts from, is that shape, and a field it does not have is refused in \
                  the script, in bindings and in `pp-for` rows. To keep other fields in \
                  the state, give it a value built in the script.",
        wrong: "const [rows, setRows] = pp.state(pp.props.rows);\n…\n<li key={row.id}>{row.nmae}</li>",
        right: "<li key={row.id}>{row.name}</li>",
        document: RPC,
        section: "State Reads",
    },
    Entry {
        code: "RAHTI_SERVER_VALUE_FIELD",
        meaning: "A field is read off a Rust value, `const rows = pp.props.rows`, that \
                  its Rust struct does not have. The fields are the JSON Serde writes. \
                  Add the field to the struct, or read one it has.",
        wrong: "const user = pp.props.user;   // struct User { id, name }\nconsole.log(user.email);",
        right: "#[derive(serde::Serialize)]\npub struct User { pub id: i64, pub name: String, pub email: String }",
        document: RPC,
        section: "Server Value Reads",
    },
    Entry {
        code: "RAHTI_PRIVATE_SERVER_VALUE",
        meaning: "A warning, not a refusal: fields are read off a server value whose \
                  struct is private to its file, so the reads are not checked. The checks \
                  are generated beside the routes, where a private struct cannot be named.",
        wrong: "#[derive(serde::Serialize)]\nstruct Row { id: i64 }",
        right: "#[derive(serde::Serialize)]\npub struct Row { pub id: i64 }",
        document: RPC,
        section: "Server Value Reads",
    },
    // ------------------------------------------------------------- shapes
    Entry {
        code: "RAHTI_COMPONENT_FORM",
        meaning: "`#[component]` goes on a free PascalCase function that returns `Html` \
                  and ends with the markup it renders. Props are its named parameters; it \
                  takes no `self` and no attribute arguments.",
        wrong: "#[component]\nfn card(title: &str) {\n    println!(\"{title}\");\n}",
        right: "#[component]\npub fn Card(title: &str, children: Html) -> Html {\n    html! {\n        <section class=\"card\">\n            <h2>{pp.props.title}</h2>\n            {pp.props.children}\n        </section>\n    }\n}",
        document: RENDER,
        section: "Components",
    },
    Entry {
        code: "RAHTI_RPC_FORM",
        meaning: "`#[rpc]` goes on a free, non-generic `async` function. Each parameter \
                  has a plain name and an owned type built from the request; it returns a \
                  value to send back; `#[rpc(auth)]` is its only argument; one \
                  `RpcUpload`, when it has one, comes last.",
        wrong: "#[rpc]\npub async fn rename(id: i64, name: &str) {\n    …\n}",
        right: "#[rpc]\npub async fn rename(id: i64, name: String) -> rahti::Result<()> {\n    …\n    Ok(())\n}",
        document: RPC,
        section: "Rust Signature",
    },
    Entry {
        code: "RAHTI_JOB_FORM",
        meaning: "`#[job]` goes on a free, non-generic `async` function in `src/jobs.rs` \
                  or under `src/jobs/`. Its arguments are plain-named owned values that \
                  are stored with the job; it returns nothing or a `Result<(), E>`; its \
                  options are `name`, `attempts`, `timeout_secs` and the retry settings.",
        wrong: "#[job]\npub fn send_receipt(order: &Order) -> Receipt { … }",
        right: "#[job(attempts = 3)]\npub async fn send_receipt(order_id: i64) -> rahti::Result<()> {\n    …\n    Ok(())\n}",
        document: "background-jobs.md",
        section: "Write a Job",
    },
    Entry {
        code: "RAHTI_SOCKET_FORM",
        meaning: "`#[socket]` goes on a free, non-generic `async` function that returns \
                  nothing. Its arguments are plain-named owned values read from the \
                  connection's first frame, and its one `socket: Socket` parameter comes \
                  last. `#[socket(auth)]` is its only argument.",
        wrong: "#[socket]\npub async fn chat(socket: Socket, room: &str) -> String { … }",
        right: "#[socket]\npub async fn chat(room: String, mut socket: Socket) {\n    …\n}",
        document: "websockets.md",
        section: "The Rust Signature",
    },
    // ------------------------------------------------------------- traits
    Entry {
        code: "RAHTI_RENDER",
        meaning: "`{pp.props.value}` alone in markup renders a value as escaped text, so \
                  the value has to be something Rahti can render: a string, a number, a \
                  `bool`, `Html`, an `Option` of those. Turn anything else into a string \
                  first, or render a list with `Html::concat` in a `let` above the \
                  template.",
        wrong: "<p>{pp.props.user}</p>          // struct User",
        right: "<p>{pp.props.user.name}</p>\n\nlet items = Html::concat(rows.iter().map(|row| html! { <li>{pp.props.row.name}</li> }));\n<ul>{pp.props.items}</ul>",
        document: RENDER,
        section: "What `{pp.props.…}` Accepts",
    },
    Entry {
        code: "RAHTI_RENDER_JS",
        meaning: "`pp.props.value` in a route file's `<script>` stands where a \
                  JavaScript value does, so it is sent as JSON: any value whose type \
                  implements `serde::Serialize`, written as it is. A struct of the \
                  application derives `Serialize`.",
        wrong: "const rows = pp.props.rows;      // Vec<Row>, and Row derives nothing",
        right: "const rows = pp.props.rows;\n\n#[derive(serde::Serialize)]\npub struct Row { pub id: i64, pub name: String }",
        document: RENDER,
        section: "What `{pp.props.…}` Accepts",
    },
    Entry {
        code: "RAHTI_SPREAD",
        meaning: "`{...pp.props.value}` spreads a set of attributes onto an element, so the value \
                  is an `Attrs`, or pairs of names and values. A single attribute is written by name.",
        wrong: "<div {...pp.props.className}></div>     // a String",
        right: "<div class={pp.props.className}></div>\n<div {...pp.props.attrs}></div>          // attrs: Attrs",
        document: RENDER,
        section: "Spreading Attributes",
    },
    Entry {
        code: "RAHTI_RPC_PARAM",
        meaning: "An `#[rpc]` parameter is built from the request's JSON, so its type is \
                  owned and deserializable: `String`, numbers, `bool`, `Option`, `Vec`, or \
                  a struct that derives `Deserialize`.",
        wrong: "#[rpc]\npub async fn save(input: ContactInput) -> rahti::Result<()> { … }\n\npub struct ContactInput { pub name: String }",
        right: "#[derive(serde::Deserialize)]\npub struct ContactInput { pub name: String }",
        document: RPC,
        section: "Rust Signature",
    },
    Entry {
        code: "RAHTI_RPC_RETURN",
        meaning: "What an `#[rpc]` returns is sent to the browser as JSON, so its type \
                  derives `Serialize`. Return `rahti::Result<T>` to fail with a status.",
        wrong: "#[rpc]\npub async fn load() -> rahti::Result<Row> { … }\n\npub struct Row { pub id: i64 }",
        right: "#[derive(serde::Serialize)]\npub struct Row { pub id: i64 }",
        document: RPC,
        section: "Rust Signature",
    },
    Entry {
        code: "RAHTI_PAGE_FORM",
        meaning: "The generated router awaits `page` and serves what it returns, so it is \
                  `pub async fn page`, each parameter is an extractor, and it returns \
                  `Html`, `Page<Html>` or a `rahti::Result` of either. The fix is in the \
                  page's file, never in `src/routes.rs`.",
        wrong: "pub async fn page(id: i32) -> Html { … }          // `id` is not an extractor\nfn page() -> Html { … }                            // private, and not async",
        right: "pub async fn page(Path(id): Path<i32>) -> Html { … }",
        document: "routing.md",
        section: "When a Required Function Does Not Fit",
    },
    Entry {
        code: "RAHTI_ROUTE_FORM",
        meaning: "A `route.rs` method is `pub async fn get`, `post`, `put`, `patch` or \
                  `delete`. Each parameter is an extractor, the one that reads the body \
                  last, and it returns a response.",
        wrong: "pub async fn post(input: Input) -> Row { … }",
        right: "pub async fn post(Json(input): Json<Input>) -> rahti::Result<Json<Row>> { … }",
        document: "routing.md",
        section: "When a Required Function Does Not Fit",
    },
    Entry {
        code: "RAHTI_CONVENTION_FUNCTION",
        meaning: "A convention file declares the one function the generated router calls \
                  for it, `pub`: `layout`, `error` and `loading` are called, and \
                  `not_found` is awaited.",
        wrong: "pub async fn layout(children: Html) -> Html { … }   // called, not awaited\nfn error(error: ErrorInfo) -> Html { … }             // private",
        right: "pub fn layout(children: Html) -> Html { … }\npub fn error(error: ErrorInfo) -> Html { … }\npub fn loading() -> Html { … }\npub async fn not_found() -> Html { … }",
        document: "routing.md",
        section: "When a Required Function Does Not Fit",
    },
    Entry {
        code: "RAHTI_JOB_ARGUMENT",
        meaning: "A job's arguments are stored until a worker runs it, so each type both \
                  serializes and deserializes. Pass ids, not whole records, and never a \
                  secret.",
        wrong: "#[job]\npub async fn send_receipt(order: Order) -> rahti::Result<()> { … }   // Order derives nothing",
        right: "#[job]\npub async fn send_receipt(order_id: i64) -> rahti::Result<()> { … }",
        document: "background-jobs.md",
        section: "Write a Job",
    },
    Entry {
        code: "RAHTI_JOB_RETURN",
        meaning: "A job has nobody to hand a value to. It returns nothing, or a \
                  `Result<(), E>` whose error decides whether it is retried.",
        wrong: "#[job]\npub async fn count_rows() -> rahti::Result<u64> { … }",
        right: "#[job]\npub async fn count_rows() -> rahti::Result<()> {\n    …\n    Ok(())\n}",
        document: "background-jobs.md",
        section: "Write a Job",
    },
    Entry {
        code: "RAHTI_SOCKET_ARGUMENT",
        meaning: "A `#[socket]` argument is read from the connection's first frame, so \
                  its type is owned and deserializable.",
        wrong: "#[socket]\npub async fn chat(room: Room, socket: Socket) { … }   // Room derives nothing",
        right: "#[socket]\npub async fn chat(room: String, socket: Socket) { … }",
        document: "websockets.md",
        section: "The Rust Signature",
    },
];

#[cfg(test)]
#[path = "tests/explain.rs"]
mod tests;
