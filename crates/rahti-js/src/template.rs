//! Turn the token stream inside `html! { .. }` into a flat list of writes.
//!
//! The grammar is deliberately small. Everything that is known at compile
//! time collapses into one `&'static str`; only interpolation survives to
//! runtime.
//!
//! ```text
//! markup  := directive? node*
//! node    := element | component | fragment | text | binding | block
//! element := '<' name attr* ('/>' | '>' (node* | raw) '</' name '>')
//! component := '<' Name prop* ('/>' | '>' node* '</' Name '>')
//!            // Name starts with a capital: the `#[component]` fn it calls
//! fragment := '<' '>' node* '</' '>'  // a block's root only — see
//!            // [`Parser::fragment`]
//! prop    := ident ('=' (literal | binding | block))?  // no '=' means `true`
//! attr    := name ('=' (string | binding | block))?
//! text    := string-literal | word+  // `"quoted"` is the convention
//! binding := '{' tokens '}'          // client-side; its source, verbatim
//! block   := '@' '{' expr '}'        // server-side; a Rust expression
//! raw     := raw-string-literal      // a `<script>` / `<style>` body;
//!            // `@{expr}` is lifted in `<script>` — see [`Parser::raw_text`]
//! directive := '@inline'? ('@component' string)?
//!            // written by `html!` and `#[component]`, not by hand
//! ```
//!
//! `{…}` belongs to the client runtime, which reads it back out of the DOM and
//! evaluates it against the component's own scope. The macro does not look
//! inside one: it copies the source through and escapes it as text, so what
//! reaches the browser is the expression the author wrote. Rust interpolation
//! is `@{…}` — see [`Op::Text`].
//!
//! Text is written as a quoted string — `<h1>"Rahti"</h1>` — which arrives
//! verbatim from one token, apostrophes and all. Words written bare, the way
//! HTML writes them, are read too: a token stream has no whitespace, so the
//! words come back from each token's source text and the spaces between them
//! from the positions the spans report; see [`Parser::text`].

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use std::str::FromStr;

#[cfg(test)]
#[path = "tests/template.rs"]
mod tests;

/// The attribute that names a block for the client runtime.
pub const COMPONENT_ATTR: &str = "pp-component";

/// The attribute that hands a `<template>` of children to the block that
/// wrote it. The client runtime renders the template's content in the named
/// owner's scope and re-renders it whenever that owner's state changes —
/// which is what lets `<Card>{count}</Card>` read the page's `count` the way
/// React children read the scope they were written in.
pub const OWNER_ATTR: &str = "pp-owner";
/// Names the block whose scope runs the native handlers on an element. The
/// macro writes it beside `pp-component` on a root that handles its own
/// events — see [`is_native_event_name`].
pub const EVENT_OWNER_ATTR: &str = "pp-event-owner";

/// Names a component script's entry in the page's client registry. Written by
/// `html!` on the empty `<script>` that stands where the script body was.
pub const SCRIPT_ATTR: &str = "pp-script";

/// What a piece of client code is, which decides how it is compiled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClientKind {
    /// A `{…}` binding: one JavaScript expression.
    Expression,
    /// An `on…={…}` handler: an expression or a statement body.
    Handler,
    /// A component `<script>` body.
    Script,
}

/// Client code a block puts on the page, which `html!` compiles and
/// registers so the browser runtime never has to compile page text.
#[derive(Debug, Clone)]
pub struct ClientSource {
    pub kind: ClientKind,
    /// What the runtime looks the code up by: the source exactly as it reads
    /// it back off the page, or a script's `pp-script` key.
    pub key: String,
    /// The JavaScript to compile. A script's `@{…}` values stand as
    /// `__pp_server[i]`.
    pub source: String,
    pub span: Span,
    /// A binding's tokens, inside its braces, so an error about part of the
    /// code can land on the token that wrote it. A script body or a quoted
    /// `pp-for` is one literal, which a span cannot reach inside.
    pub tokens: Option<TokenStream>,
    /// The `pp-for` directives of the `<template>`s this code sits inside,
    /// outermost first: the loop variables it can read.
    pub loops: Vec<String>,
    /// Written in fragment-rooted children between component tags, which
    /// read the component's scope rather than this block's.
    pub foreign: bool,
    /// Which block of the template the code belongs to: `0` is the template's
    /// own, and children between component tags that carry a `<script>` of
    /// their own are a block each. Code in one block reads that block's scope.
    pub block: usize,
    /// The code's block has a scope of its own: it carries a `<script>`, an
    /// empty one included, or is a script-less component `html!` gave one.
    /// A block without one renders in the scope of the block around it.
    pub own_scope: bool,
    /// Written as an attribute of the template's root element, which the
    /// runtime evaluates in the caller's scope (a handler excepted).
    pub on_root: bool,
    /// The attribute a binding is the value of, as HTML writes it
    /// (`onclick`, `hidden`); `None` for text, a script and a `pp-for`.
    pub attribute: Option<String>,
    /// The element that attribute is written on (`input`); `None` on a
    /// component tag, whose root element the caller does not write.
    pub element: Option<String>,
    /// The component whose tag the attribute is written on (`Picker`): the
    /// binding is a prop handed to it.
    pub component: Option<String>,
    /// Written between a component's tags, at any depth.
    pub in_children: bool,
    /// How many component tags' children the code is written inside.
    pub children_depth: usize,
}

/// What a binding is written on.
#[derive(Clone, Copy)]
enum On<'a> {
    /// In text, between tags.
    Text,
    /// An attribute of this element.
    Element(&'a str),
    /// A prop of this component's tag.
    Component(&'a str),
}

/// Does this attribute name a native DOM event handler?
///
/// A component prop that is a Rust keyword, as the raw identifier its
/// parameter is declared with: `for` names `r#for`. Every other name is
/// returned as it is.
pub fn raw_if_keyword(prop: proc_macro2::Ident) -> proc_macro2::Ident {
    const KEYWORDS: [&str; 46] = [
        "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern",
        "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
        "pub", "ref", "return", "static", "struct", "trait", "true", "type", "unsafe", "use",
        "where", "while", "abstract", "become", "box", "do", "final", "gen", "macro", "override",
        "priv", "try", "typeof", "yield",
    ];
    let name = prop.to_string();
    if KEYWORDS.contains(&name.as_str()) {
        proc_macro2::Ident::new_raw(&name, prop.span())
    } else {
        prop
    }
}

/// The client runtime's naming contract: a lowercase, unhyphenated `on…`
/// (`onclick`, `onsubmit`) is a native event, and a kebab-case `on-…` is a
/// component callback prop. Only the naming is checked, never a list of event
/// names — the runtime decides what is native against the live element, and
/// `pp-event-owner` only routes the handlers it binds, so a name that turns
/// out not to be an event leaves the marker inert.
pub fn is_native_event_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.len() > 2 && lower.starts_with("on") && lower[2..].bytes().all(|b| b.is_ascii_lowercase())
}

/// What a `{…}` prop on a component's tag becomes when the component spreads
/// it onto an element below the root of a block that has a `<script>`.
///
/// That element is evaluated in the block's own scope, where the caller's
/// names do not exist, so the caller's expression is not written there. It
/// travels on the root as a prop, `pp-prop-value="{query}"`, which the
/// runtime evaluates in the caller's scope, hands to the block as
/// `pp.props.value`, and never leaves on the root. The element reads the
/// prop, as it would had the component written `value={pp.props.value}`
/// itself. A component is given values, never its caller's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried {
    /// The root's attribute: `pp-prop-value`.
    pub attribute: String,
    /// The expression the root carries, in the caller's scope. A value's is
    /// its source; a native handler's is that handler as a function,
    /// `(event) => { setQuery(event.target.value) }`.
    pub source: String,
    /// The code the element is given under the binding's own name:
    /// `pp.props.value`, or `pp.props.oninput?.(event)` for a handler.
    /// `None` for a component callback (`on-change`), which is the
    /// component's to call and no attribute of an element.
    pub element: Option<String>,
}

/// See [`Carried`]. `None` for what does not travel as a prop: a row `key`
/// and the runtime's own `pp-*` attributes.
pub fn carried(name: &str, source: &str) -> Option<Carried> {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("pp-") || lower == "key" {
        return None;
    }
    let read = prop_read(&lower);
    let attribute = format!("{PROP_PREFIX}{lower}");
    Some(if is_native_event_name(&lower) {
        Carried {
            attribute,
            source: handler_prop_source(source),
            element: Some(format!("{read}?.(event)")),
        }
    } else {
        Carried {
            attribute,
            source: source.to_string(),
            element: (!lower.starts_with("on-")).then_some(read),
        }
    })
}

/// A native handler written on a component's tag, as the function prop the
/// component is handed. The text is what the page carries and the registry
/// is keyed by; `rahti_js::handler_prop` is the code behind it.
pub fn handler_prop_source(source: &str) -> String {
    format!("(event) => {{ {source} }}")
}

/// `pp.props.<name>` for the prop an attribute of that name is: kebab-case
/// read as camelCase, the way the runtime names props.
fn prop_read(attribute: &str) -> String {
    let mut name = String::with_capacity(attribute.len());
    let mut chars = attribute.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(next) if c == '-' && next.is_ascii_lowercase() => {
                name.push(next.to_ascii_uppercase());
                chars.next();
            }
            _ => name.push(c),
        }
    }
    if crate::is_valid_js_identifier(&name) {
        format!("pp.props.{name}")
    } else {
        format!("pp.props[{}]", crate::js_string(&name))
    }
}

/// What leads the name of an attribute a root carries a prop under: the
/// runtime's prefix for a prop that is not an attribute of the root.
pub const PROP_PREFIX: &str = "pp-prop-";

/// A root attribute the client runtime would evaluate in some scope: a `{…}`
/// that is not an event handler (owned separately), not a runtime-managed
/// `pp-*` attribute, and not JSON data (`data-config="{\"a\":1}"`).
///
/// `bound` says the author wrote a braced binding rather than a quoted value.
/// A binding is client code whatever it starts with: `class={"badge " + kind}`
/// begins like JSON and is not.
fn is_scope_binding(name: &str, value: &str, bound: bool) -> bool {
    if !value.contains('{') || is_native_event_name(name) || name.starts_with("pp-") {
        return false;
    }
    if bound {
        return true;
    }
    let trimmed = value.trim_start();
    let after_brace = trimmed.strip_prefix('{').map(str::trim_start);
    !matches!(after_brace, Some(rest) if rest.starts_with('"') || rest.starts_with('}'))
}

/// The markers a `<>…</>` fragment ships between.
///
/// A fragment is a run of siblings framed by a comment pair — the open
/// marker carrying the block's name after `pp:`, or nothing when the
/// fragment is grouping only (it carries no client code):
///
/// ```text
/// <!--pp:page_6d4ae73d--><h1>…</h1><p>…</p><!--/pp-->
/// ```
///
/// Comments are legal in every content context — `<tbody>`, `<ul>`,
/// `<select>` — so the served markup stays valid wherever the fragment
/// lands. At mount the runtime turns each pair into a live wrapper element
/// that carries the name: a layout-invisible element, which it keeps inside
/// a `<tr>` or `<tbody>` across every parse, and a `<g>` inside `<svg>`. A
/// close marker pairs with the nearest unclosed open among its siblings, so
/// fragments nest. Under `<select>`, `<optgroup>` and `<colgroup>` no wrapper
/// can live, so a named fragment there is refused at mount and its script
/// dropped; an unnamed one renders its siblings as plain grouping.
pub const FRAGMENT_OPEN: &str = "<!--pp:-->";
pub const FRAGMENT_CLOSE: &str = "<!--/pp-->";

/// Byte offset into [`FRAGMENT_OPEN`] where a block's name lands: just
/// after `pp:`.
pub const FRAGMENT_NAME_AT: usize = 7;

/// Tags HTML5 forbids a closing tag on.
pub const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Tags whose body is text, not markup. Nothing inside one is parsed: no
/// elements, no escaping, and no `{…}` — a brace in JavaScript is a block.
const RAW_TEXT: [&str; 2] = ["script", "style"];

/// Attributes HTML reads by presence rather than by value.
///
/// `disabled="false"` disables the control, so a `false` written on one of
/// these has to make the attribute disappear — which is what JSX does, and
/// what [`is_boolean_attribute`] is consulted for.
///
/// The list is the HTML specification's, and what is *not* on it matters as
/// much as what is. `aria-*` attributes are enumerated, not boolean:
/// `aria-hidden="false"` is a different thing from no `aria-hidden` at all,
/// and dropping it would change what a screen reader announces. So are
/// `contenteditable`, `draggable`, `spellcheck`, `translate` and
/// `autocomplete`, which read `"true"`/`"false"` or `"on"`/`"off"` as words.
/// All of them are deliberately absent, and a `bool` written on one renders
/// as the word it is.
const BOOLEAN_ATTRS: [&str; 29] = [
    "allowfullscreen",
    "async",
    "autofocus",
    "autoplay",
    "checked",
    "controls",
    "default",
    "defer",
    "disabled",
    // Takes an optional filename, so a `false` on it means "not a download".
    "download",
    "formnovalidate",
    // Enumerated since `hidden="until-found"`, but `hidden="false"` still
    // hides, which is the failure this list exists to prevent.
    "hidden",
    "inert",
    "ismap",
    "itemscope",
    "loop",
    "multiple",
    "muted",
    "nomodule",
    "novalidate",
    "open",
    "playsinline",
    "readonly",
    "required",
    "reversed",
    "selected",
    "shadowrootclonable",
    "shadowrootdelegatesfocus",
    "shadowrootserializable",
];

/// Is this attribute one HTML reads by presence?
///
/// Decided by name alone rather than by name and element. `open` is boolean on
/// `<details>` and meaningless on a `<div>`, and treating it as boolean on
/// both costs nothing: an attribute that means nothing there is better left
/// off than written as the word `false`.
pub fn is_boolean_attribute(name: &str) -> bool {
    BOOLEAN_ATTRS.contains(&name)
}

/// What a node at the top level of an `html!` block turned out to be.
///
/// Rahti follows React's rule: a page, a layout or an error boundary renders
/// one parent element. Enforcing it here means a route always has exactly one
/// node to attach to, hydrate, or swap.
enum Root {
    /// `<!DOCTYPE html>` — a prologue, not an element. Always allowed.
    Doctype,
    Element(String, Span),
    /// `<Card …>` as the block's root: composition. The block renders another
    /// component's element and owns no markup of its own, so it takes no
    /// `pp-component` — the client runtime reads one identity per element,
    /// and that element is the inner component's.
    Component(String, Span),
    /// `<>…</>` as the block's root: several siblings between the fragment
    /// markers, whose open comment takes the block's name.
    Fragment(Span),
    /// Text, `{expr}` or `@{expr}` sitting outside any element.
    Loose(Span, &'static str),
}

/// One write into the output buffer.
#[derive(Debug)]
pub enum Op {
    /// Markup fixed at compile time. Adjacent ones are merged before emit.
    ///
    /// A client `{…}` binding is one of these: it is markup as far as the
    /// server is concerned, and only means something once the runtime reads
    /// it back off the page.
    Static(String),
    /// `@{expr}` in element position — escaped as text.
    Text(TokenStream),
    /// `name=@{expr}` — the whole attribute, because the value decides
    /// whether there is one. The name is carried here rather than folded into
    /// the static markup around it: `href=@{None}` writes nothing at all, and
    /// a name already pushed cannot be taken back.
    Attr {
        /// The name with its leading space — ` href` — so the spacing goes
        /// or stays with the attribute.
        name: String,
        expr: TokenStream,
        /// The name is one HTML reads by presence. See [`BOOLEAN_ATTRS`].
        boolean: bool,
    },
    /// The attributes of an element carrying a `@{..spread}`, built at
    /// runtime so that a later one replaces an earlier one instead of being
    /// written beside it. See [`TagAttr`].
    OpenTag(Vec<TagAttr>),
    /// `@{expr}` inside a `<script>` body — rendered as JS source through
    /// `RenderJs`, the script-side counterpart of `Render`. Separate because
    /// JS source has no HTML escaping, and a string that renders bare in
    /// markup needs quoting in a script. Lifted past the raw-text rule that
    /// would otherwise copy the expression through as a JS block.
    ScriptText(TokenStream),
    /// A component script's `@{…}` values, written as its `pp-data`
    /// attribute: one JSON array, in the order the script reads them as
    /// `__pp_server`.
    ScriptData(Vec<TokenStream>),
    /// `@{children}` — the `children: Html` argument, placed where it
    /// renders. Emitted like any `@{…}` value; kept apart because a root
    /// layout's boundary is anchored on it.
    Children,
    /// A root layout's `@{children}` inside a `<template pp-component>` the
    /// layout wrote itself. The children are written through
    /// `rahti::render_deferred_children`, which raises each brace reference
    /// one encoding layer so a value's `&#123;` survives the browser's parse
    /// and the runtime never reads it as an expression.
    DeferredChildren,
    /// A root layout's `@{children}` with no boundary of the layout's own:
    /// `rahti::render_document_children` writes the layout's boundary, named
    /// by this id, around them at render time — live markup when the
    /// children carry no client code, so the page shows without JavaScript,
    /// and a deferred `<template>` when they do.
    DocumentChildren(String),
    /// Written before a text binding whose left neighbour may end in a dollar
    /// sign. The runtime reads `${` as a literal template placeholder, so
    /// `rahti::guard_binding_dollar` turns that sign into a binding of its own
    /// and the two authored tokens stay two things on the page.
    DollarGuard,
    /// `<Card …>` — a call to the `#[component]` function of that name,
    /// rendered where the tag stands.
    Component(ComponentCall),
    /// At the end of a root's open tag: the `{…}` bindings of each of these
    /// spreads, written as the props the block is handed, for the elements
    /// below the root that spread them. See [`carried`].
    CarryProps(Vec<TokenStream>),
}

/// One attribute of an element whose open tag is built at runtime.
///
/// An element without a spread never produces these: its attributes fold into
/// the static markup, exactly as before, and only an `@{…}` value survives to
/// runtime. A spread is what forces the whole tag to be assembled, because
/// what a spread carries is not known until it is evaluated — and writing an
/// attribute twice and letting the browser take the first would make a spread
/// lose to whatever it was meant to override.
#[derive(Debug)]
pub enum TagAttr {
    /// `class="card"`, or a bare boolean attribute, or a client `{…}`
    /// binding — anything whose text is known when it is written. The value
    /// is unescaped here and escaped when the list is built, and `None` is
    /// the bare form: `<input required>`.
    Literal { name: String, value: Option<String> },
    /// `width=@{size}` — the value decides whether the attribute is written.
    Value {
        name: String,
        expr: TokenStream,
        boolean: bool,
    },
    /// `@{..extra}` — everything the expression carries, folded in at the
    /// point it was written.
    Spread(TokenStream),
    /// Not an attribute: the block's root handles its own events, so a
    /// spread on it must not bring in a handler of the caller's. Put first
    /// in the list of a root that carries both; see
    /// [`Parser::claim_root_events`].
    OwnsEvents,
    /// Not an attribute: the element is evaluated in the scope of a block
    /// that has a `<script>`, so a `{…}` value a spread brings from the
    /// caller would read names that scope does not have. Put first in the
    /// list of such an element; see [`settle_inner_spreads`].
    OwnScope,
    /// The same element, when the block's root carries the caller's values
    /// ([`Op::CarryProps`]): what the spread brings is written as a read of
    /// the prop it is. See [`carried`].
    Carried,
    /// Not an attribute: the element is the root of a block that has a
    /// scope of its own, so a native handler a spread brings from the caller
    /// is a prop of the block, as everything else on its tag is. The root
    /// carries it as the function the block is handed and calls it from a
    /// handler of the block's own. Put first in the list of such a root; see
    /// [`settle_root_spread`].
    RootProps,
}

/// A component tag: `<Card title="…">…</Card>`.
///
/// The call goes through the named-props companion `#[component]` generates
/// beside the function — a struct literal sharing its name — so a missing,
/// unknown or doubled prop fails with rustc's ordinary struct-literal
/// errors.
#[derive(Debug)]
pub struct ComponentCall {
    /// The function's name, spanned to the tag, so a component that does not
    /// resolve is reported where it was written.
    pub name: proc_macro2::Ident,
    /// Props in written order. Each value is a Rust expression: the literal
    /// as the author wrote it, or the contents of `@{…}` parenthesised.
    pub props: Vec<(proc_macro2::Ident, TokenStream)>,
    /// Props written as `{…}` — the client runtime's, not Rust's, and the
    /// reason a component tag can carry `onclick={save()}`.
    ///
    /// A component runs at render, so there is nothing of the browser in it
    /// to evaluate these against. What it gets instead is the source: the
    /// name and the expression as written, both as `&'static str`, which it
    /// is free to write back out onto whatever element it renders. That is
    /// what makes a component's event props behave like React's — the
    /// handler ends up on the DOM node, and the runtime evaluates it there,
    /// when it fires.
    ///
    /// They do not become fields of their own. All of them arrive as one
    /// `bindings: rahti::Bindings` — see `lib.rs` — so a component opts into
    /// the whole surface with one parameter instead of naming forty events.
    pub bindings: Vec<(String, String)>,
    /// `None` for `<Card />`: nothing is passed, so a component that takes
    /// `children` receives its `Default`, `Html::empty()`.
    pub children: Option<ChildBlock>,
}

/// The children between a component tag pair — a block of its own, exactly
/// as if the caller had written them in a separate `html! { … }` and passed
/// that. The stamping that keeps the two shapes byte-identical happens in
/// `lib.rs`.
#[derive(Debug)]
pub struct ChildBlock {
    pub ops: Vec<Op>,
    /// Same as [`Parsed::component_slot`], for the child block's single
    /// root. `None` when the children have several roots — or none — in
    /// which case the fragment goes unstamped, the way an `Html::concat` or
    /// escaped-text child does today.
    pub component_slot: Option<(usize, usize, SlotKind)>,
    /// The author wrote a `pp-component` inside the children, so nothing is
    /// injected there.
    pub declares_component: bool,
    /// The block's own markup carries a client `{…}` binding — in text or as
    /// an element attribute value. Bindings inside a deeper component tag's
    /// children belong to that deeper block and are not counted here.
    ///
    /// This is what decides owner-scoped serialization: children that read
    /// the writing block's state ship inside `<template pp-owner="…">`, the
    /// shape the client runtime re-renders whenever the owner's state
    /// changes. See `stamp_component_children` in `lib.rs`.
    pub has_bindings: bool,
    /// The block carries its own `<script>`, so it is a self-contained
    /// reactive block: its bindings resolve against state it declares
    /// itself, and it keeps its own `pp-component` identity instead of an
    /// owner wrap.
    pub has_script: bool,
    /// Same as [`Parsed::root_owns_events`], for the child block's root.
    pub root_owns_events: bool,
    /// The block carries client code anywhere, deeper component children
    /// included: a binding, a handler, a `pp-for`, a script. A fragment root
    /// with none is grouping only and ships unnamed.
    pub has_client_code: bool,
    /// The block ships inside `<template pp-owner="…">`: what it places
    /// renders in the scope of the block that wrote it. Set when the block
    /// is stamped; see `stamp_component_children` in `lib.rs`.
    pub owned: bool,
    /// The bindings and handlers of fragment-rooted children, which read the
    /// scope of the component that places them: the block's own, without
    /// those written between a deeper component's tags. Empty for children
    /// rooted in an element.
    pub reads: Vec<ClientSource>,
    /// The children carry a `<script>` and are a block of their own: its
    /// number, as [`ClientSource::block`] gives it; `0` otherwise.
    pub block: usize,
}

/// Where a block's name lands, which decides how it is written there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlotKind {
    /// The root element's open tag — the name becomes a `pp-component`
    /// attribute.
    Element,
    /// A fragment's open marker — the name becomes the comment's text,
    /// after `pp:`.
    Fragment,
}

pub struct Error {
    pub span: Span,
    pub msg: String,
}

impl Error {
    /// The refusal as the compiler reports it: on the token that caused it,
    /// with its code and the command that explains the code.
    pub fn to_compile_error(&self) -> TokenStream {
        let msg = crate::explain::coded(&self.msg, crate::explain::default::MARKUP);
        let span = self.span;
        quote::quote_spanned! { span => { ::core::compile_error!(#msg) } }
    }
}

/// A parsed block, plus what the caller needs to stamp it.
pub struct Parsed {
    pub ops: Vec<Op>,
    /// Where the block's name goes: the index of the `Op::Static` holding
    /// the root's open tag or fragment marker, the byte offset the name is
    /// inserted at, and how it is written there.
    pub component_slot: Option<(usize, usize, SlotKind)>,
    /// The author wrote a `pp-component` somewhere in this block, so nothing
    /// gets injected — an explicit marker always wins.
    pub declares_component: bool,
    /// The root element carries a native event handler written in this
    /// block (`<form onsubmit={save(event)}>`), so the stamp names the block
    /// as its event owner too.
    ///
    /// The client runtime evaluates a component root's attributes in the
    /// PARENT's scope, because that is where forwarded props come from. A
    /// handler the block wrote on its own root belongs to the block, as
    /// `<form onSubmit={save}>` inside a React component does; without the
    /// owner it resolves against the parent and throws before it can run.
    pub root_owns_events: bool,
    /// The name a `#[component]` fn handed down, which beats the one derived
    /// from the file path. See [`named_directive`](Parser::named_directive).
    pub forced_component: Option<String>,
    /// The `#[component]` the template is written in without being its
    /// root: a template bound to a `let` in the function, or written inline
    /// in its markup. The attribute says so with a leading `@within "name"`.
    /// It is the block the template's owned children read, where a template
    /// outside any component reads the block named after its file.
    pub within_component: Option<String>,
    /// The attribute names written on the block's root element, when the
    /// root is an element and no spread can add to them: every prop the
    /// block can ever be given.
    pub root_attributes: Option<Vec<String>>,
    /// When the block's root is an element: the attribute names written on
    /// it, and the expression of each `@{..spread}` it takes. What a spread
    /// carries is not written here, so the names are all of them only when
    /// the second list is empty.
    pub root_element: Option<(Vec<String>, Vec<String>)>,
    /// The single parent element is `<html>`, so this block is a document —
    /// a root layout. Its `@{children}` is wrapped rather than its root
    /// element stamped; see `stamp` in `lib.rs`.
    pub renders_document: bool,
    /// Index of the first `Op::Children`, which is where that wrapper goes.
    pub children_at: Option<usize>,
    /// Every piece of client code in the block, children included.
    pub client_code: Vec<ClientSource>,
    /// The template was written inline in another template's markup, which
    /// says so with a leading `@inline`: it renders in that template's block,
    /// and that template reads its code. See [`place_inline`].
    pub inline: bool,
    /// The bindings and handlers of the script-less templates written inline
    /// in this block's own markup, `@{if admin { html! { … } } else { … }}`.
    /// They render in this block and read its scope, so they are checked
    /// with its code; each is compiled and registered by its own `html!`.
    pub nested_code: Vec<ClientSource>,
    /// The template's own block has a scope: it carries a `<script>`, an
    /// empty one included, or is a script-less component `html!` gave one.
    pub own_scope: bool,
    /// The `pp-for` directive of every `<template>` in the block, children
    /// included: the rows a value placed in one of them can read.
    pub loops: Vec<String>,
    /// [`Parsed::client_code`] is not empty. Kept apart because the macro
    /// takes the code for compiling before it names the block, and a
    /// fragment root with no client code ships unnamed.
    pub has_client_code: bool,
    /// The line of the component tag each scripted child block is written
    /// between, by block number from 1; see [`child_block_id`].
    pub block_lines: Vec<usize>,
}

/// The element a block has to render to count as a document.
const DOCUMENT_ROOT: &str = "html";

/// The token a `macro_rules!` variable was replaced by.
///
/// A `$label:literal` reaches a macro inside a group without delimiters, so
/// `title=$label` would be an attribute whose value is a group. A group that
/// holds one token is that token; one that holds an expression is left for
/// `@{…}`, where its grouping is its precedence.
fn substituted_token(tt: TokenTree) -> TokenTree {
    if let TokenTree::Group(group) = &tt
        && group.delimiter() == Delimiter::None
    {
        let mut inner = group.stream().into_iter();
        if let (Some(only), None) = (inner.next(), inner.next()) {
            return substituted_token(only);
        }
    }
    tt
}

pub fn parse(input: TokenStream) -> Result<Parsed, Error> {
    let call_site = Span::call_site();
    let mut parser = Parser {
        toks: input.into_iter().map(substituted_token).collect(),
        pos: 0,
        last: call_site,
        depth: 0,
        roots: Vec::new(),
        component_slot: None,
        declares_component: false,
        root_owns_events: false,
        children_at: None,
        client_bindings: 0,
        scripts: 0,
        component_scripts: Vec::new(),
        root_attr_bindings: 0,
        root_binding: None,
        tag_bindings: Vec::new(),
        root_close_at: None,
        inner_spread: false,
        in_children: 0,
        owner: None,
        root_carry_at: None,
        root_attributes: None,
        root_element: None,
        client_code: Vec::new(),
        nested_code: Vec::new(),
        loops: Vec::new(),
        all_loops: Vec::new(),
        next_block: 1,
        block_lines: Vec::new(),
    };
    let inline = parser.inline_directive();
    let forced_component = parser.named_directive("component");
    let within_component = parser.named_directive(WITHIN_DIRECTIVE);
    parser.owner = forced_component
        .clone()
        .or_else(|| within_component.clone());
    parser.refuse_string_template()?;
    let mut ops = Vec::new();
    parser.nodes(&mut ops)?;

    if let Some(tt) = parser.peek() {
        return Err(Error {
            span: tt.span(),
            msg: "rahti: unexpected `</` — closing tag without a matching opening tag".into(),
        });
    }

    check_single_root(&parser.roots, call_site)?;
    check_one_component_script(&parser.component_scripts, None)?;
    let mut own_scope = parser.scripts > 0;
    let mut carries = Vec::new();
    settle_inner_spreads(
        &mut ops,
        own_scope,
        parser.root_carry_at.map(|_| &mut carries),
    );
    if let Some((at, taken)) = parser.root_carry_at
        && !carries.is_empty()
    {
        // The root's open tag is split where its attributes end.
        let rest = match ops.get_mut(at) {
            Some(Op::Static(markup)) if taken > 0 => Some(markup.split_off(taken)),
            _ => None,
        };
        let mut at = at;
        if let Some(rest) = rest {
            at += 1;
            ops.insert(at, Op::Static(rest));
        }
        ops.insert(at, Op::CarryProps(carries));
    }
    if forced_component.is_some() && !parser.declares_component {
        parser.reject_root_binding()?;
        own_scope |= parser.claim_scriptless_markup(&mut ops);
    }
    if own_scope {
        for code in parser.client_code.iter_mut().filter(|code| code.block == 0) {
            code.own_scope = true;
        }
    }
    if (own_scope || parser.root_owns_events)
        && let Some((at, _)) = parser.root_carry_at
        && settle_root_spread(&mut ops, at)
    {
        parser.root_owns_events = true;
    }
    let renders_document = parser.roots.iter().any(
        |root| matches!(root, Root::Element(name, _) if name.eq_ignore_ascii_case(DOCUMENT_ROOT)),
    );
    Ok(Parsed {
        ops,
        component_slot: parser.component_slot,
        declares_component: parser.declares_component,
        root_owns_events: parser.root_owns_events,
        forced_component,
        within_component,
        root_attributes: parser.root_attributes,
        root_element: parser.root_element,
        renders_document,
        children_at: parser.children_at,
        has_client_code: !parser.client_code.is_empty(),
        client_code: parser.client_code,
        inline,
        nested_code: parser.nested_code,
        own_scope,
        loops: parser.all_loops,
        block_lines: parser.block_lines,
    })
}

/// The id of a scripted child block: children with a `<script>` of their
/// own, written between the tags of a component on line `line` of a block
/// named `base`. Written at compile time, it is distinct from the block that
/// wrote them and from every instance the runtime numbers (`base_2`), so a
/// report names the block it came from.
pub fn child_block_id(base: &str, line: usize) -> String {
    format!("{base}_c{line}")
}

/// What `html!` writes in front of a template written inline in another
/// template's markup.
const INLINE_DIRECTIVE: &str = "inline";

/// What `#[component]` and `html!` write, with the component's name, in
/// front of a template written in a component that is not its root.
pub const WITHIN_DIRECTIVE: &str = "within";

/// Tell each `html! { … }` written in a server value that it renders where
/// the value stands, and collect the code it reads this block's scope with.
///
/// A template with no `<script>` renders in the scope of whichever block
/// places it. `html!` sees one template at a time, so a template built on
/// its own cannot know that block; one written inside `@{…}` in a block's
/// own markup is placed by that block:
///
/// ```ignore
/// <ul>@{if admin { html! { <li><button onclick={remove()}>"Remove"</button></li> } } else { Html::empty() }}</ul>
/// ```
///
/// Each such template is handed on with `@inline` in front, and its bindings
/// and handlers come back in `code`, with the `pp-for`s the value is written
/// in, to be checked against this block's script. A template with a script
/// is a block of its own and reads nothing of this one.
///
/// `owner` is the `#[component]` this block is written in, when it is in
/// one: the inline template is told with `@within`, so that what it writes
/// between a component's tags is owned by that component and not by the
/// file.
fn place_inline(
    stream: TokenStream,
    loops: &[String],
    owner: Option<&str>,
    code: &mut Vec<ClientSource>,
) -> TokenStream {
    let toks: Vec<TokenTree> = stream.into_iter().collect();
    let mut out = TokenStream::new();
    let mut at = 0;
    while at < toks.len() {
        let is_template = matches!(&toks[at], TokenTree::Ident(ident) if ident == "html")
            && matches!(toks.get(at + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
        if is_template && let Some(TokenTree::Group(markup)) = toks.get(at + 2) {
            // Markup that does not parse is reported by its own `html!`.
            if let Ok(parsed) = parse(markup.stream()) {
                let scoped = parsed.forced_component.is_some()
                    || parsed.client_code.iter().any(|code| {
                        code.block == 0 && (code.own_scope || code.kind == ClientKind::Script)
                    });
                if !scoped {
                    let own = parsed
                        .client_code
                        .into_iter()
                        .filter(|code| code.block == 0 && !code.foreign);
                    for mut read in own.chain(parsed.nested_code) {
                        read.loops = loops.iter().chain(&read.loops).cloned().collect();
                        read.on_root = false;
                        code.push(read);
                    }
                }
            }
            let directive = proc_macro2::Ident::new(INLINE_DIRECTIVE, markup.span());
            let mut marked = quote::quote! { @ #directive };
            if let Some(owner) = owner {
                let within = proc_macro2::Ident::new(WITHIN_DIRECTIVE, markup.span());
                marked.extend(quote::quote! { @ #within #owner });
            }
            marked.extend(markup.stream());
            let mut marked = proc_macro2::Group::new(markup.delimiter(), marked);
            marked.set_span(markup.span());
            out.extend(toks[at..at + 2].iter().cloned());
            out.extend([TokenTree::Group(marked)]);
            at += 3;
            continue;
        }
        match &toks[at] {
            TokenTree::Group(group) => {
                let mut inner = proc_macro2::Group::new(
                    group.delimiter(),
                    place_inline(group.stream(), loops, owner, code),
                );
                inner.set_span(group.span());
                out.extend([TokenTree::Group(inner)]);
            }
            other => out.extend([other.clone()]),
        }
        at += 1;
    }
    out
}

/// Exactly one parent, optionally preceded by a doctype.
///
/// The parent is a literal element or a single component tag — composition,
/// the block rendering another component as its whole output. A document is
/// the one shape that must stay literal: the doctype prologue belongs to a
/// block whose parent is `<html>`, and a component root dissolves into
/// markup this block cannot see.
fn check_single_root(roots: &[Root], call_site: Span) -> Result<(), Error> {
    let parents: Vec<(String, Span)> = roots
        .iter()
        .filter_map(|r| match r {
            Root::Element(name, span) | Root::Component(name, span) => {
                Some((format!("<{name}>"), *span))
            }
            Root::Fragment(span) => Some(("<>…</>".to_string(), *span)),
            _ => None,
        })
        .collect();

    if let Some((_, span)) = parents.get(1) {
        let names = parents
            .iter()
            .map(|(n, _)| n.clone())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Error {
            span: *span,
            msg: format!(
                "rahti[RAHTI_ONE_ROOT]: `html!` renders a single parent element, and this block has {} \
                 ({names}).\n  Wrap them in one element — `<div>`, `<section>`, `<main>` \
                 — the way a React component returns a single parent.",
                parents.len()
            ),
        });
    }

    if let Some(Root::Loose(span, what)) = roots.iter().find(|r| matches!(r, Root::Loose(..))) {
        return Err(Error {
            span: *span,
            msg: format!(
                "rahti[RAHTI_ONE_ROOT]: {what} sits outside the parent element.\n  \
                 Everything a block renders goes inside its single parent element."
            ),
        });
    }

    if parents.is_empty() {
        return Err(Error {
            span: call_site,
            msg: "rahti[RAHTI_ONE_ROOT]: `html!` is empty — it must render one parent element."
                .into(),
        });
    }

    if roots.iter().any(|r| matches!(r, Root::Doctype))
        && let Some(Root::Component(name, span)) =
            roots.iter().find(|r| matches!(r, Root::Component(..)))
    {
        return Err(Error {
            span: *span,
            msg: format!(
                "rahti[RAHTI_DOCUMENT_ROOT]: a document writes its root element literally, and `<{name}>` is \
                     a component.\n  A root layout's parent element is `<html>` — the \
                     doctype and the document element stay in the layout; components go \
                     inside them."
            ),
        });
    }
    Ok(())
}

/// A block has one scope, so it carries at most one component `<script>`.
///
/// The runtime reads the first script it meets inside a boundary and nothing
/// else: a second would compile, ship, and never run — or, beside a block's
/// markup inside another component, run in that component's place. `children`
/// names the component tag when the block is the children written between its
/// tags.
/// Keep [`TagAttr::OwnScope`] on the spread-carrying elements a script's
/// scope evaluates, and take it off the rest.
///
/// A block without a script renders in the scope of the block around it, so
/// a caller's `bindings` spread below its root still reads the caller's
/// names. Once the block has a script the element reads the block's own, and
/// a caller's value binding there fails in the browser with nothing said at
/// compile time; the mark has the render refuse it instead. Children between
/// component tags read their writer's scope, or their own when they carry a
/// script.
///
/// Where the block's root is an element, the mark becomes
/// [`TagAttr::Carried`] and the spread is added to `carries`, for the
/// root to carry: the runtime evaluates each binding in the caller's scope
/// and hands it to the block as a prop, which the element reads. That needs
/// a spread that is a plain name,
/// which the root can read a second time; children with a script or a
/// fragment root of their own have no such root, and keep the refusal.
/// Mark the root of a block that has a scope of its own as the owner of
/// every native handler on it, a caller's included.
///
/// What a caller writes on a component's tag is a prop. A value spread on
/// the root is one already: the runtime evaluates a root's attributes in the
/// caller's scope and hands each to the block. A native handler is not read
/// that way, so the root carries it as the function prop it is and calls it
/// from a handler the block owns: `onclick={save()}` on the tag is
/// `pp.props.onclick`, and the root runs `pp.props.onclick?.(event)`. A
/// handler the component writes on the same root is last-wins with it, as
/// every spread is.
///
/// `at` is where the root's open tag ended. Returns whether the root has a
/// spread, and so owns its events from now on.
fn settle_root_spread(ops: &mut [Op], at: usize) -> bool {
    let Some(Op::OpenTag(attrs)) = at.checked_sub(1).and_then(|open| ops.get_mut(open)) else {
        return false;
    };
    attrs.retain(|attr| !matches!(attr, TagAttr::OwnsEvents));
    attrs.insert(0, TagAttr::RootProps);
    true
}

fn settle_inner_spreads(ops: &mut [Op], scoped: bool, mut carries: Option<&mut Vec<TokenStream>>) {
    for op in ops {
        match op {
            Op::OpenTag(attrs) if !scoped => {
                attrs.retain(|attr| !matches!(attr, TagAttr::OwnScope));
            }
            Op::OpenTag(attrs) => {
                let Some(carries) = carries.as_deref_mut() else {
                    continue;
                };
                if !matches!(attrs.first(), Some(TagAttr::OwnScope)) {
                    continue;
                }
                let spreads: Vec<&TokenStream> = attrs
                    .iter()
                    .filter_map(|attr| match attr {
                        TagAttr::Spread(expr) => Some(expr),
                        _ => None,
                    })
                    .collect();
                if !spreads.iter().all(|expr| is_plain_name(expr)) {
                    continue;
                }
                for expr in spreads {
                    let written = expr.to_string();
                    if !carries.iter().any(|had| had.to_string() == written) {
                        carries.push(expr.clone());
                    }
                }
                attrs[0] = TagAttr::Carried;
            }
            Op::Component(ComponentCall {
                children: Some(block),
                ..
            }) => {
                // Element-rooted children without a script read this
                // block's scope, so its root serves them too.
                let same_scope = !block.has_script
                    && matches!(block.component_slot, Some((_, _, SlotKind::Element)));
                settle_inner_spreads(
                    &mut block.ops,
                    scoped || block.has_script,
                    carries.as_deref_mut().filter(|_| same_scope),
                );
            }
            _ => {}
        }
    }
}

/// Whether a spread's expression is one name, `bindings`: reading it twice
/// costs nothing and moves nothing.
fn is_plain_name(expr: &TokenStream) -> bool {
    let mut tokens = expr.clone().into_iter();
    matches!(
        (tokens.next(), tokens.next()),
        (Some(TokenTree::Ident(_)), None)
    )
}

fn check_one_component_script(scripts: &[Span], children: Option<&str>) -> Result<(), Error> {
    let Some(second) = scripts.get(1) else {
        return Ok(());
    };
    let block = match children {
        Some(name) => format!("the children of `<{name}>` are one block, and"),
        None => "a block".to_string(),
    };
    Err(Error {
        span: *second,
        msg: format!(
            "rahti[RAHTI_SECOND_SCRIPT]: {block} has {} `<script>`s; a block has one scope \
             and carries one script.\n  Merge them into one `<script>`, or give the second \
             its own block — a `#[component]` whose root element holds it.",
            scripts.len()
        ),
    })
}

/// Children written between a component's tags that carry their own
/// `<script>` are a block of their own, and a block keeps its script inside
/// its single parent.
///
/// With one parent element (or a `<>…</>` fragment) that holds the script,
/// the children are stamped as a boundary and the script is theirs. Beside
/// its markup — `<Shell><div>…</div><script>…</script></Shell>` — or as the
/// only child, the script has no element of its own to belong to: it lands
/// loose inside the receiving component's boundary, where the runtime takes
/// it for that component's script and the component's own state disappears.
fn check_scripted_children(name: &str, roots: &[Root], scripts: &[Span]) -> Result<(), Error> {
    let Some(first) = scripts.first() else {
        return Ok(());
    };
    check_one_component_script(scripts, Some(name))?;
    let held = match roots {
        [Root::Element(tag, _)] => !tag.eq_ignore_ascii_case("script"),
        [Root::Fragment(_)] => true,
        _ => false,
    };
    if held {
        return Ok(());
    }
    let shape = if roots.len() > 1 {
        format!("they have {} roots side by side", roots.len())
    } else {
        "the `<script>` is their only element".to_string()
    };
    Err(Error {
        span: *first,
        msg: format!(
            "rahti[RAHTI_LOOSE_CHILD_SCRIPT]: the children of `<{name}>` carry a `<script>`, \
             and {shape}.\n  Children with a script are a block of their own: they render \
             one parent element, and the `<script>` goes inside it —\n\n      \
             <{name} …>\n          <div>\n              …\n              \
             <script>r##\"…\"##</script>\n          </div>\n      </{name}>\n\n  \
             A `<script>` outside that element would land in `<{name}>`'s own boundary \
             and replace `<{name}>`'s script."
        ),
    })
}

/// What sat between two tokens in the source.
///
/// Only ever asked of tokens that make up one run of text, so this is the
/// whole of what a token stream forgets and the markup needs back.
#[derive(PartialEq)]
enum Gap {
    /// The tokens touch: `100` and `%`.
    None,
    /// Space or tab — something the author typed between two words.
    Space,
    /// A line break, so the gap is the indentation of the markup.
    Newline,
    /// No position information, which is what a tool that expands macros
    /// without the source reports. Words still need separating.
    Unknown,
}

struct Parser {
    toks: Vec<TokenTree>,
    pos: usize,
    /// Span of the last token consumed, so end-of-input errors can point
    /// somewhere useful instead of at the whole macro.
    last: Span,
    /// How many elements deep we are. Nodes seen at 0 are roots.
    depth: usize,
    roots: Vec<Root>,
    component_slot: Option<(usize, usize, SlotKind)>,
    declares_component: bool,
    /// See [`Parsed::root_owns_events`].
    root_owns_events: bool,
    children_at: Option<usize>,
    /// Client `{…}` bindings seen in the block being parsed — text mustaches
    /// and element attribute values. Saved and reset around a component
    /// tag's children, so each [`ChildBlock`] reports only its own.
    client_bindings: usize,
    /// `<script>` elements seen in the block being parsed. Same save/reset
    /// discipline as `client_bindings`.
    scripts: usize,
    /// Where each component `<script>` — a bare one, compiled into the
    /// registry — of the block being parsed opens. A block has one scope and
    /// so at most one; the runtime reads the first it meets and nothing else,
    /// so a second is refused rather than left for it to drop. Same
    /// save/reset discipline as `scripts`.
    component_scripts: Vec<Span>,
    /// The part of `client_bindings` written on the root's own attributes.
    /// Those are the caller's to evaluate, so they are not the block's own
    /// markup; see [`Parser::claim_scriptless_markup`].
    root_attr_bindings: usize,
    /// A non-event attribute of the root element whose value is a client
    /// `{…}` binding, with the root's span: the first one written.
    root_binding: Option<(String, String, Span)>,
    /// The attributes of the tag last read that were written as a braced
    /// `{…}` binding. A quoted value that holds a brace is stored the same
    /// way, and only this tells the two apart.
    tag_bindings: Vec<String>,
    /// Index of the op closing the block's root — `</tag>` or a fragment's
    /// close marker — where a claimed script goes.
    root_close_at: Option<usize>,
    /// A spread sits on an element below the root. What it brings is only
    /// known at render, and may be the caller's `bindings`.
    inner_spread: bool,
    /// How many component tags' children the parser is inside.
    in_children: usize,
    /// The `#[component]` the template is written in, as its root or within
    /// it: what a template written inline in this one is told.
    owner: Option<String>,
    /// Where the open tag of the template's root element ends: the op the
    /// rest of the tag is written into, and how much of it the tag has
    /// already taken. [`Op::CarryProps`] goes there.
    root_carry_at: Option<(usize, usize)>,
    /// See [`Parsed::root_attributes`].
    root_attributes: Option<Vec<String>>,
    /// See [`Parsed::root_element`].
    root_element: Option<(Vec<String>, Vec<String>)>,
    /// See [`Parsed::client_code`].
    client_code: Vec<ClientSource>,
    /// See [`Parsed::nested_code`].
    nested_code: Vec<ClientSource>,
    /// The `pp-for` of each `<template>` being parsed, outermost first.
    loops: Vec<String>,
    /// See [`Parsed::loops`].
    all_loops: Vec<String>,
    /// The number the next scripted child block takes; see
    /// [`ClientSource::block`].
    next_block: usize,
    /// The line of the component tag each scripted child block is written
    /// between, by block number from 1: what its id is made from.
    block_lines: Vec<usize>,
}

impl Parser {
    fn peek(&self) -> Option<&TokenTree> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, n: usize) -> Option<&TokenTree> {
        self.toks.get(self.pos + n)
    }

    fn next(&mut self) -> Option<TokenTree> {
        let tt = self.toks.get(self.pos).cloned();
        if let Some(t) = &tt {
            self.last = t.span();
            self.pos += 1;
        }
        tt
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, Error> {
        Err(Error {
            span: self.peek().map_or(self.last, |t| t.span()),
            msg: msg.into(),
        })
    }

    fn is_punct(&self, n: usize, c: char) -> bool {
        matches!(self.peek_at(n), Some(TokenTree::Punct(p)) if p.as_char() == c)
    }

    /// Read a leading `@inline`, if there is one.
    ///
    /// `html!` writes it in front of a template it finds inside a server
    /// value of its own markup; see [`place_inline`].
    fn inline_directive(&mut self) -> bool {
        let written = self.is_punct(0, '@')
            && matches!(self.peek_at(1), Some(TokenTree::Ident(id)) if id == INLINE_DIRECTIVE);
        if written {
            self.next();
            self.next();
        }
        written
    }

    /// Read a leading `@component "name"` or `@within "name"`, if there is
    /// one.
    ///
    /// Nobody writes these by hand. `#[component]` injects `@component` in
    /// front of the markup the function ends with, so the block knows the
    /// name of the function it was written in, which is the one thing a proc
    /// macro cannot see from the inside; every other template in the
    /// function is told `@within`. `@` opens nothing in the grammar, so a
    /// block that starts with one is unambiguously the attribute talking.
    fn named_directive(&mut self, directive: &str) -> Option<String> {
        if !self.is_punct(0, '@') {
            return None;
        }
        match (self.peek_at(1), self.peek_at(2)) {
            (Some(TokenTree::Ident(id)), Some(TokenTree::Literal(lit))) if id == directive => {
                let name = unquote(&lit.to_string())?;
                self.next();
                self.next();
                self.next();
                Some(name)
            }
            _ => None,
        }
    }

    /// A template is markup written as tokens. One string literal and
    /// nothing else is a whole page of HTML in a string, which no Rust tooling
    /// can read; only a `<script>` or `<style>` body is a raw string.
    fn refuse_string_template(&self) -> Result<(), Error> {
        if let [TokenTree::Literal(lit)] = &self.toks[self.pos..]
            && lit.to_string().starts_with('r')
        {
            return Err(Error {
                span: lit.span(),
                msg: "rahti[RAHTI_TEMPLATE_STRING]: a template is markup written as tokens, not a string: \
                      `html! { <section class=\"page\">\"Hello\"</section> }`.\n  Only a \
                      `<script>` or `<style>` body is a raw string: \
                      `<script>r##\"…\"##</script>`. See \"Templates\" in \
                      docs/conventions/rendering-and-components.md."
                    .into(),
            });
        }
        Ok(())
    }

    /// Consume nodes until end of input or a closing tag.
    fn nodes(&mut self, ops: &mut Vec<Op>) -> Result<(), Error> {
        loop {
            match self.peek() {
                None => return Ok(()),
                // `</` belongs to our caller.
                Some(TokenTree::Punct(p)) if p.as_char() == '<' && self.is_punct(1, '/') => {
                    return Ok(());
                }
                Some(TokenTree::Punct(p)) if p.as_char() == '<' => self.element(ops)?,
                // `@{expr}` — a Rust expression, rendered here.
                Some(TokenTree::Punct(p)) if p.as_char() == '@' && self.brace_at(1) => {
                    self.next(); // '@'
                    let Some(TokenTree::Group(g)) = self.next() else {
                        unreachable!("checked by `brace_at`");
                    };
                    // `@{children}` is where the children render, and where a
                    // root layout's boundary is injected.
                    let children = is_children(&g);
                    let what = if children {
                        "`@{children}`"
                    } else {
                        "`@{expr}`"
                    };
                    self.mark_root(Root::Loose(g.span(), what));
                    if children {
                        self.children_at.get_or_insert(ops.len());
                        ops.push(Op::Children);
                    } else if self.in_children == 0 {
                        // Written in this block's own markup: a template
                        // inside the value renders in this block.
                        let value = place_inline(
                            g.stream(),
                            &self.loops,
                            self.owner.as_deref(),
                            &mut self.nested_code,
                        );
                        ops.push(Op::Text(value));
                    } else {
                        // Between a component's tags the value is handed to
                        // that component, which places it in its own scope.
                        ops.push(Op::Text(g.stream()));
                    }
                }
                // `{expr}` — the client runtime's, copied through untouched.
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    let g = g.clone();
                    let source = binding_source(&g)?;
                    let span = g.span();
                    if let Some(msg) = crate::authoring::binding_mistake(None, &source) {
                        return Err(Error { span, msg });
                    }
                    self.next();
                    self.mark_root(Root::Loose(span, "`{expr}`"));
                    self.client_bindings += 1;
                    self.record_binding(On::Text, None, &source, &g);
                    if may_end_in_dollar(ops) {
                        self.record_dollar_binding(span);
                        ops.push(Op::DollarGuard);
                    }
                    ops.push(Op::Static(escape_text(&source)));
                }
                // A run that is exactly one string literal keeps its contents
                // verbatim: quoting is how you write text the surrounding
                // whitespace rules would otherwise reshape.
                Some(TokenTree::Literal(_)) if self.lone_string() => {
                    let span = self.span_now();
                    let text = self.literal_text()?;
                    refuse_raw_brace(&text, span)?;
                    self.mark_root(Root::Loose(span, "this text"));
                    ops.push(Op::Static(escape_text(&text)));
                }
                Some(_) => self.text(ops)?,
            }
        }
    }

    /// Is the node starting here a single string literal, and nothing else?
    fn lone_string(&self) -> bool {
        let quoted = matches!(self.peek(), Some(TokenTree::Literal(l))
            if l.to_string().starts_with(['"', 'r']));

        quoted && self.ends_text_run(1)
    }

    /// Is the token `n` ahead a `{…}` group?
    fn brace_at(&self, n: usize) -> bool {
        matches!(self.peek_at(n), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace)
    }

    /// Does the braced group `n` ahead open with the spread's `..`?
    ///
    /// Only asked where both a spread and a plain `@{expr}` could stand, so
    /// that each gets the message written for it.
    fn spread_at(&self, n: usize) -> bool {
        let Some(TokenTree::Group(g)) = self.peek_at(n) else {
            return false;
        };
        g.stream()
            .into_iter()
            .take(2)
            .filter(|tt| matches!(tt, TokenTree::Punct(p) if p.as_char() == '.'))
            .count()
            == 2
    }

    /// Does the token `n` ahead close off a run of text?
    fn ends_text_run(&self, n: usize) -> bool {
        match self.peek_at(n) {
            None => true,
            // A bare `@` is text — `@media`, an email address. It only ends a
            // run when it is the one that opens `@{expr}`.
            Some(TokenTree::Punct(p)) => {
                p.as_char() == '<' || (p.as_char() == '@' && self.brace_at(n + 1))
            }
            Some(TokenTree::Group(g)) => g.delimiter() == Delimiter::Brace,
            _ => false,
        }
    }

    /// Text written the way it is in HTML: `<h1>Rahti</h1>`.
    ///
    /// Each token knows its own source text; what a token stream forgets is
    /// the space between them, and that is what [`Parser::gap`] works out
    /// from the positions. Nothing else about the file is needed, so this
    /// keeps working wherever the macro is expanded.
    ///
    /// Whitespace touching the tags follows JSX: a gap holding a newline is
    /// the indentation of the markup and disappears, a gap on one line is a
    /// space the author typed and survives. So `Hello <b>world</b>` keeps its
    /// space, while text sitting on its own line does not pick one up.
    fn text(&mut self, ops: &mut Vec<Op>) -> Result<(), Error> {
        let span = self.span_now();
        let first = self.pos;
        while !self.ends_text_run(0) {
            self.next();
        }
        let last = self.pos - 1;

        let mut text = String::new();
        if self.gap(first.wrapping_sub(1), first) == Gap::Space {
            text.push(' ');
        }
        for i in first..=last {
            if i > first && self.gap(i - 1, i) != Gap::None {
                text.push(' ');
            }
            text.push_str(&token_text(&self.toks[i]));
        }
        if self.gap(last, last + 1) == Gap::Space {
            text.push(' ');
        }

        refuse_raw_brace(&text, span)?;
        self.mark_root(Root::Loose(span, "this text"));
        ops.push(Op::Static(escape_text(&text)));
        Ok(())
    }

    /// What separated two tokens, by index.
    ///
    /// An index outside the block reads as a line break: text at the very
    /// start or end of an `html!` has the macro's own braces beside it, not
    /// anything the author put there.
    fn gap(&self, before: usize, after: usize) -> Gap {
        let (Some(before), Some(after)) = (self.toks.get(before), self.toks.get(after)) else {
            return Gap::Newline;
        };
        let end = before.span().end();
        let start = after.span().start();

        // Lines are numbered from one, so a zero means the expander does not
        // track positions at all.
        if end.line == 0 || start.line == 0 {
            Gap::Unknown
        } else if end.line != start.line {
            Gap::Newline
        } else if start.column > end.column {
            Gap::Space
        } else {
            Gap::None
        }
    }

    /// Note a node that turned out to sit at the top level.
    fn mark_root(&mut self, root: Root) {
        if self.depth == 0 {
            self.roots.push(root);
        }
    }

    fn element(&mut self, ops: &mut Vec<Op>) -> Result<(), Error> {
        let open = self.span_now();
        self.next(); // '<'

        if self.is_punct(0, '!') {
            self.mark_root(Root::Doctype);
            return self.doctype(ops);
        }

        if self.is_punct(0, '>') {
            return self.fragment(ops, open);
        }

        let name = self.tag_name()?;

        // Children are a value, placed with `@{children}`. A bare `<slot>` is
        // the habit of other template languages and is refused with that
        // form; one with attributes is HTML's own element and passes.
        if name == "slot" && (self.is_punct(0, '/') || self.is_punct(0, '>')) {
            return Err(Error {
                span: open,
                msg: "rahti[RAHTI_SLOT]: children are the `children: Html` argument, \
                      placed with `@{children}` where they render — not `<slot />`.\n  \
                      `<section class=\"card\">@{children}</section>`. See \
                      \"Children\" in docs/conventions/rendering-and-components.md."
                    .into(),
            });
        }

        // A capital letter opens a component, exactly as in JSX: no HTML tag
        // starts uppercase, and a custom element must carry a hyphen.
        if name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return self.component(name, open, ops);
        }

        self.mark_root(Root::Element(name.clone(), open));

        // The open tag below lands in `ops` at the current length: the only
        // pushes between here and then come from attribute interpolation,
        // and the first of those flushes exactly this markup.
        let is_root = self.depth == 0 && self.component_slot.is_none();
        if is_root {
            self.component_slot = Some((ops.len(), 1 + name.len(), SlotKind::Element));
        }

        let mut markup = format!("<{name}");
        let bindings_before = self.client_bindings;
        let code_before = self.client_code.len();
        let mut attrs = self.tag_attributes(&name)?;
        if is_root {
            for code in &mut self.client_code[code_before..] {
                code.on_root = true;
            }
        }
        // A bare `<script>` is a component script, compiled ahead of time. One
        // with attributes — a `type`d data block, a `src` — is written as it
        // stands.
        let component_script = name == "script" && attrs.is_empty();
        // What a `<template pp-for="…">` repeats reads its loop variables.
        let looped = (name == "template")
            .then(|| {
                attrs.iter().find_map(|attr| match attr {
                    TagAttr::Literal {
                        name,
                        value: Some(value),
                    } if name == "pp-for" => Some(normalize_newlines(value)),
                    _ => None,
                })
            })
            .flatten();
        if is_root {
            self.root_element = Some((
                attrs
                    .iter()
                    .filter_map(|attr| match attr {
                        TagAttr::Literal { name, .. } | TagAttr::Value { name, .. } => {
                            Some(name.clone())
                        }
                        _ => None,
                    })
                    .collect(),
                attrs
                    .iter()
                    .filter_map(|attr| match attr {
                        TagAttr::Spread(expr) => Some(expr.to_string()),
                        _ => None,
                    })
                    .collect(),
            ));
            // The names a root without a spread is written with are all the
            // props it can have.
            self.root_attributes = (!attrs.iter().any(|attr| matches!(attr, TagAttr::Spread(_))))
                .then(|| {
                    attrs
                        .iter()
                        .filter_map(|attr| match attr {
                            TagAttr::Literal { name, .. } | TagAttr::Value { name, .. } => {
                                Some(name.clone())
                            }
                            _ => None,
                        })
                        .collect()
                });
            self.root_attr_bindings = self.client_bindings - bindings_before;
            self.root_binding = attrs.iter().find_map(|attr| match attr {
                TagAttr::Literal {
                    name: attr_name,
                    value: Some(value),
                } if is_scope_binding(
                    attr_name,
                    value,
                    self.tag_bindings.iter().any(|bound| bound == attr_name),
                ) =>
                {
                    Some((attr_name.clone(), value.clone(), open))
                }
                _ => None,
            });
            self.claim_root_events(&mut attrs);
        } else if attrs.iter().any(|attr| matches!(attr, TagAttr::Spread(_))) {
            self.inner_spread = true;
        }
        // Decided when the template is whole: a script may follow.
        if (!is_root || self.in_children > 0)
            && attrs.iter().any(|attr| matches!(attr, TagAttr::Spread(_)))
        {
            attrs.insert(0, TagAttr::OwnScope);
        }
        emit_attributes(attrs, &mut markup, ops);
        if is_root && self.in_children == 0 {
            self.root_carry_at = Some((ops.len(), markup.len()));
        }

        let void = VOID.contains(&name.as_str());
        let self_closing = self.is_punct(0, '/');

        if self_closing {
            self.next(); // '/'
            if !self.is_punct(0, '>') {
                return self.err("rahti: expected `>` after `/`");
            }
            self.next();
            // HTML5 has no self-closing syntax for non-void tags; the parser
            // would treat `<div />` as an unclosed `<div>`. Emit both tags.
            markup.push('>');
            if !void {
                markup.push_str(&format!("</{name}>"));
            }
            ops.push(Op::Static(markup));
            return Ok(());
        }

        if !self.is_punct(0, '>') {
            return self.err(format!("rahti: expected `>` or `/>` to close `<{name}`"));
        }
        self.next();
        if component_script {
            self.component_scripts.push(open);
            self.component_script(markup, ops)?;
        } else {
            markup.push('>');
            ops.push(Op::Static(markup));
        }

        if void {
            return Ok(());
        }

        if component_script {
            // Written above, body and all.
        } else if RAW_TEXT.contains(&name.as_str()) {
            self.raw_text(&name, ops)?;
        } else {
            self.depth += 1;
            if let Some(directive) = looped {
                self.all_loops.push(directive.clone());
                self.loops.push(directive);
                let nodes = self.nodes(ops);
                self.loops.pop();
                nodes?;
            } else {
                self.nodes(ops)?;
            }
            self.depth -= 1;
        }

        // `</name>`
        if !(self.is_punct(0, '<') && self.is_punct(1, '/')) {
            return Err(Error {
                span: open,
                msg: format!("rahti: `<{name}>` is never closed"),
            });
        }
        self.next();
        self.next();
        let closing = self.tag_name()?;
        if closing != name {
            return Err(Error {
                span: self.last,
                msg: format!("rahti: `<{name}>` is closed by `</{closing}>`"),
            });
        }
        if !self.is_punct(0, '>') {
            return self.err("rahti: expected `>` to finish the closing tag");
        }
        self.next();
        ops.push(Op::Static(format!("</{name}>")));
        if is_root && !RAW_TEXT.contains(&name.as_str()) {
            self.root_close_at = Some(ops.len() - 1);
        }
        Ok(())
    }

    /// The body of a `<script>` or `<style>`, up to its closing tag.
    ///
    /// HTML calls these raw text elements: nothing inside is markup, and
    /// `&lt;` inside a script is a literal `&lt;`. The author writes the
    /// body as one raw string literal, so it arrives exactly as written —
    /// comments, quotes and template literals included — with no `{…}`
    /// binding, which in JavaScript is a block and in CSS is a rule.
    ///
    /// One form *is* interpolated: `@{expr}` inside `<script>` renders the
    /// Rust expression as JavaScript source through `::rahti::RenderJs`, the
    /// script-side counterpart of `Render`. Primitives spell themselves via
    /// `Display`, strings quote themselves as JSON literals, and anything
    /// larger (`Json(&v)`) serialises through `serde_json`. That is the door
    /// page-side data walks through to seed `pp.state(…)` with values known
    /// at render. `@@{` is a literal `@{`. See [`raw_script`].
    ///
    /// `<style>` is copied as written: `@media` and the brace of a
    /// `@keyframes` block are CSS, not Rust.
    fn raw_text(&mut self, name: &str, ops: &mut Vec<Op>) -> Result<(), Error> {
        // A `<script>` that reaches here has attributes: a `type`d data block
        // or a `src`. It is not a component script and gives a block no scope,
        // so it is not counted as one.
        let Some((contents, span)) = self.raw_body(name)? else {
            return Ok(());
        };
        if name == "script" {
            return raw_script(&contents, span, ops);
        }
        ops.push(Op::Static(contents));
        Ok(())
    }

    /// The raw-string body of a `<script>` or `<style>`, up to its closing
    /// tag; `None` for an empty one.
    fn raw_body(&mut self, name: &str) -> Result<Option<(String, Span)>, Error> {
        let first = self.pos;
        while !self.closes_raw_text(name) {
            if self.next().is_none() {
                return self.err(format!("rahti: `<{name}>` is never closed"));
            }
        }
        let body = &self.toks[first..self.pos];
        let contents = match body {
            [] => return Ok(None),
            // `r##"…"##` is the one spelling: two `#`s, so neither a `"` nor
            // a `"#` — `"#fff"`, `querySelector("#id")` — can end the body.
            // More are accepted for the rare body that contains `"##`.
            [TokenTree::Literal(lit)] if raw_hashes(&lit.to_string()) >= 2 => {
                raw_string_contents(&lit.to_string()).map(|c| (c, lit.span()))
            }
            _ => None,
        };
        let Some((contents, span)) = contents else {
            return Err(Error {
                span: body[0].span(),
                msg: format!(
                    "rahti[RAHTI_SCRIPT_BODY]: a `<{name}>` body is one raw string with two `#`s: \
                     `<{name}>r##\"…\"##</{name}>`.\n  It reaches the browser exactly as \
                     written — quotes, `\"#fff\"`, template literals and comments included — \
                     and `@{{expr}}` inside a `<script>` is still interpolated. Only a body \
                     that contains `\"##` needs a third `#`."
                ),
            });
        };
        Ok(Some((contents, span)))
    }

    /// A component script, compiled ahead of time and registered: the page
    /// carries only `<script pp-script="key" pp-data="[…]"></script>`. The
    /// browser skips an empty inline script before any CSP check, and the
    /// runtime runs the registered function with the `@{…}` values from
    /// `pp-data`, in order, as `__pp_server`.
    fn component_script(&mut self, mut markup: String, ops: &mut Vec<Op>) -> Result<(), Error> {
        self.scripts += 1;
        let Some((body, span)) = self.raw_body("script")? else {
            markup.push('>');
            ops.push(Op::Static(markup));
            return Ok(());
        };
        let mut source = String::new();
        let mut values = Vec::new();
        for segment in script_segments(&body, span)? {
            match segment {
                ScriptSegment::Text(text) => source.push_str(&text),
                ScriptSegment::Value(expr) => {
                    source.push_str(&format!("__pp_server[{}]", values.len()));
                    values.push(expr);
                }
            }
        }
        let source = normalize_newlines(&source);
        if source.trim().is_empty() {
            markup.push('>');
            ops.push(Op::Static(markup));
            return Ok(());
        }

        let key = format!("s{:016x}", fnv1a64(&source));
        markup.push_str(&format!(" {SCRIPT_ATTR}=\"{key}\""));
        ops.push(Op::Static(markup));
        if !values.is_empty() {
            ops.push(Op::ScriptData(values));
        }
        ops.push(Op::Static(">".into()));
        self.client_code.push(ClientSource {
            kind: ClientKind::Script,
            key,
            source,
            span,
            tokens: None,
            loops: self.loops.clone(),
            foreign: false,
            block: 0,
            own_scope: false,
            on_root: false,
            attribute: None,
            element: None,
            component: None,
            in_children: self.in_children > 0,
            children_depth: self.in_children,
        });
        Ok(())
    }

    /// Record a `{…}` binding written in this block: an `on…` attribute's is
    /// a handler, a `{...object}` spread's is the object after its `...`, and
    /// any other is an expression. The key is the source the runtime reads back off the
    /// page.
    fn record_binding(
        &mut self,
        on: On<'_>,
        attr: Option<&str>,
        source: &str,
        group: &proc_macro2::Group,
    ) {
        let inner = source
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
            .unwrap_or(source)
            .trim();
        let (kind, code) = match attr {
            Some(name) if is_native_event_name(name) => (ClientKind::Handler, inner),
            Some(CLIENT_SPREAD_ATTR) => (
                ClientKind::Expression,
                inner.strip_prefix("...").unwrap_or(inner).trim(),
            ),
            _ => (ClientKind::Expression, inner),
        };
        let code = normalize_newlines(code);
        self.client_code.push(ClientSource {
            kind,
            key: code.clone(),
            source: code,
            span: group.span(),
            tokens: Some(group.stream()),
            loops: self.loops.clone(),
            foreign: false,
            block: 0,
            own_scope: false,
            on_root: false,
            attribute: attr.map(str::to_string),
            element: match on {
                On::Element(tag) => Some(tag.to_string()),
                _ => None,
            },
            component: match on {
                On::Component(name) => Some(name.to_string()),
                _ => None,
            },
            in_children: self.in_children > 0,
            children_depth: self.in_children,
        });
    }

    /// Register the `"$"` binding [`Op::DollarGuard`] may write, so it is
    /// client code this page can run like any other.
    fn record_dollar_binding(&mut self, span: Span) {
        let dollar = TokenTree::Literal(proc_macro2::Literal::string("$"));
        let mut group = proc_macro2::Group::new(Delimiter::Brace, TokenStream::from(dollar));
        group.set_span(span);
        self.record_binding(On::Text, None, "\"$\"", &group);
    }

    /// Are we sitting on the `</script>` that ends the body?
    fn closes_raw_text(&self, name: &str) -> bool {
        self.is_punct(0, '<')
            && self.is_punct(1, '/')
            && matches!(self.peek_at(2), Some(TokenTree::Ident(id)) if *id == name)
    }

    /// `<!DOCTYPE html>` and friends. Emitted verbatim, words space-separated.
    fn doctype(&mut self, ops: &mut Vec<Op>) -> Result<(), Error> {
        self.next(); // '!'
        let mut words = Vec::new();
        loop {
            match self.next() {
                Some(TokenTree::Punct(p)) if p.as_char() == '>' => break,
                Some(TokenTree::Ident(id)) => words.push(id.to_string()),
                Some(TokenTree::Literal(l)) => words.push(l.to_string()),
                Some(_) => return self.err("rahti: unexpected token in doctype"),
                None => return self.err("rahti: unterminated doctype — expected `>`"),
            }
        }
        ops.push(Op::Static(format!("<!{}>", words.join(" "))));
        Ok(())
    }

    /// `<> … </>` — a fragment: several roots for one block.
    ///
    /// JSX's answer to a block that renders siblings. It ships as the
    /// comment pair in [`FRAGMENT_OPEN`]/[`FRAGMENT_CLOSE`] — legal in every
    /// content context, so a fragment of `<tr>`s or `<li>`s survives the
    /// browser's parser. At mount the runtime turns the pair into a live
    /// layout-invisible boundary: that is where the block's name lands, its
    /// scripts live, and its re-renders happen, while the siblings sit in
    /// the parent's layout as if nothing held them.
    ///
    /// A fragment is a *root* — of an `html!` block, or of the children
    /// between a component's tags. Anywhere deeper, siblings need no wrapper
    /// at all, so the form is refused.
    fn fragment(&mut self, ops: &mut Vec<Op>, open: Span) -> Result<(), Error> {
        if self.depth > 0 {
            return Err(Error {
                span: open,
                msg: "rahti[RAHTI_FRAGMENT]: `<>` opens a fragment, and a fragment is a block's root.\n  \
                      Inside an element, siblings need no wrapper — write them directly.\n  \
                      For a literal less-than sign in text, write `&lt;`."
                    .into(),
            });
        }
        self.next(); // '>'
        self.mark_root(Root::Fragment(open));

        let is_root = self.component_slot.is_none();
        if is_root {
            self.component_slot = Some((ops.len(), FRAGMENT_NAME_AT, SlotKind::Fragment));
        }
        ops.push(Op::Static(FRAGMENT_OPEN.to_string()));

        self.depth += 1;
        self.nodes(ops)?;
        self.depth -= 1;

        // `</>`
        if !(self.is_punct(0, '<') && self.is_punct(1, '/') && self.is_punct(2, '>')) {
            return Err(Error {
                span: open,
                msg: "rahti: `<>` is never closed — expected `</>`".into(),
            });
        }
        self.next();
        self.next();
        self.next();
        ops.push(Op::Static(FRAGMENT_CLOSE.to_string()));
        if is_root {
            self.root_close_at = Some(ops.len() - 1);
        }
        Ok(())
    }

    /// `<Card title="…" count=@{n}>…</Card>` — a component call.
    ///
    /// The tag names a `#[component]` function; props name its parameters.
    /// Children, when the tag has any, are parsed as a block of their own —
    /// the same block an inline `html! { … }` child argument is — and
    /// become the `children` argument. A self-closing tag passes no
    /// `children` at all, which is the shape for a component that declares
    /// none.
    fn component(&mut self, name: String, open: Span, ops: &mut Vec<Op>) -> Result<(), Error> {
        let name_span = self.last;
        if name.contains('-') {
            return Err(Error {
                span: name_span,
                msg: format!(
                    "rahti: `<{name}>` starts with a capital but carries a `-`.\n  \
                     A component is a PascalCase Rust identifier; a custom element is \
                     lowercase."
                ),
            });
        }
        self.mark_root(Root::Component(name.clone(), open));
        let ident = proc_macro2::Ident::new(&name, name_span);
        let (props, bindings) = self.component_props(&name)?;

        if self.is_punct(0, '/') {
            self.next(); // '/'
            if !self.is_punct(0, '>') {
                return self.err("rahti: expected `>` after `/`");
            }
            self.next();
            ops.push(Op::Component(ComponentCall {
                name: ident,
                props,
                bindings,
                children: None,
            }));
            return Ok(());
        }

        if !self.is_punct(0, '>') {
            return self.err(format!("rahti: expected `>` or `/>` to close `<{name}`"));
        }
        self.next();

        // The children are a fresh block: their own roots, their own name
        // position. Save this block's bookkeeping and hand the parser a clean
        // slate, the way a nested `html! { … }` would have started with one.
        let outer_roots = std::mem::take(&mut self.roots);
        let outer_slot = self.component_slot.take();
        let outer_declares = std::mem::replace(&mut self.declares_component, false);
        let outer_owns_events = std::mem::replace(&mut self.root_owns_events, false);
        let outer_children_at = self.children_at.take();
        let outer_depth = std::mem::replace(&mut self.depth, 0);
        let outer_bindings = std::mem::replace(&mut self.client_bindings, 0);
        let outer_scripts = std::mem::replace(&mut self.scripts, 0);
        let outer_component_scripts = std::mem::take(&mut self.component_scripts);
        let outer_root_attr_bindings = std::mem::replace(&mut self.root_attr_bindings, 0);
        let outer_root_binding = self.root_binding.take();
        let outer_root_close_at = self.root_close_at.take();
        let outer_inner_spread = std::mem::replace(&mut self.inner_spread, false);
        let outer_root_attributes = self.root_attributes.take();
        let outer_root_element = self.root_element.take();

        let mut child_ops = Vec::new();
        let first_child_code = self.client_code.len();
        self.in_children += 1;
        let children = self.nodes(&mut child_ops);
        self.in_children -= 1;
        // Fragment-rooted children read the component's scope, not this
        // block's: their names are not this block's names.
        let mut child_reads = Vec::new();
        let mut child_block = 0;
        if matches!(self.roots.as_slice(), [Root::Fragment(..)]) {
            let depth = self.in_children + 1;
            for code in &mut self.client_code[first_child_code..] {
                code.foreign = true;
                if code.children_depth == depth && code.kind != ClientKind::Script {
                    child_reads.push(code.clone());
                }
            }
        } else if self.scripts > 0 {
            // Children that carry a `<script>` are a block with a scope of
            // their own. A deeper one was numbered when it closed, so what is
            // still unnumbered here is this child block's own code.
            let block = self.next_block;
            self.next_block += 1;
            self.block_lines.push(open.start().line);
            child_block = block;
            for code in &mut self.client_code[first_child_code..] {
                if code.block == 0 {
                    code.block = block;
                    code.own_scope = true;
                }
            }
        }

        let child_slot = self.component_slot;
        let child_declares = self.declares_component;
        let child_owns_events = self.root_owns_events;
        // A deeper component tag inside these children saved and reset the
        // counters around its own child block, so what is left here counts
        // this block's markup alone.
        let child_bindings = self.client_bindings;
        let child_scripts = self.scripts;
        let single_root = matches!(
            self.roots.as_slice(),
            [Root::Element(..)] | [Root::Fragment(..)]
        );
        let child_client_code = self.client_code.len() > first_child_code;
        let child_roots = std::mem::take(&mut self.roots);
        let child_component_scripts = std::mem::take(&mut self.component_scripts);

        self.roots = outer_roots;
        self.component_slot = outer_slot;
        self.declares_component = outer_declares;
        self.root_owns_events = outer_owns_events;
        self.children_at = outer_children_at;
        self.depth = outer_depth;
        self.client_bindings = outer_bindings;
        self.scripts = outer_scripts;
        self.component_scripts = outer_component_scripts;
        self.root_attr_bindings = outer_root_attr_bindings;
        self.root_binding = outer_root_binding;
        self.root_close_at = outer_root_close_at;
        self.inner_spread = outer_inner_spread;
        self.root_attributes = outer_root_attributes;
        self.root_element = outer_root_element;
        children?;
        if !child_declares {
            check_scripted_children(&name, &child_roots, &child_component_scripts)?;
        }

        if !(self.is_punct(0, '<') && self.is_punct(1, '/')) {
            return Err(Error {
                span: open,
                msg: format!("rahti: `<{name}>` is never closed"),
            });
        }
        self.next();
        self.next();
        let closing = self.tag_name()?;
        if closing != name {
            return Err(Error {
                span: self.last,
                msg: format!("rahti: `<{name}>` is closed by `</{closing}>`"),
            });
        }
        if !self.is_punct(0, '>') {
            return self.err("rahti: expected `>` to finish the closing tag");
        }
        self.next();

        ops.push(Op::Component(ComponentCall {
            name: ident,
            props,
            bindings,
            children: Some(ChildBlock {
                ops: child_ops,
                component_slot: if single_root { child_slot } else { None },
                declares_component: child_declares,
                has_bindings: child_bindings > 0,
                has_script: child_scripts > 0,
                root_owns_events: child_owns_events && single_root,
                has_client_code: child_client_code,
                owned: false,
                reads: child_reads,
                block: child_block,
            }),
        }));
        Ok(())
    }

    /// The props of a component tag, in written order.
    ///
    /// A prop value is a Rust expression: a literal as written (`title="…"`,
    /// `count=3`), or `@{expr}`. A bare prop is JSX's boolean shorthand —
    /// `<Card wide>` passes `wide: true`.
    ///
    /// A `{…}` value is the client runtime's, and is kept as source rather
    /// than evaluated: it comes back in the second return value and reaches
    /// the component as a `bindings` entry. See [`ComponentCall::bindings`].
    #[allow(clippy::type_complexity)]
    fn component_props(
        &mut self,
        name: &str,
    ) -> Result<
        (
            Vec<(proc_macro2::Ident, TokenStream)>,
            Vec<(String, String)>,
        ),
        Error,
    > {
        let mut props = Vec::new();
        let mut bindings = Vec::new();
        loop {
            if self.peek().is_none() {
                return self.err(format!(
                    "rahti: unterminated `<{name}` — expected `>` or `/>`"
                ));
            }
            if self.is_punct(0, '>') || (self.is_punct(0, '/') && self.is_punct(1, '>')) {
                return Ok((props, bindings));
            }

            // A spread is for elements, where a name is just markup. A
            // component's props are typed parameters, and an attribute set
            // has no way to know which of them it is filling.
            if self.is_punct(0, '@') && self.brace_at(1) && self.spread_at(1) {
                return self.err(format!(
                    "rahti[RAHTI_SPREAD_ON_COMPONENT]: `@{{..attrs}}` spreads attributes onto an element, and `<{name}>` \
                     is a component.\n  A component's props are its parameters, so they are \
                     named: `<{name} class=\"…\" />`. To forward a set of attributes, give \
                     `{name}` an `attrs: ::rahti::Attrs` prop, pass it by name, and spread it \
                     onto the element `{name}` renders."
                ));
            }

            // `{...object}` has no element to write attributes on here, and
            // a component's client props are checked by name.
            if self.brace_at(0) {
                return self.err(format!(
                    "rahti[RAHTI_SPREAD_ON_COMPONENT]: `{{...object}}` spreads a JavaScript object onto an element, and \
                     `<{name}>` is a component.\n  Pass the object as one named prop, \
                     `<{name} rest={{object}} />`, and spread it where `{name}` wants it: \
                     `<div {{...pp.props.rest}}>`."
                ));
            }

            let prop = match self.next() {
                Some(TokenTree::Ident(id)) => id,
                Some(other) => {
                    return Err(Error {
                        span: other.span(),
                        msg: format!(
                            "rahti: expected a prop name on `<{name}`.\n  \
                             A prop names a parameter of `{name}`, so it is a Rust \
                             identifier."
                        ),
                    });
                }
                None => unreachable!("checked by the peek above"),
            };
            // `for="…"`, written as HTML writes it, fills the parameter Rust
            // spells `r#for`. The raw spelling belongs to the declaration.
            if let Some(plain) = prop.to_string().strip_prefix("r#") {
                return Err(Error {
                    span: prop.span(),
                    msg: crate::authoring::raw_prop_name(name, plain),
                });
            }
            let prop = raw_if_keyword(prop);
            let mut html_name = prop.to_string().trim_start_matches("r#").to_string();
            let attribute_name = self.is_punct(0, '-') || self.is_punct(0, ':');
            while self.is_punct(0, '-') || self.is_punct(0, ':') {
                let separator = if self.is_punct(0, '-') { '-' } else { ':' };
                self.next();
                let part = match self.next() {
                    Some(TokenTree::Ident(id)) => id.to_string(),
                    Some(TokenTree::Literal(literal)) => literal.to_string(),
                    _ => return self.err(format!("rahti: expected a name after `{separator}`")),
                };
                html_name.push(separator);
                html_name.push_str(&part);
            }
            // A JSX name or a directive that does not exist is as wrong on a
            // component tag as on an element.
            if let Some(msg) = crate::authoring::attribute_mistake(name, &html_name) {
                return Err(Error {
                    span: prop.span(),
                    msg,
                });
            }
            if attribute_name {
                // Bound attributes are entries in `Bindings`, not Rust fields.
                // Static values still name a typed parameter and need `attrs`.
                if !(self.is_punct(0, '=') && self.brace_at(1)) {
                    return self.err(format!(
                        "rahti[RAHTI_COMPONENT_ATTRIBUTE]: `{html_name}` on `<{name}>` is an HTML attribute, not a Rust \
                         parameter. Write `{html_name}={{expression}}` for a client binding, \
                         or pass static attributes through the component's `attrs` prop."
                    ));
                }
            }

            if !self.is_punct(0, '=') {
                // `<Card wide>` — JSX's boolean shorthand.
                props.push((prop, quote::quote! { true }));
                continue;
            }
            self.next(); // '='

            match self.peek().cloned() {
                Some(TokenTree::Literal(lit)) => {
                    let html_name = prop.to_string().trim_start_matches("r#").to_string();
                    if is_native_event_name(&html_name) {
                        return Err(Error {
                            span: lit.span(),
                            msg: crate::authoring::handler_as_text(&html_name),
                        });
                    }
                    self.next();
                    props.push((prop, TokenTree::Literal(lit).into()));
                }
                // `@{expr}` — parenthesised, so the expression stays one value.
                Some(TokenTree::Punct(p)) if p.as_char() == '@' && self.brace_at(1) => {
                    self.next(); // '@'
                    let Some(TokenTree::Group(g)) = self.next() else {
                        unreachable!("checked by `brace_at`");
                    };
                    let mut value = proc_macro2::Group::new(Delimiter::Parenthesis, g.stream());
                    value.set_span(g.span());
                    props.push((prop, TokenTree::Group(value).into()));
                }
                // `{expr}` — the client runtime's. Kept as the source the
                // author wrote, for the component to put back on an element.
                //
                // Handed over without the braces, unlike an element's
                // attribute: those go straight into markup, where the braces
                // are what the runtime looks for, while a component receives
                // an expression and chooses where it lands.
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    self.next();
                    // The expression lands on the component's root, which the
                    // runtime evaluates in the scope that wrote the tag — so
                    // it is this block's binding, the same as one written on
                    // an element. Uncounted, `<Card><Input value={q} /></Card>`
                    // passes for static children and loses its owner.
                    self.client_bindings += 1;
                    let source = binding_source(&g)?;
                    if let Some(msg) = crate::authoring::binding_mistake(Some(&html_name), &source)
                    {
                        return Err(Error {
                            span: g.span(),
                            msg,
                        });
                    }
                    let expr = source
                        .strip_prefix('{')
                        .and_then(|rest| rest.strip_suffix('}'))
                        .unwrap_or(&source)
                        .trim()
                        .to_string();
                    self.record_binding(On::Component(name), Some(&html_name), &source, &g);
                    bindings.push((html_name, expr));
                }
                _ => {
                    return self.err(format!(
                        "rahti: `{prop}` needs a value: a literal, `{{expr}}` or `@{{expr}}`"
                    ));
                }
            }
        }
    }

    /// Note whether the root element handles its own events.
    ///
    /// A handler written literally on the tag — `onsubmit={save(event)}` — is
    /// this block's source, so the block owns
    /// it. A caller's handler can only arrive at runtime, through a spread of
    /// its `Bindings` (an `on…=@{expr}` is refused while parsing). A spread
    /// beside an owned handler is marked, so the open tag built at runtime
    /// refuses a handler the spread brings (see
    /// `rahti::AttrList::own_events`); on the root of a whole block the mark
    /// becomes [`TagAttr::RootProps`], which takes that handler as a prop
    /// (see [`settle_root_spread`]).
    fn claim_root_events(&mut self, attrs: &mut Vec<TagAttr>) {
        let owns = attrs.iter().any(
            |attr| matches!(attr, TagAttr::Literal { name, .. } if is_native_event_name(name)),
        );
        if !owns {
            return;
        }
        self.root_owns_events = true;
        if attrs.iter().any(|attr| matches!(attr, TagAttr::Spread(_))) {
            attrs.insert(0, TagAttr::OwnsEvents);
        }
    }

    /// Refuse a client binding a component wrote on its own root element.
    ///
    /// The client runtime evaluates a component root's attributes in the
    /// CALLER's scope — that is where the caller's forwarded `bindings`
    /// belong — so `<section hidden={!open}>` in a component reads the
    /// caller's `open`, never the component's own state or `pp.props`, and
    /// renders a wrong value with no error. Handlers are the exception, owned
    /// through `pp-event-owner` (see [`Parser::claim_root_events`]).
    fn reject_root_binding(&self) -> Result<(), Error> {
        let Some((name, value, span)) = &self.root_binding else {
            return Ok(());
        };
        Err(Error {
            span: *span,
            msg: format!(
                "rahti[RAHTI_ROOT_BINDING]: this component binds `{name}={value}` on its own root element.\n  \
                 The client runtime evaluates a component root's attributes in the \
                 caller's scope, so this cannot read the component's own state or \
                 `pp.props`. Bind an element inside the root, or let the caller pass \
                 it: `<Component {name}={{…}}>` arrives in `bindings` for the root."
            ),
        })
    }

    /// Give a script-less component that has bindings of its own a
    /// `<script>`.
    ///
    /// The client runtime compiles a boundary without a script in its
    /// PARENT's scope: that is what lets a hand-written as-child boundary in
    /// a parent's `pp-for` bake the loop variable in. A component's own
    /// markup is its own, though — `<p>{pp.props.label}</p>` must read this
    /// component's props — so an empty script is written before the root's
    /// closing tag, and the runtime compiles the block in its own scope.
    ///
    /// Counted: client bindings in the block's markup below the root. Not
    /// counted: the root's attributes (the caller's, see
    /// [`Parser::reject_root_binding`]), children between component tags (a
    /// block of their own), and anything a spread below the root brings at
    /// render — which may be the caller's `bindings`, so a block with such a
    /// spread keeps the runtime's rule.
    ///
    /// Returns whether the block was given that script, and with it a scope
    /// of its own.
    fn claim_scriptless_markup(&self, ops: &mut Vec<Op>) -> bool {
        if self.scripts > 0 || self.inner_spread {
            return false;
        }
        if self.client_bindings <= self.root_attr_bindings {
            return false;
        }
        let Some(at) = self.root_close_at else {
            return false;
        };
        ops.insert(at, Op::Static("<script></script>".into()));
        true
    }

    /// Everything between the tag name and the `>`, in written order.
    ///
    /// Collected before any of it is emitted, because one attribute decides
    /// how all of them are written: a `@{..spread}` anywhere in the tag means
    /// the open tag is assembled at runtime. See [`emit_attributes`].
    fn tag_attributes(&mut self, tag: &str) -> Result<Vec<TagAttr>, Error> {
        let mut attrs = Vec::new();
        self.tag_bindings.clear();

        loop {
            if self.peek().is_none() {
                return self.err("rahti: unterminated tag — expected `>` or `/>`");
            }
            if self.is_punct(0, '>') || (self.is_punct(0, '/') && self.is_punct(1, '>')) {
                return Ok(attrs);
            }

            // `@{..expr}` — a spread, which stands where a name would.
            if self.is_punct(0, '@') && self.brace_at(1) {
                let span = self.span_now();
                self.next(); // '@'
                let Some(TokenTree::Group(g)) = self.next() else {
                    unreachable!("checked by `brace_at`");
                };
                attrs.push(TagAttr::Spread(spread_expr(&g, span)?));
                continue;
            }

            // `{...object}` — the client spread, which stands where a name
            // would too. It is served as the `pp-spread` attribute the
            // runtime spreads from; an author never writes that name.
            if self.brace_at(0) {
                let Some(TokenTree::Group(g)) = self.next() else {
                    unreachable!("checked by `brace_at`");
                };
                let source = client_spread_source(&g)?;
                if attrs.iter().any(
                    |attr| matches!(attr, TagAttr::Literal { name, .. } if name == CLIENT_SPREAD_ATTR),
                ) {
                    return Err(Error {
                        span: g.span(),
                        msg: format!(
                            "rahti[RAHTI_SPREAD_SYNTAX]: `<{tag}>` spreads twice, and an element takes one \
                             `{{...object}}`.\n  Merge the objects in the script and spread the \
                             result: `const all = {{ ...first, ...second }};`."
                        ),
                    });
                }
                if let Some(msg) =
                    crate::authoring::binding_mistake(Some(CLIENT_SPREAD_ATTR), &source)
                {
                    return Err(Error {
                        span: g.span(),
                        msg,
                    });
                }
                self.client_bindings += 1;
                self.record_binding(On::Element(tag), Some(CLIENT_SPREAD_ATTR), &source, &g);
                self.tag_bindings.push(CLIENT_SPREAD_ATTR.to_string());
                attrs.push(TagAttr::Literal {
                    name: CLIENT_SPREAD_ATTR.to_string(),
                    value: Some(source),
                });
                continue;
            }

            let name_span = self.span_now();
            let name = self.attr_name()?;
            if name == COMPONENT_ATTR {
                self.declares_component = true;
            }
            if let Some(msg) = crate::authoring::attribute_mistake(tag, &name) {
                return Err(Error {
                    span: name_span,
                    msg,
                });
            }

            if !self.is_punct(0, '=') {
                // Boolean attribute: `<input required>`.
                attrs.push(TagAttr::Literal { name, value: None });
                continue;
            }
            self.next(); // '='

            match self.peek().cloned() {
                Some(TokenTree::Literal(_)) => {
                    let span = self.span_now();
                    let value = self.literal_text()?;
                    if is_native_event_name(&name) {
                        return Err(Error {
                            span,
                            msg: crate::authoring::handler_as_text(&name),
                        });
                    }
                    if value.contains("@{") {
                        return Err(Error {
                            span,
                            msg: crate::authoring::server_value_in_text(&name),
                        });
                    }
                    refuse_raw_brace(&value, span)?;
                    if name == "pp-for"
                        && let Some(collection) = loop_collection(&value)
                    {
                        self.client_code.push(ClientSource {
                            kind: ClientKind::Expression,
                            key: collection.clone(),
                            source: collection,
                            span,
                            tokens: None,
                            loops: self.loops.clone(),
                            foreign: false,
                            block: 0,
                            own_scope: false,
                            on_root: false,
                            attribute: None,
                            element: None,
                            component: None,
                            in_children: self.in_children > 0,
                            children_depth: self.in_children,
                        });
                    }
                    if name == COMPONENT_ATTR && !crate::is_valid_js_identifier(&value) {
                        return Err(Error {
                            span,
                            msg: format!(
                                "rahti: `{COMPONENT_ATTR}=\"{value}\"` is not a valid JavaScript \
                                 identifier, and the client runtime binds it as a variable \
                                 name.\n  Use letters, digits, `_` and `$`, starting with a \
                                 letter, `_` or `$` — `{}` would work.",
                                suggest_identifier(&value)
                            ),
                        });
                    }
                    attrs.push(TagAttr::Literal {
                        name,
                        value: Some(value),
                    });
                }
                // `@{expr}` — a Rust expression. Whether it produces an
                // attribute at all is the value's to say, so the name travels
                // with it.
                Some(TokenTree::Punct(p)) if p.as_char() == '@' && self.brace_at(1) => {
                    if is_native_event_name(&name) {
                        return Err(Error {
                            span: p.span(),
                            msg: crate::authoring::server_value_as_handler(&name),
                        });
                    }
                    self.next(); // '@'
                    let Some(TokenTree::Group(g)) = self.next() else {
                        unreachable!("checked by `brace_at`");
                    };
                    let boolean = is_boolean_attribute(&name);
                    attrs.push(TagAttr::Value {
                        name,
                        expr: g.stream(),
                        boolean,
                    });
                }
                // `{expr}` — the client runtime binds this attribute.
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    let source = binding_source(&g)?;
                    if let Some(msg) = crate::authoring::binding_mistake(Some(&name), &source) {
                        return Err(Error {
                            span: g.span(),
                            msg,
                        });
                    }
                    self.next();
                    self.client_bindings += 1;
                    self.record_binding(On::Element(tag), Some(&name), &source, &g);
                    self.tag_bindings.push(name.clone());
                    attrs.push(TagAttr::Literal {
                        name,
                        value: Some(source),
                    });
                }
                _ => {
                    return self.err(format!(
                        "rahti: `{name}` needs a string literal, `{{expr}}` or `@{{expr}}` as \
                         its value"
                    ));
                }
            }
        }
    }

    /// `div`, `my-element` — idents joined by `-`.
    fn tag_name(&mut self) -> Result<String, Error> {
        let mut name = match self.next() {
            Some(TokenTree::Ident(id)) => id.to_string(),
            // A `<` always opens a tag, exactly as in HTML, so text that
            // needs the character has to spell it out.
            _ => {
                return self.err(
                    "rahti: expected a tag name after `<`.\n  \
                     Write `&lt;` for a less-than sign in text.",
                );
            }
        };
        // `-` joins custom-element names; `.` joins a context provider's,
        // `<themecontext.provider value={theme}>`, the tag PulsePoint reads
        // as `ThemeContext`'s provider.
        while self.is_punct(0, '-') || self.is_punct(0, '.') {
            let joiner = if self.is_punct(0, '-') { '-' } else { '.' };
            self.next();
            match self.next() {
                Some(TokenTree::Ident(id)) => {
                    name.push(joiner);
                    name.push_str(&id.to_string());
                }
                _ => return self.err(format!("rahti: expected a name after `{joiner}`")),
            }
        }
        Ok(name)
    }

    /// `class`, `http-equiv`, `xlink:href`, `xml:space` — idents joined by
    /// `-` or `:`.
    ///
    /// Two things a tag name does not need. `data-*` and `aria-*` may end in
    /// digits (`aria-level-2`), which arrive as literals rather than idents.
    /// And a `:` separates a namespace prefix from the attribute under it,
    /// which is how SVG carries `xlink:href` and how an icon exported from a
    /// drawing program carries `xml:space`.
    fn attr_name(&mut self) -> Result<String, Error> {
        let mut name = match self.next() {
            Some(TokenTree::Ident(id)) => id.to_string(),
            Some(other) => {
                return Err(Error {
                    span: other.span(),
                    msg: "rahti: expected an attribute name".into(),
                });
            }
            None => return self.err("rahti: expected an attribute name"),
        };
        while self.is_punct(0, '-') || self.is_punct(0, ':') {
            let separator = if self.is_punct(0, '-') { '-' } else { ':' };
            self.next();
            match self.next() {
                Some(TokenTree::Ident(id)) => {
                    name.push(separator);
                    name.push_str(&id.to_string());
                }
                Some(TokenTree::Literal(l)) => {
                    name.push(separator);
                    name.push_str(&l.to_string());
                }
                _ => {
                    return self.err(format!("rahti: expected a name after `{separator}`"));
                }
            }
        }
        Ok(name)
    }

    /// The value of a literal token: string contents unescaped, anything
    /// else (numbers, `true`) rendered as written.
    fn literal_text(&mut self) -> Result<String, Error> {
        let lit = match self.next() {
            Some(TokenTree::Literal(l)) => l,
            _ => return self.err("rahti: expected a literal"),
        };
        let repr = lit.to_string();
        Ok(unquote(&repr).unwrap_or(repr))
    }

    fn span_now(&self) -> Span {
        self.peek().map_or(self.last, |t| t.span())
    }
}

// --------------------------------------------------------------- attributes

/// Turn a tag's attributes into writes.
///
/// Two ways, and which one is used is decided by whether a spread was written.
///
/// Without one, every attribute goes where it always went: names and literal
/// values fold into `markup`, which becomes a single `push_str`, and only an
/// `@{…}` survives as an op. The one change from writing the whole thing
/// statically is that a dynamic attribute takes its name with it, since the
/// value is what decides whether the attribute exists.
///
/// With one, the tag is built at runtime through an `AttrList`. That is what a
/// spread needs to mean what it means: writing `class` twice and leaving the
/// browser to take the first would make `<svg class="a" @{..attrs}>` ignore
/// the spread, which is the opposite of what the same line does in JSX. Only
/// tags that carry a spread pay for it.
fn emit_attributes(attrs: Vec<TagAttr>, markup: &mut String, ops: &mut Vec<Op>) {
    if !attrs.iter().any(|a| matches!(a, TagAttr::Spread(_))) {
        for attr in attrs {
            match attr {
                TagAttr::Literal { name, value } => {
                    markup.push(' ');
                    if is_native_event_name(&name) {
                        markup.push_str("pp-");
                    }
                    markup.push_str(&name);
                    if let Some(value) = value {
                        markup.push_str("=\"");
                        markup.push_str(&escape_attr(&value));
                        markup.push('"');
                    }
                }
                TagAttr::Value {
                    name,
                    expr,
                    boolean,
                } => {
                    ops.push(Op::Static(std::mem::take(markup)));
                    ops.push(Op::Attr {
                        name: format!(" {name}"),
                        expr,
                        boolean,
                    });
                }
                TagAttr::Spread(_) => unreachable!("checked above"),
                // Only put in a list that carries a spread.
                TagAttr::OwnsEvents | TagAttr::OwnScope | TagAttr::Carried | TagAttr::RootProps => {
                }
            }
        }
        return;
    }

    // The tag name is already in `markup`, and it stays static: a spread
    // cannot rename an element, and the block's `pp-component` is written
    // into this same chunk.
    ops.push(Op::Static(std::mem::take(markup)));
    ops.push(Op::OpenTag(attrs));
}

/// The attribute a client spread is served as. The runtime spreads the
/// object after its `...` into attributes of the element.
const CLIENT_SPREAD_ATTR: &str = "pp-spread";

/// The source of a `{...object}` written where an attribute name goes, braces
/// included, or an error naming the form. A braced group there is a spread
/// and nothing else: a binding is always some attribute's value.
fn client_spread_source(g: &proc_macro2::Group) -> Result<String, Error> {
    let toks: Vec<TokenTree> = g.stream().into_iter().collect();
    let dots = toks
        .iter()
        .take_while(|tt| matches!(tt, TokenTree::Punct(p) if p.as_char() == '.'))
        .count();
    if dots != 3 || toks.len() == 3 {
        return Err(Error {
            span: g.span(),
            msg:
                "rahti[RAHTI_SPREAD_SYNTAX]: a `{…}` where an attribute name goes is a spread of a \
                  JavaScript object, written `{...object}` — three dots, then the object.\n  A \
                  binding is an attribute's value, `title={label}`, and a set of attributes \
                  computed in Rust is spread as `@{..attrs}`."
                    .into(),
        });
    }
    binding_source(g)
}

/// The expression inside `@{..expr}`, or an error explaining what was meant.
///
/// `..` is Rust's own spread — the token that finishes a struct literal — so a
/// Rust author reads `@{..attrs}` the way they read `..Default::default()`.
/// Three dots are the client spread, `{...object}`, which takes a JavaScript
/// object and no `@`; the two dialects never trade places, so three dots
/// after an `@` are refused with both spellings.
fn spread_expr(g: &proc_macro2::Group, span: Span) -> Result<TokenStream, Error> {
    let toks: Vec<TokenTree> = g.stream().into_iter().collect();
    let dots = toks
        .iter()
        .take_while(|tt| matches!(tt, TokenTree::Punct(p) if p.as_char() == '.'))
        .count();

    if dots == 3 {
        return Err(Error {
            span: g.span(),
            msg: "rahti[RAHTI_SPREAD_SYNTAX]: a spread of Rust attributes is `@{..attrs}` — two dots, the \
                  way a Rust struct literal spreads.\n  Three dots are the client runtime's \
                  spread of a JavaScript object, written without the `@`: `{...object}`."
                .into(),
        });
    }
    if dots != 2 {
        return Err(Error {
            span,
            msg: "rahti[RAHTI_SPREAD_SYNTAX]: expected an attribute name, or a spread.\n  \
                  A Rust value goes in an attribute's value — `class=@{name}` — and \
                  `@{..attrs}` spreads a set of them onto the element."
                .into(),
        });
    }

    let expr: TokenStream = toks[2..].iter().cloned().collect();
    if expr.is_empty() {
        return Err(Error {
            span: g.span(),
            msg: "rahti[RAHTI_SPREAD_SYNTAX]: `@{..}` spreads nothing. Name what it spreads — `@{..attrs}`.".into(),
        });
    }
    Ok(expr)
}

// ------------------------------------------------------------------ script
// A script body written as a raw string: JavaScript verbatim, `@{…}` lifted.

/// How many `#`s a raw string literal is written with: `r##"…"##` is two;
/// anything that is not a raw string is zero.
fn raw_hashes(repr: &str) -> usize {
    repr.strip_prefix('r')
        .map_or(0, |rest| rest.chars().take_while(|c| *c == '#').count())
}

/// The contents of a raw string literal (`r"…"`, `r#"…"#`, …), or `None` for
/// any other literal. Raw strings only: the body of a plain `"…"` would need
/// unescaping, and a lone string *is* valid JavaScript.
fn raw_string_contents(repr: &str) -> Option<String> {
    if !repr.starts_with('r') {
        return None;
    }
    unquote(repr)
}

/// Emit a raw-string script body: the JavaScript as written, with each
/// `@{expr}` parsed as a Rust expression and lifted into an
/// [`Op::ScriptText`].
///
/// Finding the end of an `@{…}` counts braces, skipping Rust string and char
/// literals so `@{format!("{}", x)}` ends where it should.
fn raw_script(js: &str, span: Span, ops: &mut Vec<Op>) -> Result<(), Error> {
    for segment in script_segments(js, span)? {
        match segment {
            ScriptSegment::Text(text) => ops.push(Op::Static(text)),
            ScriptSegment::Value(expr) => ops.push(Op::ScriptText(expr)),
        }
    }
    Ok(())
}

enum ScriptSegment {
    Text(String),
    Value(TokenStream),
}

/// A raw-string script body split at each `@{expr}`.
///
/// Finding the end of an `@{…}` counts braces, skipping Rust string and char
/// literals so `@{format!("{}", x)}` ends where it should.
fn script_segments(js: &str, span: Span) -> Result<Vec<ScriptSegment>, Error> {
    let mut segments = Vec::new();
    let mut run = String::new();
    let mut rest = js;
    while let Some(at) = rest.find("@{") {
        // `@@{` is an escaped, literal `@{`.
        if rest[..at].ends_with('@') {
            run.push_str(&rest[..at - 1]);
            run.push_str("@{");
            rest = &rest[at + 2..];
            continue;
        }
        run.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = closing_brace(after) else {
            return Err(Error {
                span,
                msg:
                    "rahti[RAHTI_SCRIPT_VALUE]: `@{` in a raw-string `<script>` is never closed — \
                      write `@{expr}`, or `@@{` for a literal `@{`"
                        .into(),
            });
        };
        let source = after[..end].trim();
        let expr = TokenStream::from_str(source).map_err(|_| Error {
            span,
            msg: format!("rahti[RAHTI_SCRIPT_VALUE]: `@{{{source}}}` in a `<script>` is not a Rust expression"),
        })?;
        if expr.is_empty() {
            return Err(Error {
                span,
                msg: "rahti[RAHTI_SCRIPT_VALUE]: `@{}` in a `<script>` is empty — write `@{expr}`"
                    .into(),
            });
        }
        if !run.is_empty() {
            segments.push(ScriptSegment::Text(std::mem::take(&mut run)));
        }
        // Parsed from text, the tokens would be located at the whole `html!`
        // call; an error in them — a `Json` never imported — belongs to the
        // script they are written in.
        segments.push(ScriptSegment::Value(located(expr, span)));
        rest = &after[end + 1..];
    }
    run.push_str(rest);
    if !run.is_empty() {
        segments.push(ScriptSegment::Text(run));
    }
    Ok(segments)
}

/// `tokens`, resolved where they were and reported at `at`.
fn located(tokens: TokenStream, at: Span) -> TokenStream {
    tokens
        .into_iter()
        .map(|mut token| {
            if let TokenTree::Group(group) = &token {
                let mut inner =
                    proc_macro2::Group::new(group.delimiter(), located(group.stream(), at));
                inner.set_span(group.span().located_at(at));
                token = TokenTree::Group(inner);
            } else {
                token.set_span(token.span().located_at(at));
            }
            token
        })
        .collect()
}

/// The collection of `pp-for="item in items"` or `pp-for="(item, i) in items"`.
fn loop_collection(directive: &str) -> Option<String> {
    let at = directive.find(" in ")?;
    let collection = directive[at + 4..].trim();
    (!collection.is_empty()).then(|| normalize_newlines(collection))
}

/// The browser reads every line break in a document as a line feed.
fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn fnv1a64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// `@{children}`: the group holds the one identifier `children`.
fn is_children(group: &proc_macro2::Group) -> bool {
    let mut tokens = group.stream().into_iter();
    matches!(
        (tokens.next(), tokens.next()),
        (Some(TokenTree::Ident(ident)), None) if ident == "children"
    )
}

/// Could the markup so far end in a dollar sign once it is rendered?
///
/// A value, the children or a component is known only then. Static markup is known
/// now: a `;` is here for a reference such as `&#36;`, which the runtime reads
/// back as `$`. Everything else, an element's `>` above all, closes the text.
fn may_end_in_dollar(ops: &[Op]) -> bool {
    match ops.last() {
        Some(Op::Static(markup)) => markup.ends_with(['$', ';']),
        Some(Op::Text(_) | Op::Children | Op::DeferredChildren | Op::Component(_)) => true,
        _ => false,
    }
}

/// Quoted text or a quoted attribute value whose `{…}` holds a JavaScript
/// expression: the browser runtime would read it as client code, but it is
/// text to `html!`, so no registry entry stands for it. Braces around
/// anything else — `data-config="{"a": 1}"` — are text either way and pass.
fn refuse_raw_brace(text: &str, span: Span) -> Result<(), Error> {
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let mut depth = 1usize;
        let close = after.char_indices().find_map(|(at, c)| {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at)
        });
        let Some(close) = close else {
            return Ok(());
        };
        if crate::is_expression(after[..close].trim()) {
            return Err(Error {
                span,
                msg: crate::authoring::RAW_BRACE.into(),
            });
        }
        rest = &after[close + 1..];
    }
    Ok(())
}

/// The index of the `}` that closes an `@{` whose contents start at `text`.
///
/// Counts braces in Rust, so it skips what Rust skips: string literals, raw
/// strings (a template nested in `@{…}` is one: `html! { <li>"…"</li> }`), and
/// char literals such as `'{'`.
fn closing_brace(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' if depth == 0 => return Some(i),
            b'}' => depth -= 1,
            b'r' if !(i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) => {
                let hashes = bytes[i + 1..].iter().take_while(|&&b| b == b'#').count();
                if bytes.get(i + 1 + hashes) == Some(&b'"') {
                    let close = format!("\"{}", "#".repeat(hashes));
                    let from = i + 2 + hashes;
                    i = text[from..]
                        .find(&close)
                        .map_or(bytes.len(), |at| from + at + close.len());
                    continue;
                }
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' => {
                // A char literal, `'{'` or `'\n'`; a lifetime has no closing quote.
                let escaped = bytes.get(i + 1) == Some(&b'\\');
                let width = if escaped { 2 } else { 1 };
                if bytes.get(i + 1 + width) == Some(&b'\'') {
                    i += 2 + width;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Move accumulated literal text into one `Op::Static`. Adjacent `Op::Static`s
/// are folded together downstream, so this keeps a script's writes small
/// between lifts.
/// Recover the contents of a Rust string literal, plain or raw.
///
/// `proc_macro2` hands literals back as source text, so `"a\nb"` arrives as
/// six characters including the backslash.
fn unquote(repr: &str) -> Option<String> {
    let bytes = repr.as_bytes();

    if bytes.first() == Some(&b'r') {
        let hashes = repr[1..].chars().take_while(|c| *c == '#').count();
        let open = 1 + hashes;
        if bytes.get(open) != Some(&b'"') {
            return None;
        }
        return Some(repr[open + 1..repr.len() - 1 - hashes].to_string());
    }

    if bytes.first() != Some(&b'"') || bytes.last() != Some(&b'"') || repr.len() < 2 {
        return None;
    }

    let mut out = String::with_capacity(repr.len());
    let mut chars = repr[1..repr.len() - 1].chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            '\'' => out.push('\''),
            'x' => {
                let hex: String = chars.by_ref().take(2).collect();
                out.push(u8::from_str_radix(&hex, 16).ok()? as char);
            }
            'u' => {
                // `\u{1F600}`
                let mut hex = String::new();
                for c in chars.by_ref() {
                    match c {
                        '{' => {}
                        '}' => break,
                        c => hex.push(c),
                    }
                }
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            // A backslash before a newline swallows the following indentation.
            '\n' => {
                while matches!(chars.clone().next(), Some(' ' | '\t' | '\n' | '\r')) {
                    chars.next();
                }
            }
            other => out.push(other),
        }
    }
    Some(out)
}

/// The nearest legal identifier to what the author wrote, for the error to
/// suggest: `rahti-main-layout` -> `rahti_main_layout`.
fn suggest_identifier(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 1);
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    if !out.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$') {
        out.insert(0, '_');
    }
    // Sanitising leaves a reserved word intact, so suggesting it back would
    // be useless advice.
    if !crate::is_valid_js_identifier(&out) {
        out.push('_');
    }
    out
}

/// A client `{…}` binding, braces included, exactly as the author wrote it.
///
/// The macro has no opinion on what is inside — that is the client runtime's
/// expression, in its language, and it gets copied through. The source text
/// is the token's own; `to_string` is only the fallback, because it respaces.
///
/// A binding written in a `macro_rules!` template is the one whose source
/// text is not what it holds: the braces keep the template's span, so the
/// text still reads `{points[$i]?.x}` after the macro put `0` where `$i`
/// stood. [`expanded`] writes what was substituted into that text.
fn binding_source(g: &proc_macro2::Group) -> Result<String, Error> {
    let Some(written) = g.span().source_text() else {
        return Ok(format!("{{{}}}", g.stream()));
    };
    if !written.contains('$') {
        return Ok(written);
    }
    let mut pieces = Vec::new();
    token_pieces(TokenTree::Group(g.clone()), &mut pieces);
    let dollars = |text: &str| text.matches('$').count();
    if dollars(&written) == pieces.iter().map(|piece| dollars(piece)).sum::<usize>() {
        // Every `$` written is still there: a JavaScript name, or a string.
        return Ok(written);
    }
    expanded(&written, &pieces).ok_or_else(|| Error {
        span: g.span(),
        msg: "rahti[RAHTI_MACRO_VARIABLE]: this `{…}` binding is written in a `macro_rules!` \
              template, and what the macro substituted could not be placed in it.\n  A \
              variable that stands for one value substitutes inside a binding, \
              `cx={points[$i]?.x}`; a repetition `$(…)*` does not, and neither does a \
              binding with a comment in it.\n  Pass the whole binding as one variable \
              instead: `cx=$cx` with `$cx:tt`, called as `dot!({points[0]?.x})`."
            .into(),
    })
}

/// The tokens of a binding as the text each was written as, groups opened.
///
/// A group without delimiters is what `macro_rules!` wraps a substituted
/// expression in, so only what it holds is listed.
fn token_pieces(tt: TokenTree, out: &mut Vec<String>) {
    match tt {
        TokenTree::Group(group) => {
            let (open, close) = match group.delimiter() {
                Delimiter::Parenthesis => ("(", ")"),
                Delimiter::Brace => ("{", "}"),
                Delimiter::Bracket => ("[", "]"),
                Delimiter::None => ("", ""),
            };
            if !open.is_empty() {
                out.push(open.to_string());
            }
            for inner in group.stream() {
                token_pieces(inner, out);
            }
            if !close.is_empty() {
                out.push(close.to_string());
            }
        }
        other => out.push(other.to_string()),
    }
}

/// `written` with each `$name` replaced by the tokens that took its place.
///
/// `pieces` are the binding's tokens after the macro substituted its
/// variables. Everything the template wrote is kept with its own spacing,
/// which JavaScript reads and the tokens no longer carry: `?.` arrives as two
/// separate tokens. `None` when the two cannot be laid side by side.
fn expanded(written: &str, pieces: &[String]) -> Option<String> {
    let text = written.trim_start();
    let space = &written[..written.len() - text.len()];
    let Some(piece) = pieces.first() else {
        return text.is_empty().then(String::new);
    };

    // The token the template wrote here.
    if let Some(rest) = text.strip_prefix(piece.as_str()) {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        let runs_on = piece.ends_with(word) && rest.starts_with(word);
        if !runs_on && let Some(tail) = expanded(rest, &pieces[1..]) {
            return Some(format!("{space}{piece}{tail}"));
        }
    }

    // A variable: the shortest run of tokens after which the rest fits.
    let name = text.strip_prefix('$')?;
    let end = name
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(name.len());
    if end == 0 {
        return None;
    }
    (1..=pieces.len()).find_map(|count| {
        let tail = expanded(&name[end..], &pieces[count..])?;
        Some(format!("{space}{}{tail}", substituted(&pieces[..count])))
    })
}

/// The tokens a variable was replaced by, as JavaScript.
///
/// One token is itself. Several are separated by a space, except `?.`, which
/// is one operator in JavaScript and two tokens here.
fn substituted(pieces: &[String]) -> String {
    let mut out = String::new();
    for (index, piece) in pieces.iter().enumerate() {
        let chained = index > 0
            && piece == "."
            && pieces[index - 1] == "?"
            && !pieces
                .get(index + 1)
                .is_some_and(|next| next.starts_with(|c: char| c.is_ascii_digit()));
        if index > 0 && !chained {
            out.push(' ');
        }
        out.push_str(piece);
    }
    out
}

/// The source a token was written as.
///
/// `to_string` is only the fallback because it normalises: it would respell a
/// raw string as an escaped one, and lose what the author actually typed.
fn token_text(tt: &TokenTree) -> String {
    tt.span().source_text().unwrap_or_else(|| tt.to_string())
}

/// Escape text the author wrote in the markup.
///
/// An entity written out in full is left alone: `&amp;` and `&nbsp;` are how
/// you write those characters in HTML, and escaping them again would put
/// `&amp;amp;` on the page. This applies only to text fixed at compile time —
/// a `{expr}` goes through `Render`, which escapes everything, because that
/// is where values the author did not write come in.
///
/// A brace reference is the exception, and [`is_brace_entity`] says why.
fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;

    while let Some(i) = rest.find(['&', '<', '>']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        match tail.as_bytes()[0] {
            b'<' => out.push_str("&lt;"),
            b'>' => out.push_str("&gt;"),
            _ => match entity_len(tail) {
                Some(len) => {
                    if is_brace_entity(&tail[..len]) {
                        out.push_str("&amp;");
                        out.push_str(&tail[1..len]);
                    } else {
                        out.push_str(&tail[..len]);
                    }
                    rest = &tail[len..];
                    continue;
                }
                None => out.push_str("&amp;"),
            },
        }
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

/// Whether a character reference stands for `{` or `}`.
///
/// `{…}` belongs to the client runtime, and `&#123;` is how you ask for a
/// brace that is text rather than the start of one of its expressions. Sent as
/// written, the reference never reaches the runtime: the browser's parser
/// decodes it while building the document, so the runtime reads the page back
/// as `{user}` and evaluates it. Doubling the `&` is what puts the reference
/// itself in the document — the parser leaves `&#123;` standing as text, and
/// the runtime sees a reference where a brace would have been.
///
/// The set matches the one the runtime recognises; a form it does not know
/// would be escaped here into text it renders literally.
fn is_brace_entity(entity: &str) -> bool {
    const BRACES: [&str; 6] = [
        "&#123;", "&#125;", "&#x7b;", "&#x7d;", "&lbrace;", "&rbrace;",
    ];
    BRACES
        .iter()
        .any(|brace| brace.eq_ignore_ascii_case(entity))
}

/// The length of the character reference starting at `&`, if there is one:
/// `&amp;`, `&#160;` or `&#x2014;`.
fn entity_len(s: &str) -> Option<usize> {
    let body = s.strip_prefix('&')?;
    let (body, is_valid): (&str, fn(char) -> bool) = match body.strip_prefix('#') {
        Some(number) => match number.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, |c| c.is_ascii_hexdigit()),
            None => (number, |c| c.is_ascii_digit()),
        },
        // Named references are letters, and a few carry a trailing digit.
        None => (body, |c| c.is_ascii_alphanumeric()),
    };

    let digits = body.chars().take_while(|c| is_valid(*c)).count();
    if digits == 0 || !body[digits..].starts_with(';') {
        return None;
    }
    Some(s.len() - body.len() + digits + 1)
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}
