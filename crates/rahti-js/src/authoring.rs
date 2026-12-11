//! Authoring mistakes `html!` refuses at compile time, with the form to
//! write instead.
//!
//! PulsePoint markup is HTML with `{…}` bindings, and its script API mirrors
//! React. Code written from JSX habit compiles as HTML and then fails in the
//! browser without an error: `className` is an attribute nothing reads, and
//! `pp-if` is a directive that does not exist. The parser (`template.rs`) asks
//! these questions as it reads each attribute and binding, and reports the
//! refusal on the token that caused it.

const NOT_JSX: &str = "See \"PulsePoint Is Not JSX\" in docs/conventions/pulsepoint.md.";

/// The events an element fires, by the name an `on…` attribute is written
/// with after `on`: what a camelCase `onClick` on a component tag most likely
/// meant to handle, where `onMove` meant a callback prop.
const DOM_EVENTS: &[&str] = &[
    "abort",
    "animationend",
    "animationiteration",
    "animationstart",
    "auxclick",
    "beforeinput",
    "beforetoggle",
    "blur",
    "cancel",
    "change",
    "click",
    "close",
    "compositionend",
    "compositionstart",
    "compositionupdate",
    "contextmenu",
    "copy",
    "cut",
    "dblclick",
    "drag",
    "dragend",
    "dragenter",
    "dragleave",
    "dragover",
    "dragstart",
    "drop",
    "ended",
    "error",
    "focus",
    "focusin",
    "focusout",
    "gotpointercapture",
    "input",
    "invalid",
    "keydown",
    "keypress",
    "keyup",
    "load",
    "lostpointercapture",
    "mousedown",
    "mouseenter",
    "mouseleave",
    "mousemove",
    "mouseout",
    "mouseover",
    "mouseup",
    "paste",
    "pause",
    "play",
    "pointercancel",
    "pointerdown",
    "pointerenter",
    "pointerleave",
    "pointermove",
    "pointerout",
    "pointerover",
    "pointerup",
    "reset",
    "resize",
    "scroll",
    "scrollend",
    "select",
    "submit",
    "timeupdate",
    "toggle",
    "touchcancel",
    "touchend",
    "touchmove",
    "touchstart",
    "transitionend",
    "transitionstart",
    "volumechange",
    "wheel",
];

/// An attribute name on a native element that comes from JSX, or a
/// directive PulsePoint does not have.
pub fn attribute_mistake(tag: &str, name: &str) -> Option<String> {
    let normalized = name.to_ascii_lowercase();
    if let Some(event) = normalized.strip_prefix("pp-")
        && crate::template::is_native_event_name(event)
    {
        return Some(format!(
            "rahti[RAHTI_OWNED_ATTRIBUTE]: `{name}` is compiler-owned event metadata.\n  Write `{event}={{handler(event)}}`; html! emits the inert attribute and registers the handler."
        ));
    }
    let rename = |write: &str, why: &str| {
        Some(format!(
            "rahti[RAHTI_JSX_ATTRIBUTE]: `{name}` is JSX; this is HTML — write `{write}`.\n  {why} {NOT_JSX}"
        ))
    };
    match name {
        "className" => return rename("class", "HTML has no `className` attribute."),
        "htmlFor" => return rename("for", "HTML has no `htmlFor` attribute."),
        "defaultValue" => {
            return rename(
                "defaultvalue",
                "The lowercase attribute seeds an uncontrolled field once.",
            );
        }
        "defaultChecked" => {
            return rename(
                "defaultchecked",
                "The lowercase attribute seeds an uncontrolled checkbox once.",
            );
        }
        "dangerouslySetInnerHTML" => {
            return Some(format!(
                "rahti[RAHTI_INNER_HTML]: `dangerouslySetInnerHTML` does not exist.\n  Render trusted markup on the \
                 server with `@{{Html::from_raw(…)}}`; a `{{…}}` binding is always escaped. \
                 {NOT_JSX}"
            ));
        }
        _ => {}
    }
    if let Some(event) = name.strip_prefix("on")
        && event.starts_with(|c: char| c.is_ascii_uppercase())
    {
        let lowercase = name.to_ascii_lowercase();
        // On a component tag the name may be a callback prop, which is
        // kebab-case: `onRowPick` is `on-row-pick`. The headline names the
        // form that works: the native handler for a DOM event, the callback
        // prop for any other name.
        if tag.starts_with(|c: char| c.is_ascii_uppercase()) {
            let mut callback = String::from("on");
            for c in event.chars() {
                if c.is_ascii_uppercase() {
                    callback.push('-');
                }
                callback.push(c.to_ascii_lowercase());
            }
            if DOM_EVENTS.contains(&event.to_ascii_lowercase().as_str()) {
                return rename(
                    &lowercase,
                    &format!(
                        "Event attributes are the native lowercase DOM names, and `{lowercase}` \
                         handles the DOM event on `{tag}`'s root. A callback prop of `{tag}` is \
                         kebab-case instead: `{callback}={{…}}`, read as `pp.props.{name}`."
                    ),
                );
            }
            return rename(
                &format!("{callback}={{…}}"),
                &format!(
                    "A callback prop of `{tag}` is kebab-case on the tag and read as \
                     `pp.props.{name}`. `{lowercase}` is no DOM event: written that way it is \
                     a handler on the root that never fires, and no prop."
                ),
            );
        }
        return rename(
            &lowercase,
            "Event attributes are the native lowercase DOM names.",
        );
    }

    let directive = |instead: &str| {
        Some(format!(
            "rahti[RAHTI_UNKNOWN_DIRECTIVE]: `{name}` is not a PulsePoint directive — PulsePoint has no `pp-if`, \
             `pp-show`, `pp-else`, `pp-model`, `pp-bind`, `pp-class`, `pp-style`, `pp-spread`, \
             `pp-text`, `pp-html`, `pp-on`, `pp-key` or `pp-context`.\n  {instead} See \"Complete \
             Directive and API Surface\" in docs/conventions/pulsepoint.md."
        ))
    };
    match name {
        "pp-if" | "pp-show" | "pp-else" => return directive("Bind the element's `hidden={…}`."),
        "pp-model" | "pp-bind" => {
            return directive("Bind `value={state}` and update it from `oninput`.");
        }
        "pp-class" => return directive("Bind `class={…}`."),
        "pp-style" => {
            return directive(
                "Bind the `style` attribute itself, as CSS text: `style={\"color: \" + color}`.",
            );
        }
        "pp-spread" => {
            return directive(
                "Write the spread itself, where an attribute name goes: `<div {...object}>`.",
            );
        }
        "pp-text" => return directive("Write the `{…}` binding as the element's text."),
        "pp-html" => {
            return directive("Render trusted markup on the server with `@{Html::from_raw(…)}`.");
        }
        "pp-on" => return directive("Write the native `on…` attribute, such as `onclick={…}`."),
        "pp-key" => return directive("Write a plain `key={…}` on the repeated element."),
        "pp-context" => {
            return directive(
                "Provide a value with a lowercase `<token.provider value={…}>` tag and read it \
                 with `pp.context(token)`.",
            );
        }
        _ => {}
    }

    if name == "pp-for" && tag != "template" {
        return Some(format!(
            "rahti[RAHTI_FOR_OFF_TEMPLATE]: `pp-for` goes only on a `<template>`, not on `<{tag}>`.\n  Wrap the repeated \
             element: `<template pp-for=\"item in items\"><{tag} key={{item.id}}>…</{tag}></template>`."
        ));
    }
    None
}

const SERVER_VALUE_FIX: &str = "Hand the value to the script as data — `const name = \
     @{Json(&name)};` inside `<script>`, or `pp.state(@{Json(&name)})` — and write the \
     name in the binding: `onclick={pick(name)}`.";

/// `onclick=@{handler}` — a server value as a native handler. The runtime
/// runs an `on…` attribute as JavaScript, and HTML escaping is not
/// JavaScript escaping: the browser decodes `&#39;` back to `'` before the
/// handler runs, so a value that reaches one can close its string and execute.
pub fn server_value_as_handler(name: &str) -> String {
    format!(
        "rahti[RAHTI_SERVER_HANDLER]: `{name}=@{{…}}` makes a server value a JavaScript handler.\n  The browser \
         decodes the HTML escaping before the handler runs, so the value can end its string \
         and execute. Write the handler as a client binding, `{name}={{…}}`. \
         {SERVER_VALUE_FIX}"
    )
}

/// `<Input r#type="number">` — a prop written with Rust's raw spelling. A tag
/// writes a name as HTML does; `r#` is for the parameter's declaration.
pub fn raw_prop_name(component: &str, name: &str) -> String {
    format!(
        "rahti[RAHTI_RAW_PROP_NAME]: `r#{name}` on `<{component}>` is Rust's spelling, and a tag writes a prop as \
         HTML does.\n  Write `{name}=\"…\"`: it fills the parameter `{component}` declares as \
         `r#{name}`, and only that declaration needs the `r#`."
    )
}

/// `onclick="save()"` — a handler written as a string. A handler is client
/// code, and every piece of client code in a template is a `{…}` binding.
pub fn handler_as_text(name: &str) -> String {
    format!(
        "rahti[RAHTI_QUOTED_HANDLER]: `{name}` is a handler, and a handler is client code: write it as a binding, \
         `{name}={{save()}}`.\n  A quoted value is text. {NOT_JSX}"
    )
}

/// `title="Hi @{name}"` — `@{…}` inside a quoted value, where it is text.
pub fn server_value_in_text(name: &str) -> String {
    format!(
        "rahti[RAHTI_SERVER_VALUE_IN_TEXT]: `@{{…}}` inside the quoted value of `{name}` is text, never interpolated.\n  A \
         server value is the whole value, unquoted: `{name}=@{{expr}}` — build the text in \
         Rust (`@{{format!(…)}}`) when it mixes with literal text."
    )
}

/// The refusals a client `{…}` binding gets: markup inside it, a style
/// object, or a server value. `attr` is the attribute it is the value of, or
/// `None` for a binding in text. `source` is the binding with its braces.
pub fn binding_mistake(attr: Option<&str>, source: &str) -> Option<String> {
    let inner = source
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(source);
    let code = js_outside_strings(inner);
    if code.contains("</") || code.contains("/>") {
        return Some(format!(
            "rahti[RAHTI_MARKUP_IN_BINDING]: a `{{…}}` binding renders text, never elements, and this one contains \
             markup.\n  Show or hide an element with `hidden={{…}}` on the element itself, and \
             repeat one with `<template pp-for=\"item in items\">…</template>`. {NOT_JSX}"
        ));
    }
    if attr == Some("style") {
        let trimmed = inner.trim();
        if trimmed.starts_with('{') && trimmed.ends_with('}') {
            return Some(
                "rahti[RAHTI_STYLE_OBJECT]: `style` takes CSS text, not an object.\n  Bind a string: \
                 `style={\"color: \" + color}`."
                    .to_string(),
            );
        }
    }
    if code.contains("@{") || code.contains("@ {") {
        return Some(format!(
            "rahti[RAHTI_SERVER_VALUE_IN_BINDING]: `@{{…}}` inside a client `{{…}}` binding is not interpolated: the binding is \
             browser JavaScript, copied through as written.\n  {SERVER_VALUE_FIX}"
        ));
    }
    None
}

/// `js` with the contents of its string and template literals blanked, so a
/// check for markup does not trip on `"</not a tag>"`.
fn js_outside_strings(js: &str) -> String {
    let mut out = String::with_capacity(js.len());
    let mut chars = js.chars();
    while let Some(c) = chars.next() {
        if matches!(c, '"' | '\'' | '`') {
            out.push(c);
            while let Some(inner) = chars.next() {
                if inner == '\\' {
                    chars.next();
                } else if inner == c {
                    break;
                }
            }
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// A `{` or `}` inside quoted text or a quoted attribute value.
pub const RAW_BRACE: &str = "rahti[RAHTI_BRACE_IN_TEXT]: `{…}` inside quoted text holds a JavaScript expression — the \
     browser runtime would read it as client code, and only code written as a binding is \
     compiled into the page.\n  Write a binding outside the quotes, `\"Hi \"{name}` or \
     `class={\"row \" + state}`, or a literal brace as `&#123;` / `&#125;`.";

/// `pp.rpc(name, …)` — an rpc named by anything but a string literal. The
/// name is checked at compile time against the `#[rpc]` it calls, which only
/// a literal can be. `argument` is what was written.
pub fn rpc_name_not_literal(argument: &str) -> String {
    format!(
        "rahti[RAHTI_RPC_NAME_LITERAL]: `pp.rpc` names its `#[rpc]` with a string literal, and `{argument}` is not \
         one.\n  Write the function's name: `pp.rpc(\"save\", {{ … }})`. A call that chooses \
         between rpcs is one literal call per branch: \
         `editing ? pp.rpc(\"update\", {{ … }}) : pp.rpc(\"create\", {{ … }})`."
    )
}

/// `result.contact_id` when the rpc's response has no such field. `owner` is
/// the value read from, as the build names it, and `line` is where, for code
/// a span cannot point inside.
pub fn rpc_response_field(
    rpc: &str,
    owner: &str,
    field: &str,
    fields: &[String],
    line: &str,
) -> String {
    let has = if fields.is_empty() {
        "It has no fields".to_string()
    } else {
        let names: Vec<String> = fields.iter().map(|field| format!("`{field}`")).collect();
        format!("Its fields are {}", names.join(", "))
    };
    format!(
        "rahti[RAHTI_RPC_RESPONSE_FIELD]: `{rpc}` answers `{owner}`, which has no field \
         `{field}`{line}.\n  {has}. The shape is the JSON Serde writes, not the Rust \
         spelling: see this rpc's `response` in `.rahti/manifest.json`."
    )
}

/// `domain.nmae` when `domain` is a row of a state that only ever holds an
/// rpc's response, and the response has no such field. `owner` is the value
/// read from, as written, and `line` is where, for code a span cannot point
/// inside.
pub fn state_field(
    state: &str,
    rpc: &str,
    owner: &str,
    field: &str,
    fields: &[String],
    line: &str,
) -> String {
    let has = if fields.is_empty() {
        "It has no fields".to_string()
    } else {
        let names: Vec<String> = fields.iter().map(|field| format!("`{field}`")).collect();
        format!("Its fields are {}", names.join(", "))
    };
    format!(
        "rahti[RAHTI_STATE_FIELD]: `{owner}` has no field `{field}`{line}: the state `{state}` \
         only ever holds what `{rpc}` answers.\n  {has}. The shape is the JSON Serde writes, \
         not the Rust spelling: see that rpc's `response` in `.rahti/manifest.json`.\n  To \
         keep other fields in `{state}`, give it a value built in the script, as in \
         `rows.map((row) => ({{ ...row, open: false }}))`, and it is no longer checked."
    )
}

/// `<MigrationDialog curent={id}>`, when the component reads no prop of that
/// name and it is not an attribute its root element would use.
pub fn prop_not_read(component: &str, prop: &str, read: &[String]) -> String {
    let reads = if read.is_empty() {
        "It reads no props".to_string()
    } else {
        let names: Vec<String> = read.iter().map(|name| format!("`{name}`")).collect();
        format!("It reads {}", names.join(", "))
    };
    format!(
        "rahti[RAHTI_PROP_NOT_READ]: `<{component}>` is passed `{prop}={{…}}`, and \
         `{component}` never reads `pp.props.{prop}`.\n  {reads}. A `{{…}}` prop reaches the \
         component as an attribute of its root element, which its code reads as \
         `pp.props.name`.\n  Pass one of those names; or, to set an attribute the root \
         element itself uses, write an HTML attribute name or `data-{prop}`."
    )
}

/// `<Dialog on-close={setOpen(false)}>`: a prop whose whole value is a call
/// that can never give a function. `setter` says why: the callee is a state
/// setter, or a function of the script that returns no value.
pub fn prop_called(component: &str, prop: &str, call: &str, callee: &str, setter: bool) -> String {
    let why = if setter {
        format!(
            "`{callee}` is a state setter: the call changes state while the page renders, and gives nothing"
        )
    } else {
        format!("`{callee}` returns no value, so the component is given `undefined`")
    };
    format!(
        "rahti[RAHTI_PROP_CALLED]: `<{component}>` is passed `{prop}={{{call}}}`, which runs \
         `{call}` once, as the tag renders, and passes what it returns.\n  {why}.\n  A `{{…}}` \
         prop is a value; a callback is a function the component calls later. Pass one: \
         `{prop}={{() => {call}}}`."
    )
}

/// `<Picker value={chosen} />` when `Picker`'s `Props` also requires `update`.
pub fn prop_missing(component: &str, missing: &[&str]) -> String {
    // `onlineNow` is written `online-now` on a tag.
    let attribute = |prop: &str| {
        let mut out = String::new();
        for c in prop.chars() {
            if c.is_ascii_uppercase() {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        }
        out
    };
    let names: Vec<String> = missing.iter().map(|name| format!("`{name}`")).collect();
    let written: Vec<String> = missing
        .iter()
        .map(|name| format!("{}={{…}}", attribute(name)))
        .collect();
    format!(
        "rahti[RAHTI_PROP_MISSING]: `<{component}>` is not passed {}, which `{component}`'s \
         `Props` type requires.\n  Pass it on the tag: `<{component} {} />`.\n  A prop a \
         caller may leave out is declared with `?` in the component's \
         `@typedef {{…}} Props`, and read as possibly missing.",
        names.join(", "),
        written.join(" "),
    )
}

/// `<Tooltip tip="Saved" />` when `Tooltip`'s `Props` requires `tip`: a
/// literal or `@{…}` on a component tag fills a parameter of the Rust
/// function, and only a `{…}` prop reaches `pp.props`.
pub fn prop_written_for_rust(component: &str, prop: &str) -> String {
    format!(
        "rahti[RAHTI_PROP_MISSING]: `<{component}>` is given `{prop}` as a Rust prop, and \
         `{component}`'s `Props` type requires it as a client prop.\n  A quoted or `@{{…}}` \
         value on a component tag fills the parameter `{prop}` of the Rust function; it never \
         reaches `pp.props`. A client prop is a `{{…}}` binding: write `{prop}={{\"…\"}}` for \
         a literal, or `{prop}={{value}}`.\n  To keep it a Rust value, have the component write \
         its parameter on its root, `<div {prop}=@{{{prop}}}>`: a prop the root is written \
         with is not the caller's to pass."
    )
}

/// `pp.props.userNmae` in a component whose root element takes no spread and
/// is not written with that attribute.
pub fn prop_never_given(prop: &str, props: &[String], line: &str) -> String {
    let has = if props.is_empty() {
        "Its root element is written with no attributes".to_string()
    } else {
        let names: Vec<String> = props.iter().map(|name| format!("`{name}`")).collect();
        format!("Its root element gives it {}", names.join(", "))
    };
    // `userName` is written `user-name` on an element.
    let mut attribute = String::new();
    for c in prop.chars() {
        if c.is_ascii_uppercase() {
            attribute.push('-');
        }
        attribute.push(c.to_ascii_lowercase());
    }
    format!(
        "rahti[RAHTI_PROP_NEVER_GIVEN]: this component reads `pp.props.{prop}`{line}, a prop \
         it is never given.\n  {has}: a component's props are the attributes of its root \
         element, in camelCase.\n  Write the value on the root, `<div {attribute}=@{{value}}>`; \
         or take `bindings: Bindings` and spread it on the root, `<div @{{..bindings}}>`, for \
         the caller to pass `{attribute}={{…}}`."
    )
}

/// `pp.rpc("move_card", …)` in a file that declares no `move_card`, when
/// `files` do. A template calls the `#[rpc]`s of its own file: a page's rpc
/// answers on that page's URL, and a component's is checked where it is
/// declared.
pub fn rpc_in_another_file(rpc: &str, files: &[&str]) -> String {
    let declared = files
        .iter()
        .map(|file| format!("`{file}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "rahti[RAHTI_RPC_OTHER_FILE]: `pp.rpc(\"{rpc}\", …)` calls an `#[rpc]` declared in \
         {declared}, and a template calls only the `#[rpc]`s of its own file.\n  Move the call \
         into a template of that file and pass what it needs down as props, or declare the \
         `#[rpc]` here. A component's rpc goes in the component's file, where every page that \
         renders the component can reach it. See \"Compile-Time Call Checking\" in \
         docs/conventions/rpc-and-uploads.md."
    )
}

/// `pp.rpc()` — a call that names no rpc at all.
pub fn rpc_name_missing() -> String {
    "rahti[RAHTI_RPC_NAME_MISSING]: `pp.rpc()` names no `#[rpc]`.\n  Write the function's name first, as a string \
     literal: `pp.rpc(\"save\", { … })`."
        .to_string()
}

/// `{domians.length}` when the block's script declares `domains` and nothing
/// declares `domians`. `place` is `script`, `binding` or `handler`, `known`
/// is what that code could have read, and `line` is where, for code a span
/// cannot point inside.
pub fn unknown_name(place: &str, name: &str, known: &[String], line: &str) -> String {
    let meant = closest(name, known)
        .map(|known| format!(" Did you mean `{known}`?"))
        .unwrap_or_default();
    let reads = match place {
        "script" => "A script reads what it declares, `pp`, and the window".to_string(),
        _ => {
            let from = "what the block's own `<script>` declares at its top level, the rows of \
                        the `pp-for` it is written in, `pp`, and the window";
            // The names are worth listing when none of them was meant, and
            // while they still fit on a line or two.
            if known.is_empty() || !meant.is_empty() {
                format!("A {place} reads {from}")
            } else {
                let mut names: Vec<String> = known
                    .iter()
                    .take(KNOWN_SHOWN)
                    .map(|name| format!("`{name}`"))
                    .collect();
                if known.len() > KNOWN_SHOWN {
                    names.push(format!("and {} more", known.len() - KNOWN_SHOWN));
                }
                format!("A {place} reads {from}. Here that is {}", names.join(", "))
            }
        }
    };
    // Reached only under a `css.engine` whose `main.js` does not publish it.
    let tailwind = if name == "twMerge" {
        "\n  `twMerge` is published by the Tailwind scaffold's `public/js/main.js`, and this \
         project's `css.engine` is not `tailwind`: nothing defines it here."
    } else {
        ""
    };
    format!(
        "rahti[RAHTI_UNKNOWN_NAME]: this {place} reads `{name}`{line}, a name nothing gives \
         it.{meant}\n  {reads}.\n  Declare `{name}` in the block's script. A value another \
         script put on the window is read as `window.{name}`, and a value from the block \
         around this one arrives as a prop, `pp.props.{name}`.{tailwind}"
    )
}

/// How many of a block's names an unknown-name refusal lists.
const KNOWN_SHOWN: usize = 12;

/// The known name one or two edits from `name`, when there is exactly one
/// nearest.
fn closest<'a>(name: &str, known: &'a [String]) -> Option<&'a str> {
    let mut best: Option<(usize, &str)> = None;
    let mut tied = false;
    for candidate in known {
        let distance = edits(name, candidate);
        if distance > 2 || distance >= name.len() {
            continue;
        }
        match best {
            Some((least, _)) if distance > least => {}
            Some((least, _)) if distance == least => tied = true,
            _ => {
                best = Some((distance, candidate));
                tied = false;
            }
        }
    }
    best.filter(|_| !tied).map(|(_, candidate)| candidate)
}

/// How many characters are added, dropped, swapped or changed between two
/// names.
fn edits(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let change = usize::from(a[i - 1] != b[j - 1]);
            let mut least = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + change);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                least = least.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = least;
        }
    }
    rows[a.len()][b.len()]
}

/// Client code the ahead-of-time compiler refused: a binding, handler or
/// script that is not JavaScript, or a script that awaits at its top level.
pub fn not_compiled(kind: crate::template::ClientKind, error: &crate::Error) -> String {
    use crate::template::ClientKind;
    if error.message == crate::TOP_LEVEL_AWAIT {
        return format!("rahti[RAHTI_TOP_LEVEL_AWAIT]: {error}");
    }
    let what = match kind {
        ClientKind::Expression => "this binding",
        ClientKind::Handler => "this handler",
        ClientKind::Script => "this script",
    };
    format!(
        "rahti[RAHTI_NOT_JAVASCRIPT]: {what} is not JavaScript the browser can run: {error}.\n  Client \
         code is compiled into the page ahead of time; write a literal brace as \
         `&#123;`."
    )
}
