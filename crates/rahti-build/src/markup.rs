//! A template's bindings and handlers, as lines a type checker can read
//! after the script whose scope they run in.
//!
//! A `{binding}`, an `on…={handler}` and a `pp-for` collection are JavaScript
//! too, evaluated against what the block's `<script>` declares and the rows
//! of the loops they are written in. Each becomes one line inside the
//! function written for that script (see `template_scripts`), so the checker
//! sees it with the script's own types:
//!
//! ```text
//! void (domains.length > 0);                                   // hidden={domains.length > 0}
//! for (const domain of (shown())) { void (domain.name); }      // {domain.name} in a pp-for
//! (/** @this {…} @param {…} event */ function (event) { setQuery(event.currentTarget.value) });
//! ```
//!
//! Which code belongs to which script is decided by `html!`'s own parser
//! (`rahti_js::template`), and by the rule `html!` checks names with: a
//! binding has a certain scope only in a block with exactly one script of its
//! own. A template's blocks are its own and each set of children between
//! component tags that carries a `<script>`; each is paired with its own
//! script. A block with none renders in the scope of the block around it, and
//! fragment-rooted children read the component they are passed to; neither
//! is written here.

use proc_macro2::{TokenStream, TokenTree};
use rahti_js::template::{ClientKind, ClientSource};
use std::collections::HashMap;

/// One binding or handler, as the line written for it.
pub struct Item {
    /// Where it is written in the Rust file: the line from 1, the column
    /// from 0, of its opening brace or quote.
    pub line: usize,
    pub column: usize,
    pub code: String,
    /// Set when the binding is a prop handed to a component.
    pub prop: Option<Prop>,
    /// Set for a handler on a native element: what it is bound on.
    pub handler: Option<Handler>,
    /// Set for a `{pp.props.card.title}` written alone: the parameter it
    /// reads, `card`. It is the browser's to read, and checked, only when
    /// that parameter is a `Prop` or a `Callback`; else it is Rust's.
    pub alone: Option<String>,
}

/// An `on…` handler: `<form onsubmit={add(event)}>`.
pub struct Handler {
    /// The element's tag, `form`.
    pub element: String,
    /// The event, `submit`.
    pub event: String,
    /// The handler as written, `add(event)`.
    pub code: String,
}

/// The name a [`Prop`] of a spread, `{...rest}`, is recorded under.
pub const SPREAD: &str = "...";

/// A `{…}` prop on a component's tag, or a spread of an object's keys
/// ([`SPREAD`]).
pub struct Prop {
    /// The component, as the tag names it.
    pub component: String,
    /// The prop as the component reads it off `pp.props`: `online-now` is
    /// `onlineNow`.
    pub name: String,
    /// What is handed over.
    pub expression: String,
    /// The loops the tag is written in, opened and closed.
    pub open: String,
    pub close: String,
}

/// What a handler may call its event and the element it fired on, beside
/// `event` itself, with what each is.
const EVENT_ALIASES: [(&str, &str); 5] = [
    ("e", "event"),
    ("$event", "event"),
    ("target", "event.target"),
    ("currentTarget", "event.currentTarget"),
    ("el", "event.currentTarget"),
];

/// The markup of every template in a file, by where the string literal of
/// the script it belongs to starts: `(line, column)`. A template with no
/// script is a client component's, its markup read against its props, and
/// is found where the template starts.
pub fn by_script(tokens: TokenStream) -> HashMap<(usize, usize), Vec<Item>> {
    let mut templates = Vec::new();
    find_templates(tokens, &mut templates);
    let mut found = HashMap::new();
    for template in templates {
        let starts = template
            .clone()
            .into_iter()
            .next()
            .map(|first| (first.span().start().line, first.span().start().column));
        // A template `html!` refuses is the compiler's to report.
        let parsed = std::panic::catch_unwind(|| rahti_js::template::parse(template));
        let Ok(Ok(parsed)) = parsed else {
            continue;
        };
        // A template is one scope: its script's, read by all its markup,
        // children between component tags included.
        let sources: Vec<&ClientSource> = parsed.client_code.iter().collect();
        if let Some((script, mut items)) = block(&sources, starts) {
            // A name alone is one the component declares, which `html!`
            // holds it to; a field after it is what can be misspelled.
            let fields = rahti_js::template::alone_reads(&parsed.ops)
                .into_iter()
                .filter(|read| read.read.split('.').count() > 3);
            for read in fields {
                let at = read.span.start();
                items.push(Item {
                    line: at.line,
                    column: at.column,
                    code: format!("void ({});", read.read),
                    prop: None,
                    handler: None,
                    alone: Some(read.name),
                });
            }
            found.insert(script, items);
        }
    }
    found
}

/// The Rust values each route template's JavaScript reads, by where the
/// string literal of its script starts. `html!` declares each at the top of
/// that script, by its own name, so the checker is told the same.
pub fn rust_reads_by_script(tokens: TokenStream) -> HashMap<(usize, usize), Vec<String>> {
    let mut templates = Vec::new();
    find_templates(tokens, &mut templates);
    let mut found = HashMap::new();
    for template in templates {
        let parsed = std::panic::catch_unwind(|| rahti_js::template::parse(template));
        let Ok(Ok(parsed)) = parsed else {
            continue;
        };
        let Some(script) = parsed
            .client_code
            .iter()
            .find(|source| source.kind == ClientKind::Script)
        else {
            continue;
        };
        let names: Vec<String> =
            rahti_js::template::rust_reads(&parsed.client_code, &parsed.loops, true)
                .into_iter()
                .map(|read| read.name)
                .collect();
        if !names.is_empty() {
            let start = script.span.start();
            found.insert((start.line, start.column), names);
        }
    }
    found
}

/// The tokens inside every `html! { … }`, at any depth: a template written
/// in another's `{pp.props.…}` is a block of its own.
pub(crate) fn find_templates(tokens: TokenStream, out: &mut Vec<TokenStream>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        let TokenTree::Group(group) = tree else {
            continue;
        };
        let invoked = at >= 2
            && matches!(&trees[at - 1], TokenTree::Punct(p) if p.as_char() == '!')
            && matches!(&trees[at - 2], TokenTree::Ident(i) if i == "html");
        if invoked {
            out.push(group.stream());
        }
        find_templates(group.stream(), out);
    }
}

/// The lines for one block's markup, with where its script starts, or for
/// a block with no script where the template `starts`; `None` for a block
/// with more than one script of its own.
fn block(
    sources: &[&ClientSource],
    starts: Option<(usize, usize)>,
) -> Option<((usize, usize), Vec<Item>)> {
    let mut scripts = sources
        .iter()
        .filter(|source| source.kind == ClientKind::Script);
    let (at, declared) = match (scripts.next(), scripts.next()) {
        (Some(script), None) => {
            let start = script.span.start();
            (
                (start.line, start.column),
                rahti_js::component_script(&script.source).ok()?.bindings,
            )
        }
        (None, _) => (starts?, Default::default()),
        _ => return None,
    };

    let mut items = Vec::new();
    for &source in sources {
        if source.kind == ClientKind::Script {
            continue;
        }
        // A `//` would comment out the rest of the one line this is written
        // on, and so would a line break inside a string.
        let code = source.source.replace('\n', " ");
        if code.contains("//") || code.trim().is_empty() {
            continue;
        }
        let mut bound = declared.clone();
        let Some(loops) = source
            .loops
            .iter()
            .map(|directive| loop_header(directive, &mut bound))
            .collect::<Option<Vec<String>>>()
        else {
            continue;
        };
        let body = match source.kind {
            ClientKind::Handler => handler(source, &code, &declared),
            // What is shown as text is held to what text can show.
            ClientKind::Expression if source.text => {
                format!("((/** @param {{Rahti.Text}} __text */ (__text) => {{}})({code}));")
            }
            _ => format!("void ({code});"),
        };
        let at = source.span.start();
        let (open, close) = (loops.concat(), "}".repeat(loops.len()));
        // A client tag names the component of that PascalCase name.
        let component = source
            .component
            .as_deref()
            .and_then(rahti_js::template::tag_component);
        let prop = match (component, &source.attribute, source.kind) {
            (Some(component), Some(attribute), ClientKind::Expression) => Some(Prop {
                component,
                name: camel(attribute),
                expression: code.clone(),
                open: open.clone(),
                close: close.clone(),
            }),
            // `{...rest}`: every key of the object is a prop.
            (Some(component), None, ClientKind::Expression) => Some(Prop {
                component,
                name: SPREAD.to_string(),
                expression: code.clone(),
                open: open.clone(),
                close: close.clone(),
            }),
            _ => None,
        };
        let handler = match (source.kind, &source.element, &source.attribute) {
            (ClientKind::Handler, Some(element), Some(attribute)) => {
                attribute.strip_prefix("on").map(|event| Handler {
                    element: element.clone(),
                    event: event.to_string(),
                    code: code.clone(),
                })
            }
            _ => None,
        };
        items.push(Item {
            line: at.line,
            column: at.column,
            code: format!("{open}{body}{close}"),
            prop,
            handler,
            alone: None,
        });
    }
    Some((at, items))
}

/// A prop as `pp.props` names it: `online-now` is `onlineNow`.
fn camel(attribute: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for c in attribute.chars() {
        if c == '-' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// `item in items` and `(item, index) in items`, as the loop a row runs in.
///
/// `bound` holds the names the block reads from its own scope: its script's,
/// and the variables of the loops written so far. A loop over a collection
/// that starts from any other name is one an enclosing block wrote around
/// children with a script of their own, and its collection is that block's
/// to check: here its variables are only declared, as `any`.
fn loop_header(directive: &str, bound: &mut Vec<String>) -> Option<String> {
    let (variables, collection) = directive.split_once(" in ")?;
    let variables = variables.trim();
    let names: Vec<&str> = match variables
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        Some(pair) => pair.split(',').map(str::trim).collect(),
        None => vec![variables],
    };
    if !names
        .iter()
        .all(|name| rahti_js::is_valid_js_identifier(name))
    {
        return None;
    }
    let collection = collection.trim().replace('\n', " ");
    let first: String = collection
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
        .collect();
    let own = first.is_empty() || first == "pp" || bound.contains(&first);
    bound.extend(names.iter().map(|name| name.to_string()));
    if !own {
        let mut header = String::from("{ ");
        for name in &names {
            header.push_str(&format!(
                "const {name} = /** @type {{any}} */ (undefined); "
            ));
        }
        return Some(header);
    }
    match names.as_slice() {
        [item] => Some(format!("for (const {item} of ({collection})) {{ ")),
        [item, index] => Some(format!(
            "for (const [{index}, {item}] of Array.from({collection}).entries()) {{ "
        )),
        _ => None,
    }
}

/// A handler as the function the runtime calls: the element as `this`, the
/// event as `event`, and the other names a handler may use for them — except
/// one the script declares itself, which is the script's.
fn handler(source: &ClientSource, code: &str, declared: &[String]) -> String {
    let element = serde_json::Value::String(source.element.clone().unwrap_or_default());
    let event = source
        .attribute
        .as_deref()
        .and_then(|name| name.strip_prefix("on"))
        .unwrap_or_default();
    let event = serde_json::Value::String(event.to_string());
    // Only the names the handler uses, so that none is left declared and
    // unread for a checker to report.
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    let uses = |name: &str| {
        code.match_indices(name).any(|(at, _)| {
            !code[..at]
                .chars()
                .next_back()
                .is_some_and(|c| word(c) || c == '.')
                && !code[at + name.len()..].starts_with(word)
        })
    };
    let aliases: Vec<String> = EVENT_ALIASES
        .iter()
        .filter(|(name, _)| !declared.iter().any(|declared| declared == name) && uses(name))
        .map(|(name, value)| format!("{name} = {value}"))
        .collect();
    let aliases = if aliases.is_empty() {
        String::new()
    } else {
        format!("const {}; ", aliases.join(", "))
    };
    // An expression may be a function — `onclick={save}`, `oninput={(e) =>
    // setName(e.target.value)}` — which the runtime calls with the event:
    // written as an argument, its parameter takes the event's type.
    let body = if is_name(code.trim()) {
        // A function's name, `onclick={pp.props.onPick}`: called with the
        // event, so it is held to a function the event can be handed to.
        format!(
            "((/** @template T @param {{T & Rahti.HandlerOf<T, {element}, {event}>}} __handled */ (__handled) => {{}})({code}));"
        )
    } else if rahti_js::expression(code).is_ok() {
        format!(
            "((/** @param {{Rahti.Handled<{element}, {event}>}} __handled */ (__handled) => {{}})({code}));"
        )
    } else {
        code.to_string()
    };
    format!(
        "(/** @this {{Rahti.ElementOf<{element}>}} @param {{Rahti.On<{element}, {event}>}} event */ \
         function (event) {{ {aliases}{body} }});"
    )
}

/// A name or a path of one, `save` or `pp.props.onPick`: no call, no code.
fn is_name(code: &str) -> bool {
    let word = |part: &str| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    };
    code.replace("?.", ".").split('.').all(word)
}

#[cfg(test)]
#[path = "tests/markup.rs"]
mod tests;
