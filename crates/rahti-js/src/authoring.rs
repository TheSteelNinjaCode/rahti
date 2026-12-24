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

/// The `pp-` attributes a template writes: everything else that starts with
/// `pp-` is the runtime's, or nothing.
pub const DIRECTIVES: [&str; 2] = ["pp-for", "pp-ref"];

/// An attribute name on a native element that comes from JSX or from another
/// framework's directives, with the HTML or binding that does its work.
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
            "rahti[RAHTI_JSX_ATTRIBUTE]: `{name}` is JSX; this is HTML: write `{write}`.\n  {why} {NOT_JSX}"
        ))
    };
    match name {
        "className" => return rename("class", "HTML has no `className` attribute."),
        "htmlFor" => return rename("for", "HTML has no `htmlFor` attribute."),
        _ => {}
    }
    match normalized.as_str() {
        "defaultvalue" => {
            return rename(
                "value=\"…\"",
                "A plain `value` is HTML's own default, which a form's reset returns to.",
            );
        }
        "defaultchecked" => {
            return rename(
                "checked",
                "A plain `checked` is HTML's own default, which a form's reset returns to.",
            );
        }
        "dangerouslysetinnerhtml" => {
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
        return rename(
            &name.to_ascii_lowercase(),
            "Event attributes are the native lowercase DOM names.",
        );
    }

    let directive = |instead: &str| {
        Some(format!(
            "rahti[RAHTI_UNKNOWN_DIRECTIVE]: `{name}` is not a PulsePoint directive: the two a template writes are \
             `pp-for` (on a `<template>`) and `pp-ref`.\n  {instead} See \"Complete \
             Directive and API Surface\" in docs/conventions/pulsepoint.md."
        ))
    };
    match normalized.as_str() {
        "pp-if" | "pp-show" | "pp-else" => return directive("Bind the element's `hidden={…}`."),
        "pp-model" | "pp-bind" => {
            return directive("Bind `value={state}` and update it from `oninput`.");
        }
        "pp-class" => return directive("Bind `class={…}`."),
        "pp-text" => return directive("Write the `{…}` binding as the element's text."),
        "pp-html" => {
            return directive("Render trusted markup on the server with `@{Html::from_raw(…)}`.");
        }
        "pp-on" => return directive("Write the native `on…` attribute, such as `onclick={…}`."),
        "pp-key" => return directive("Write a plain `key={…}` on the repeated element."),
        _ => {}
    }
    if normalized.starts_with("pp-") && !DIRECTIVES.contains(&normalized.as_str()) {
        return Some(format!(
            "rahti[RAHTI_RUNTIME_ATTRIBUTE]: a template writes two `pp-` attributes, `pp-for` (on a `<template>`) \
             and `pp-ref`; `{name}` is the runtime's to write.\n  Everything else is HTML with a `{{…}}` \
             binding: `hidden={{…}}`, `value={{…}}`, `class={{…}}`, `style={{…}}`, `{{...object}}`. See \"Template \
             syntax\" in docs/conventions/pulsepoint.md."
        ));
    }
    if normalized.contains("__pp_") {
        return Some(format!(
            "rahti[RAHTI_RUNTIME_ATTRIBUTE]: `{name}` holds `__pp_`, a name the runtime keeps for itself.\n  Rename it."
        ));
    }

    if name == "pp-for" && tag != "template" {
        return Some(format!(
            "rahti[RAHTI_FOR_OFF_TEMPLATE]: `pp-for` goes only on a `<template>`, not on `<{tag}>`.\n  Wrap the repeated \
             element: `<template pp-for=\"item in items\"><{tag} key={{item.id}}>…</{tag}></template>`."
        ));
    }
    None
}

/// `width=100`: an attribute's literal value written without quotes.
pub fn unquoted_attribute(name: &str, written: &str) -> String {
    format!(
        "rahti[RAHTI_MARKUP]: `{name}={written}` has no quotes, and an attribute's literal value is a quoted string.\n  \
         Write `{name}=\"{written}\"`. A value the browser computes is `{name}={{…}}`, and one from \
         Rust is `{name}=@{{…}}`."
    )
}

/// `pp-for="row of rows"`, `pp-for="{ id } in rows"`: a quoted loop the
/// runtime does not read.
pub fn loop_form(directive: &str) -> String {
    let directive = directive.trim();
    let hint = if !directive.contains(" in ") && directive.contains(" of ") {
        " The word between them is `in`."
    } else if directive.starts_with(['{', '[']) || directive.starts_with("({") {
        " A row is one name: read its fields inside the loop, `{row.id}`."
    } else {
        ""
    };
    format!(
        "rahti[RAHTI_FOR_FORM]: `pp-for=\"{directive}\"` is not a loop: `pp-for` names a row and \
         the list it comes from.{hint}\n  Write `pp-for=\"row in rows\"`, or \
         `pp-for=\"(row, index) in rows\"` for the position too."
    )
}

/// `pp-for={…}`: a loop is a sentence of its own, not an expression.
pub fn braced_loop(source: &str) -> String {
    let source = source.trim();
    let source = source
        .strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
        .unwrap_or(source)
        .trim();
    let simple = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.'))
    };
    // `row in rows` and `row of rows` name both; `rows` alone is the list.
    let named = [" in ", " of "]
        .iter()
        .find_map(|word| source.split_once(word))
        .map(|(item, list)| (item.trim(), list.trim()));
    let (item, list) = match named {
        Some((item, list)) if simple(item) && simple(list) => (item, list),
        None if simple(source) => ("item", source),
        _ => ("item", "items"),
    };
    format!(
        "rahti[RAHTI_FOR_BRACED]: `pp-for` is written in quotes, not in braces: it names a row and \
         its list, which is no expression.\n  Write `<template pp-for=\"{item} in {list}\">`."
    )
}

/// A literal attribute value holding `__pp_`, which the runtime reads as
/// one of its own names and refuses to render.
pub fn runtime_name_in_value(name: &str) -> String {
    format!(
        "rahti[RAHTI_RUNTIME_ATTRIBUTE]: the value of `{name}` holds `__pp_`, a name the runtime keeps \
         for itself, and the block would not be rendered.\n  Rename it."
    )
}

/// A `<frame>`, which only a `<frameset>` document holds.
pub fn frame_element() -> String {
    "rahti[RAHTI_UNRENDERABLE]: a `<frame>` is not rendered; it belongs to a `<frameset>` document, which \
     HTML no longer has.\n  Write an `<iframe src=\"…\">`."
        .to_string()
}

/// A `<template pp-for>` that says more than its loop.
pub fn loop_template_attribute(other: &str) -> String {
    format!(
        "rahti[RAHTI_UNRENDERABLE]: a `<template pp-for=\"…\">` carries `pp-for` alone, and this one also \
         has {other}, so the block would not be rendered.\n  Put it on the element the loop repeats: \
         `<template pp-for=\"row in rows\"><li key={{row.id}} class=\"row\">…</li></template>`."
    )
}

pub fn textarea_binding(source: &str) -> String {
    format!(
        "rahti[RAHTI_UNRENDERABLE]: `<textarea>` with `{{{source}}}` needs one value. A text binding cannot share the control with a value attribute or other content.\n  Use `<textarea value={{{source}}}></textarea>` and combine any prefix or suffix in that expression."
    )
}

/// A binding inside a `<template>` that is no loop.
pub fn binding_in_inert_template() -> String {
    "rahti[RAHTI_UNRENDERABLE]: a `<template>` with no `pp-for` is inert: the runtime never reads into it, \
     so a binding in it would leave the block not rendered.\n  Repeat it with \
     `<template pp-for=\"row in rows\">`, write the markup without the `<template>`, or write a \
     literal brace as `&#123;`."
        .to_string()
}

/// Text written beside the elements of a provider at the top of a loop row.
pub fn provider_row_text() -> String {
    "rahti[RAHTI_UNRENDERABLE]: a provider at the top of a `pp-for` row holds the row's elements, and text \
     beside them would leave the block not rendered.\n  Put the text in an element: \
     `<Theme.Provider value={row}><span>\"text\"</span>…</Theme.Provider>`."
        .to_string()
}

/// The JSX names HTML has another spelling for.
pub const JSX_NAMES: [&str; 5] = [
    "className",
    "htmlFor",
    "defaultValue",
    "defaultChecked",
    "dangerouslySetInnerHTML",
];

/// A name written on a component's tag that the tag cannot take. `bound`
/// says its value is a `{…}`: only client code can be a handler, and
/// `online=@{online}` is an ordinary prop.
///
/// Everything on the tag is a prop, so a native handler there is no handler:
/// a component tells its writer through a callback.
pub fn client_prop_mistake(tag: &str, name: &str, bound: bool) -> Option<String> {
    if let Some(event) = name.strip_prefix("on")
        && event.starts_with(|c: char| c.is_ascii_uppercase())
    {
        let mut callback = String::from("on");
        for c in event.chars() {
            if c.is_ascii_uppercase() {
                callback.push('_');
            }
            callback.push(c.to_ascii_lowercase());
        }
        return Some(format!(
            "rahti[RAHTI_JSX_ATTRIBUTE]: `{name}` is JSX; a callback of `<{tag}>` is named as its \
             parameter is: write `{callback}={{…}}`, declared `{callback}: \
             ::rahti::client::Callback<T>` with `T` what it is called with, and read as \
             `pp.props.{name}`. {NOT_JSX}"
        ));
    }
    let native = name
        .strip_prefix("pp-")
        .filter(|event| crate::template::is_native_event_name(event))
        .or_else(|| (bound && crate::template::is_native_event_name(name)).then_some(name));
    if let Some(native) = native {
        return Some(native_handler_on_component(tag, name, native));
    }
    let normalized = name.to_ascii_lowercase();
    if normalized.starts_with("pp-") && normalized != "pp-ref" {
        return attribute_mistake(tag, name).or_else(|| {
            Some(format!(
                "rahti[RAHTI_RUNTIME_ATTRIBUTE]: `{name}` is not written on a component's tag: the tag takes \
                 props, `key` and `pp-ref`."
            ))
        });
    }
    if JSX_NAMES.contains(&name) {
        return attribute_mistake(tag, name);
    }
    None
}

/// A native handler, `onclick` or `pp-onclick`, written on a component's
/// tag.
fn native_handler_on_component(name: &str, written: &str, handler: &str) -> String {
    let event = &handler[2..];
    format!(
        "rahti[RAHTI_HANDLER_ON_COMPONENT]: `{written}` on `<{name}>` is a native handler, and everything on a \
         component's tag is a prop.\n  A component tells its writer through a callback: \
         declare `on_{event}: ::rahti::client::Callback<T>` in `{name}`, `T` being what it \
         is called with (`Callback` for nothing), write `on_{event}={{(value) => …}}` here, \
         and call `pp.props.on{}?.(value)` in `{name}`'s script.",
        capitalize(event)
    )
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

/// `<slot>` written in a template.
pub const SLOT: &str = "rahti[RAHTI_SLOT]: a component places its children with `@{children}`, and `<slot>` is \
     what `html!` writes for it.\n  Give the component a `children: Html` parameter and write \
     `@{children}` where they go: `<section class=\"card\">@{children}</section>`. See \
     \"Children\" in docs/conventions/rendering-and-components.md.";

/// A client component written as its `x-` tag.
pub fn client_tag_written(tag: &str, function: &str) -> String {
    format!(
        "rahti[RAHTI_CLIENT_COMPONENT_NAME]: `<{tag}>` is the tag `html!` writes for `{function}`, and a \
         component is written by its function's name: `<{function} />`.\n  The name resolves \
         to the function in scope, and its props are checked against its parameters."
    )
}

/// An HTML attribute name written on a component's tag.
pub fn component_attribute(name: &str, attribute: &str) -> String {
    let param = attribute.replace(['-', ':'], "_");
    format!(
        "rahti[RAHTI_COMPONENT_ATTRIBUTE]: `{attribute}` on `<{name}>` is written as an HTML attribute, and a \
         component's props are its parameters, named as Rust names them.\n  Write `{param}`, \
         the parameter of `{name}` it fills; pass a set of attributes through an \
         `attrs: ::rahti::Attrs` prop."
    )
}

/// A `<script>` in markup that renders where it is placed.
pub const SCRIPT_IN_SERVER_MARKUP: &str = "rahti[RAHTI_SCRIPT_IN_SERVER_MARKUP]: this template renders inside whichever file places it, and a \
     `<script>` belongs to a file: a route file's template or a client component.\n  Give the \
     markup and its script a `#[component]` of their own, and write its tag, `<Card />`, \
     where it goes; or move the code into the script of the page that places it.";

/// A route file whose root is a fragment.
pub const FRAGMENT_ROUTE_ROOT: &str = "rahti[RAHTI_ONE_ROOT]: a route file's template is one element: the runtime mounts it whole.\n  \
     Wrap the siblings in one element, `<main>…</main>`.";

/// A client component whose root is a fragment.
pub const CLIENT_FRAGMENT_ROOT: &str = "rahti[RAHTI_ONE_ROOT]: a client component is one element: its tag renders it, and its script \
     goes inside it.\n  Wrap the siblings in one element.";

/// A server value in a client component's script, or a spread of server
/// attributes in its markup.
pub fn server_value_in_client(what: crate::template::ServerUse) -> String {
    use crate::template::ServerUse;
    let (written, instead) = match what {
        ServerUse::Script => (
            "a server value in a data `<script>`, `@{…}`,",
            "Read the value in a component `<script>` or pass it as a prop.",
        ),
        ServerUse::Spread => (
            "`@{..attrs}`",
            "Spread what its tag is given, `<div {...pp.props.rest}>`, and have the writer pass \
             it as one prop.",
        ),
    };
    format!(
        "rahti[RAHTI_SERVER_VALUE_IN_CLIENT]: this is a client component, sent to the browser once and \
         rendered there, and {written} is written as it stands.\n  {instead} See \"Server and \
         Client Components\" in docs/conventions/rendering-and-components.md."
    )
}

/// A `loading.rs` with something to run.
pub fn loading_code(what: &str) -> String {
    format!(
        "rahti[RAHTI_LOADING_CODE]: a `loading.rs` is shown as written while the page is on its way, \
         HTML and nothing to run, and this one has {what}.\n  Keep it to markup and \
         styles; a literal brace is `&#123;`."
    )
}

/// A tag with a `.` that names no provider.
pub fn dotted_tag(name: &str) -> String {
    format!(
        "rahti[RAHTI_DOTTED_TAG]: `<{name}>` has a `.` in its name, and the only such tag is a context \
         provider: `<Theme.Provider value={{theme}}>`.\n  A component is its function's \
         PascalCase name, `<UserCard />`."
    )
}

/// A client component whose function returns more than one template.
pub fn client_templates(name: &str) -> String {
    format!(
        "rahti[RAHTI_CLIENT_TEMPLATES]: `{name}` is a client component, and it returns more than one \
         `html!`.\n  A client component is one template, sent once and rendered in the \
         browser: write the branches in it, with `hidden={{…}}` or a `<template pp-for>`, \
         chosen by its state and props."
    )
}

/// A client component whose name gives no tag that names it back.
pub fn client_component_name(name: &str) -> String {
    format!(
        "rahti[RAHTI_CLIENT_COMPONENT_NAME]: `{name}` is a client component, and the tag the browser \
         renders it by is made of its name's ASCII words: `DialogContent` is \
         `<x-dialog-content>`.\n  Rename it with ASCII letters and digits, starting with a \
         capital."
    )
}

/// A `<script>` among children or in a `<template>`.
pub fn script_not_in_root(in_children: bool) -> String {
    let place = if in_children {
        "between a component's tags"
    } else {
        "inside a `<template>`"
    };
    format!(
        "rahti[RAHTI_SCRIPT_PLACE]: this `<script>` is written {place}, and a file has one `<script>`, inside \
         its root.\n  Children and a loop's rows read the script of the file they are \
         written in: move the code there. Markup that needs a scope of its own is a \
         `#[component]` with a `<script>`, written as its tag, `<Card />`."
    )
}

/// A `<script>` with attributes that would run.
pub const SCRIPT_WITH_ATTRIBUTES: &str = "rahti[RAHTI_SCRIPT_ATTRIBUTES]: a `<script>` in a template is the file's own, written bare, or a \
     data block with a `type` the browser never runs (`type=\"application/json\"`).\n  A \
     module or a `src` is loaded by `public/js/app.js`, or in the root layout's `<head>`, which \
     is served as written.";

/// A client component's tag where the browser moves it out.
pub fn client_tag_in(tag: &str, container: &str) -> String {
    format!(
        "rahti[RAHTI_MOVED_TAG]: `<{tag}>` is written inside a `<{container}>`, and the browser's parser moves \
         a custom element out of one, so it never renders there.\n  Write the `<option>`s, \
         `<optgroup>`s or `<col>`s themselves, repeated with a `<template pp-for>`."
    )
}

/// `<x-dynamic>` without the component it renders.
pub const DYNAMIC_WITHOUT_IS: &str = "rahti[RAHTI_DYNAMIC_IS]: `<x-dynamic>` renders the client component its `is` prop names, and \
     has none.\n  Write `<x-dynamic is={name}>`, where `name` is a tag (`\"x-card\"`).";

/// A bound `selected` on an `<option>`.
pub const BOUND_SELECTED: &str = "rahti[RAHTI_BOUND_SELECTED]: `selected={…}` on an `<option>` is HTML's default selection, not \
     the select's value.\n  Bind the value on the `<select>`: `<select value={choice}>`, \
     an array of values for `<select multiple>`.";

const SERVER_VALUE_FIX: &str = "Hand the value to the script as data — `const name = \
     @{name};` inside `<script>`, or `pp.state(@{name})` — and write the \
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
        "rahti[RAHTI_RAW_PROP_NAME]: `r#{name}` on `<{component}>` is Rust's spelling of a keyword, and a tag \
         writes a prop's name bare.\n  Write `{name}=\"…\"`: it fills the parameter `{component}` \
         declares as `r#{name}`, and only that declaration needs the `r#`."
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

/// `count=3` or `open=false` on a component's tag: a literal that is not a
/// string is braced, as TSX writes it.
pub fn unbraced_literal(component: &str, name: &str, written: &str) -> String {
    format!(
        "rahti[RAHTI_UNBRACED_LITERAL]: `{name}={written}` on `<{component}>` is written braced: \
         `{name}={{{written}}}`.\n  A tag writes text quoted, `{name}=\"…\"`, and every other value \
         in braces, as TSX does; a braced number or `bool` fills a Rust parameter or a `Prop` \
         alike.\n  run: cargo rahti explain RAHTI_UNBRACED_LITERAL"
    )
}

/// `<p>Hello world</p>`, or `<p>"Hello" "world"</p>`: text that is not one
/// quoted string. `text` is what it reads as, spaces beside a tag included.
pub fn unquoted_text(text: &str) -> String {
    format!(
        "rahti[RAHTI_UNQUOTED_TEXT]: text in markup is one quoted string: write `{text:?}`.\n  \
         Markup is Rust tokens, which keep no spacing and cannot hold an apostrophe, so text \
         is a string literal, and a space beside a tag or a binding is typed inside it.\n  \
         run: cargo rahti explain RAHTI_UNQUOTED_TEXT"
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

/// How a tag names a component and a prop: `x-date-field` is `DateField`,
/// `on-pick` is `on_pick`.
fn as_written(component: &str, prop: &str) -> (String, String) {
    let component =
        crate::template::tag_component(component).unwrap_or_else(|| component.to_string());
    let prop = if crate::template::TAG_ATTRIBUTES.contains(&prop) {
        prop.to_string()
    } else {
        prop.replace('-', "_")
    };
    (component, prop)
}

/// `<Dialog on_close={setOpen(false)}>`: a prop whose whole value is a call
/// that can never give a function. `setter` says why: the callee is a state
/// setter, or a function of the script that returns no value.
pub fn prop_called(component: &str, prop: &str, call: &str, callee: &str, setter: bool) -> String {
    let (component, prop) = as_written(component, prop);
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

/// A parameter's type as a refusal writes it: `Prop<String>`,
/// `Callback<(u32, String)>`, from the tokens' text.
fn written_type(ty: &str) -> String {
    let ty: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    ty.replace(',', ", ")
}

/// The refusal `<Counted />` gets when `Counted` declares `value:
/// Prop<String>`: what `#[component]` hands `html!` for each prop a tag has
/// to pass, so the tag that leaves it out is told by its name and type.
pub fn prop_required(component: &str, param: &str, ty: &str) -> String {
    let param = param.trim_start_matches("r#");
    let ty = written_type(ty);
    let value = if crate::binding_param(&ty).is_some_and(|binding| binding.callback) {
        "{(value) => …}"
    } else {
        "{…}"
    };
    format!(
        "rahti[RAHTI_PROP_MISSING]: `<{component}>` is not passed `{param}`, which \
         `{component}` declares as `{param}: {ty}`.\n  Pass it on the tag: `<{component} \
         {param}={value} />`. A spread, `{{...rest}}`, fills only a prop a tag may leave \
         out.\n  A prop a tag may leave out is declared `{param}: Option<{ty}>`.\n  \
         run: cargo rahti explain RAHTI_PROP_MISSING"
    )
}

/// `pp.props` read in the template of a page, a layout or another route
/// file, which no tag places. `prop` is the name it reads, when it names one.
/// `place` is where the read is, for a read in a script.
pub fn props_in_route(prop: Option<&str>, place: &str) -> String {
    if prop == Some("children") {
        return children_as_prop("this route file", true, place);
    }
    let read = prop.map_or("pp.props".to_string(), |prop| format!("pp.props.{prop}"));
    let name = prop.map_or("title".to_string(), parameter_name);
    format!(
        "rahti[RAHTI_PROPS_IN_ROUTE_FILE]: `{read}`{place} is read in a route file, and only a \
         component has props: a tag gives them, and no tag places a page or a layout, so \
         the read is always `undefined`.\n  A value this function works out is written \
         `@{{{name}}}` in the markup. For a `{{…}}` binding, a handler or the script, declare \
         it in the `<script>`, `const {name} = @{{{name}}};`, and read `{name}`.\n  run: cargo \
         rahti explain RAHTI_PROPS_IN_ROUTE_FILE"
    )
}

/// `pp.props.children`: children are markup, placed with `@{children}`.
/// `reader` is what reads it, `declared` whether it has the parameter.
pub fn children_as_prop(reader: &str, declared: bool, place: &str) -> String {
    let parameter = if declared {
        "its `children: Html` parameter is placed"
    } else {
        "declare a `children: Html` parameter, which is placed"
    };
    format!(
        "rahti[RAHTI_CHILDREN_AS_PROP]: {reader} reads `pp.props.children`{place}, and children are \
         markup, never a prop.\n  Write `@{{children}}` where they go: {parameter} with `@{{…}}`, \
         in a page's layout and in either kind of component.\n  run: cargo rahti explain \
         RAHTI_CHILDREN_AS_PROP"
    )
}

/// A root layout whose template places no `@{children}`. `place` is where
/// its `html!` is, as `src/app/layout.rs:17`.
pub fn root_layout_children(place: &str) -> String {
    format!(
        "rahti[RAHTI_ROOT_LAYOUT_CHILDREN]: the root layout at {place} has no `@{{children}}`.\n  \
         The route is mounted where the root layout places `@{{children}}`; children rendered \
         any other way have no place, and the page shows nothing below the layout.\n  Put \
         `@{{children}}` where the page should render: `<body>@{{children}}</body>`.\n  run: \
         cargo rahti explain RAHTI_ROOT_LAYOUT_CHILDREN"
    )
}

/// The Rust name of the parameter `pp.props` holds as `prop`: `online_now`
/// for `onlineNow`.
fn parameter_name(prop: &str) -> String {
    let mut param = String::new();
    for c in prop.chars() {
        if c.is_ascii_uppercase() {
            param.push('_');
        }
        param.push(c.to_ascii_lowercase());
    }
    param
}

/// `Counted` reads `pp.props.title`, and none of its parameters is `title`.
/// `prop` is the name as `pp.props` holds it, `params` each parameter.
/// `place` is where the read is, ` (at src/app/page.rs:12:9)`, for a read in a
/// script; empty where the span says.
pub fn prop_undeclared(component: &str, prop: &str, params: &[String], place: &str) -> String {
    let param = parameter_name(prop);
    let declared = if params.is_empty() {
        "It declares no prop".to_string()
    } else {
        let names: Vec<String> = params
            .iter()
            .map(|name| format!("`{}`", name.trim_start_matches("r#")))
            .collect();
        format!("It declares {}", names.join(", "))
    };
    format!(
        "rahti[RAHTI_PROP_UNDECLARED]: `{component}` reads `pp.props.{prop}`{place}, and no \
         parameter of `{component}` declares `{param}`.\n  {declared}. Every prop a component \
         reads is a parameter, so its tag is checked against it: `{param}: Prop<T>` for a \
         value the writer works out in the browser (`{param}={{…}}` on the tag), \
         `{param}: Callback<T>` for a function the component calls, `Option<…>` around either \
         when a tag may leave it out, or a Rust type for a value the server knows.\n  run: \
         cargo rahti explain RAHTI_PROP_UNDECLARED"
    )
}

/// A client component's script declares `@typedef {…} Props`: its props are
/// its parameters, and their types come from the signature.
/// `place` is where the `@typedef` is, ` (at src/app/page.rs:12:9)`.
pub fn props_typedef(component: &str, place: &str) -> String {
    format!(
        "rahti[RAHTI_PROPS_TYPEDEF]: `{component}`'s script declares a type named \
         `Props`{place}, and \
         `{component}`'s props are its parameters: `pp.props` is typed from its signature.\n  \
         Declare each prop as a parameter and delete the `@typedef`: `value: Prop<String>` for \
         `value: string`, `Option<Prop<String>>` for `value?: string`, `Callback<String>` for \
         `(value: string) => void`. A type of the script's own goes under another name.\n  \
         run: cargo rahti explain RAHTI_PROPS_TYPEDEF"
    )
}

/// `Card(value: Prop<String>)`, when `Card` is a server component: nothing
/// in the browser reads the prop.
pub fn binding_on_server_component(component: &str, param: &str, ty: &str) -> String {
    let param = param.trim_start_matches("r#");
    let prop = crate::template::prop_name(&crate::template::parameter_attribute(param));
    let ty = written_type(ty);
    format!(
        "rahti[RAHTI_BINDING_ON_SERVER_COMPONENT]: `{component}` declares `{param}: {ty}`, \
         which the browser fills, and `{component}` is a server component: its markup has no \
         `<script>` and reads no `pp.props`, so nothing reads `{param}`.\n  Read it as \
         `{{pp.props.{prop}}}` in the markup or the script, which makes `{component}` a client \
         component; or declare a value the server knows, `{param}: &str`, read as \
         `@{{{param}}}`.\n  run: cargo rahti explain RAHTI_BINDING_ON_SERVER_COMPONENT"
    )
}

/// `{pp.props.onPick}` in text, or `title={pp.props.onPick}`, for an
/// `on_pick: Callback<T>`: a function written where a value is shown.
pub fn callback_as_value(read: &str, attribute: Option<&str>) -> String {
    let place = match attribute {
        Some(name) => format!("as the value of `{}`", name.trim()),
        None => "in text".to_string(),
    };
    format!(
        "rahti[RAHTI_CALLBACK_AS_VALUE]: `{{{read}}}` is written {place}, and it is a \
         `Callback`: a function, which the page cannot show.\n  Call it from a handler, \
         `onclick={{{read}(value)}}`, with what the writer is told; to show a value, read \
         that value.\n  run: cargo rahti explain RAHTI_CALLBACK_AS_VALUE"
    )
}

/// A data `<script>` whose body is a binding that is not one Rust value.
pub const DATA_SCRIPT_VALUE: &str = "rahti[RAHTI_DATA_SCRIPT]: a data `<script>` is written as \
     text, `r##\"…\"##`, or as one Rust value, `@{data}`, which is written as JSON.\n  Write \
     `<script type=\"application/ld+json\">@{data}</script>`.\n  run: cargo rahti explain \
     RAHTI_DATA_SCRIPT";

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

/// `pp.rpc("search", { query }, true)` — a boolean where the options go.
pub fn rpc_options_flag(written: &str) -> String {
    format!(
        "rahti[RAHTI_RPC_OPTIONS]: `pp.rpc` takes its options as an object, and `{written}` is not one.\n  \
         Write `{{ abortPrevious: true }}` to replace this component's previous call of the same function, \
         or leave the argument out."
    )
}

/// `pp.rpc()` — a call that names no rpc at all.
pub fn rpc_name_missing() -> String {
    "rahti[RAHTI_RPC_NAME_MISSING]: `pp.rpc()` names no `#[rpc]`.\n  Write the function's name first, as a string \
     literal: `pp.rpc(\"save\", { … })`."
        .to_string()
}

/// `{domians.length}` when the file's script declares `domains` and nothing
/// declares `domians`. `place` is `script`, `binding` or `handler`, `known`
/// is what that code could have read, and `line` is where, for code a span
/// cannot point inside.
pub fn unknown_name(place: &str, name: &str, known: &[String], line: &str) -> String {
    // A handler's event has one name, and these are what other tools call it
    // or the element it fired on.
    let event = match (place, name) {
        ("handler", "e" | "$event") => Some("event"),
        ("handler", "target") => Some("event.target"),
        ("handler", "currentTarget" | "el") => Some("event.currentTarget"),
        _ => None,
    };
    if let Some(written) = event
        && !known.iter().any(|known| known == name)
    {
        return format!(
            "rahti[RAHTI_UNKNOWN_NAME]: this handler reads `{name}`{line}, a name nothing gives \
             it.\n  A handler's event is `event`: write `{written}`. A function written as the \
             handler names its own parameter, `(e) => save(e.target.value)`."
        );
    }
    let meant = closest(name, known)
        .map(|known| format!(" Did you mean `{known}`?"))
        .unwrap_or_default();
    let reads = match place {
        "script" => "A script reads what it declares, `pp`, and the window".to_string(),
        _ => {
            let from = "what the file's `<script>` declares at its top level, the rows of the \
                        `pp-for` it is written in, `pp`, and the window";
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
         it.{meant}\n  {reads}.\n  Declare `{name}` in the file's script. A value another \
         script put on the window is read as `window.{name}`, and a value from another file \
         arrives as a prop, `pp.props.{name}`.{tailwind}"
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
/// `place` is where in the file the error is, ` (at src/app/page.rs:12:9)`,
/// for code written as one literal; empty where the span says.
pub fn not_compiled(
    kind: crate::template::ClientKind,
    error: &crate::Error,
    place: &str,
) -> String {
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
        "rahti[RAHTI_NOT_JAVASCRIPT]: {what}{place} is not JavaScript the browser can run: {error}.\n  Client \
         code is compiled into the page ahead of time; write a literal brace as \
         `&#123;`."
    )
}
