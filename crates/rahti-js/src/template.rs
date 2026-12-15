//! Turn the token stream inside `html! { .. }` into a flat list of writes.
//!
//! The grammar is deliberately small. Everything that is known at compile
//! time collapses into one `&'static str`; only interpolation survives to
//! runtime.
//!
//! ```text
//! markup    := node*
//! node      := element | client | component | fragment | text | binding | block
//! element   := '<' name attr* ('/>' | '>' (node* | raw) '</' name '>')
//! client    := '<' 'x-' name prop* ('/>' | '>' node* '</' 'x-' name '>')
//!              // a client component's tag: the element the browser defines
//! component := '<' Name prop* ('/>' | '>' node* '</' Name '>')
//!              // Name starts with a capital: the `#[component]` fn it calls
//! fragment  := '<' '>' node* '</' '>'  // server markup's root only
//! prop      := ident ('=' (literal | binding | block))?  // no '=' means `true`
//! attr      := name ('=' (string | binding | block))?
//! text      := string-literal | word+  // `"quoted"` is the convention
//! binding   := '{' tokens '}'          // client-side; its source, verbatim
//! block     := '{' 'pp' '.' 'props' ('.' ident)+ '}'  // alone: a Rust value
//! raw       := raw-string-literal      // a `<script>` / `<style>` body, or
//!              // a data `<script>`'s one `{pp.props.data}`, see [`Parser::raw_text`]
//! directive := ('@component' string ('[' ident* ']' '[' ident* ']' '@client'?)?)?
//!              // written by `html!` and `#[component]`, not by hand
//! ```
//!
//! A template is one of three kinds, which [`kind`] decides and [`check`]
//! holds it to. A *route file* (`page.rs`, `layout.rs`, …) and *server
//! markup* (a component with no client code, a helper) are written per
//! request and land in the route file's template. A *client component* is
//! written once, as the definition the browser runtime instantiates for its
//! `<x-…>` tag: it holds no server value at all, and reads what its tag is
//! given as `pp.props`.
//!
//! `{…}` belongs to the client runtime, which evaluates it against the scope
//! of the file it is written in. The macro does not look inside one: it
//! copies the source through and escapes it as text, so what reaches the
//! browser is the expression the author wrote. Rust interpolation is
//! `{pp.props.…}`, see [`Op::Text`].
//!
//! Text is written as a quoted string, `<h1>"Rahti"</h1>`, which arrives
//! verbatim from one token, apostrophes and all. Words written bare, the way
//! HTML writes them, are read too: a token stream has no whitespace, so the
//! words come back from each token's source text and the spaces between them
//! from the positions the spans report; see [`Parser::text`].

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};

#[cfg(test)]
#[path = "tests/template.rs"]
mod tests;

/// Names a component script's entry in the client registry. Written by
/// `html!` on the empty `<script>` that stands where the script body was.
pub const SCRIPT_ATTR: &str = "pp-script";

/// The values a script reads as `__pp_server`, as one JSON array.
pub const DATA_ATTR: &str = "pp-data";

/// What a client component's tag starts with.
pub const CLIENT_TAG_PREFIX: &str = "x-";

/// The tag that renders the client component its `is` prop names.
pub const DYNAMIC_TAG: &str = "x-dynamic";

/// The attributes of a client component's tag that are not its props.
pub const TAG_ATTRIBUTES: [&str; 3] = ["key", "pp-ref", "slot"];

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

/// Client code a template puts on the page, which `html!` compiles and
/// registers so the browser runtime never has to compile page text.
#[derive(Debug, Clone)]
pub struct ClientSource {
    pub kind: ClientKind,
    /// What the runtime looks the code up by: the source exactly as it reads
    /// it back off the template, or a script's `pp-script` key.
    pub key: String,
    /// The JavaScript to compile. A script's server values stand as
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
    /// The attribute a binding is the value of, as HTML writes it
    /// (`onclick`, `hidden`); `None` for text, a script and a `pp-for`.
    pub attribute: Option<String>,
    /// The element that attribute is written on (`input`); `None` on a
    /// client component's tag.
    pub element: Option<String>,
    /// The client component tag the attribute is written on (`x-picker`):
    /// the binding is a prop handed to it.
    pub component: Option<String>,
    /// A binding written between tags, whose value is shown as text.
    pub text: bool,
}

/// What a template is. See the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The template of a page, layout, error or 404 file.
    Route,
    /// A `#[component]` with client code: one definition, sent as written.
    Client,
    /// Markup that renders where it is placed: a component without client
    /// code, or a template a helper builds.
    Server,
}

/// The files the router reads a template from.
const ROUTE_FILES: [&str; 5] = [
    "page.rs",
    "layout.rs",
    "error.rs",
    "not-found.rs",
    "loading.rs",
];

/// Is `file` one the router reads, by its name: `src/app/users/page.rs`.
pub fn is_route_file(file: &str) -> bool {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    ROUTE_FILES.contains(&name)
}

/// Whether `file` names no source file: what a macro is told by a tool
/// that expands it without saying where it is written, such as an editor's
/// macro server. The compiler always names the file.
pub fn is_unknown_file(file: &str) -> bool {
    !file.ends_with(".rs")
}

/// Is `file` a `loading.rs`, whose template is shown as written.
pub fn is_loading_file(file: &str) -> bool {
    file.rsplit(['/', '\\']).next() == Some("loading.rs")
}

/// Whether markup reads `pp.props` anywhere: in a binding, a lone value or
/// a `<script>`'s text.
pub fn mentions_props(stream: TokenStream) -> bool {
    let toks: Vec<TokenTree> = stream.into_iter().collect();
    toks.iter().enumerate().any(|(i, tt)| match tt {
        TokenTree::Group(group) => mentions_props(group.stream()),
        TokenTree::Literal(lit) => lit.to_string().contains("pp.props"),
        TokenTree::Ident(ident) => {
            ident == "pp"
                && matches!(toks.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '.')
                && matches!(toks.get(i + 2), Some(TokenTree::Ident(next)) if next == "props")
        }
        TokenTree::Punct(_) => false,
    })
}

/// What the template `parsed`, written in `file`, is.
///
/// A `#[component]`'s own template is a client component when
/// `#[component]` heads it `@client`, or it has a `<script>` or JavaScript
/// that reads `pp.props`; server markup otherwise. Any other template is a
/// route file's when it is written in one.
pub fn kind(file: &str, parsed: &Parsed) -> Kind {
    if parsed.forced_component.is_some() {
        if parsed.forced_client || parsed.has_script || parsed.reads_props {
            Kind::Client
        } else {
            Kind::Server
        }
    } else if is_route_file(file) || (is_unknown_file(file) && parsed.has_script) {
        // Where the file is not known, a template with a `<script>` is taken
        // as a route file's: refusing it would be a refusal the compiler,
        // which knows the file, may not make.
        Kind::Route
    } else {
        Kind::Server
    }
}

/// The client runtime's naming contract: `on` and the event's name is an
/// event handler, `onclick` for `click` and `onitem-change` for a custom
/// element's `item-change`; a kebab-case `on-…` is a component callback prop.
/// The event's name starts with a letter and holds letters, digits and
/// hyphens.
pub fn is_native_event_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(event) = lower.strip_prefix("on") else {
        return false;
    };
    event.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && !event.ends_with('-')
        && event
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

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

/// The prop a tag attribute is: kebab-case read as camelCase, the way the
/// runtime names props (`user-name` is `userName`, `on-pick` is `onPick`).
pub fn prop_name(attribute: &str) -> String {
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
    name
}

/// The tag a client component's function is written as: `DialogContent` is
/// `<x-dialog-content>`. A capital starts a word, and digits stay with the
/// word they follow.
pub fn component_tag(function: &str) -> String {
    let mut tag = String::from(CLIENT_TAG_PREFIX);
    for (at, c) in function.char_indices() {
        if c.is_ascii_uppercase() && at > 0 {
            tag.push('-');
        }
        tag.push(c.to_ascii_lowercase());
    }
    tag
}

/// The Rust item a client component's tag names: `x-dialog-content` is
/// `DialogContent`, found by the name in scope where the tag is written, so
/// `use other::Card as OtherCard` is written `<x-other-card>`. `None` for a
/// tag no PascalCase name gives, `x-dynamic` among them.
pub fn tag_component(tag: &str) -> Option<String> {
    let rest = tag.strip_prefix(CLIENT_TAG_PREFIX)?;
    if tag == DYNAMIC_TAG || rest.is_empty() {
        return None;
    }
    let mut name = String::with_capacity(rest.len());
    for word in rest.split('-') {
        let mut chars = word.chars();
        let first = chars.next()?;
        if !first.is_ascii_lowercase()
            || !chars
                .clone()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        {
            return None;
        }
        name.push(first.to_ascii_uppercase());
        name.extend(chars);
    }
    Some(name)
}

/// Tags HTML5 forbids a closing tag on.
pub const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Tags whose body is text, not markup. Nothing inside one is parsed: no
/// elements, no escaping, and no `{…}`: a brace in JavaScript is a block.
const RAW_TEXT: [&str; 2] = ["script", "style"];

/// Elements no custom element may stand in: the browser's parser moves one
/// out of them, so a component's tag there never renders where it is written.
const NO_CUSTOM_ELEMENT_IN: [&str; 3] = ["select", "optgroup", "colgroup"];

/// Attributes HTML reads by presence rather than by value.
///
/// `disabled="false"` disables the control, so a `false` written on one of
/// these has to make the attribute disappear, which is what JSX does, and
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
/// Rahti follows React's rule: a template renders one parent element, so a
/// route file and a client component each have exactly one root for the
/// runtime to mount.
#[derive(Debug, Clone)]
pub enum Root {
    /// `<!DOCTYPE html>`: a prologue, not an element. Always allowed.
    Doctype,
    Element(String, Span),
    /// `<x-card …>` as the template's root.
    Client(String, Span),
    /// `<Card …>` as the template's root: composition. The template renders
    /// another component's markup and owns none of its own.
    Component(String, Span),
    /// `<>…</>` as the template's root: several siblings, written where the
    /// template is placed with nothing around them.
    Fragment(Span),
    /// Text, `{expr}` or `{pp.props.name}` sitting outside any element.
    Loose(Span, &'static str),
}

/// One write into the output buffer.
#[derive(Debug)]
pub enum Op {
    /// Markup fixed at compile time. Adjacent ones are merged before emit.
    ///
    /// A client `{…}` binding is one of these: it is markup as far as the
    /// server is concerned, and only means something once the runtime reads
    /// the template.
    Static(String),
    /// `{pp.props.name}` in element position, escaped as text.
    Text(TokenStream),
    /// `name={pp.props.value}`: the whole attribute, because the value
    /// decides whether there is one. A `None` writes nothing at all, and a
    /// name already pushed cannot be taken back.
    Attr {
        /// The name with its leading space, ` href`, so the spacing goes or
        /// stays with the attribute.
        name: String,
        expr: TokenStream,
        /// The name is one HTML reads by presence. See [`BOOLEAN_ATTRS`].
        boolean: bool,
    },
    /// The attributes of an element carrying a `{...pp.props.spread}`, built at
    /// runtime so that a later one replaces an earlier one instead of being
    /// written beside it. See [`TagAttr`].
    OpenTag(Vec<TagAttr>),
    /// `{pp.props.data}` as a data `<script>` body, rendered as JavaScript
    /// source through `RenderJs`.
    ScriptText(TokenStream),
    /// A component script's server values, written as its `pp-data`
    /// attribute: one JSON array, in the order the script reads them as
    /// `__pp_server`.
    ScriptData(Vec<TokenStream>),
    /// `{pp.props.children}`: the `children: Html` argument, placed where it renders.
    Children,
    /// Written before a text binding whose left neighbour may end in a dollar
    /// sign. The runtime reads `${` as text, not a binding, so
    /// `rahti::guard_binding_dollar` turns that sign into a binding of its own
    /// and the two authored tokens stay two things on the page.
    DollarGuard,
    /// `<Card …>`: a call to the server component of that name, rendered
    /// where the tag stands.
    Component(ComponentCall),
    /// `<x-card …>`: a client component's tag, with the props the writer
    /// hands it and the children it places at its `<slot>`s.
    ClientTag(ClientTag),
}

/// One attribute of an element whose open tag is built at runtime.
///
/// An element without a spread never produces these: its attributes fold into
/// the static markup, and only an `{pp.props.…}` value survives to runtime. A spread
/// is what forces the whole tag to be assembled, because what a spread
/// carries is not known until it is evaluated, and writing an attribute twice
/// and letting the browser take the first would make a spread lose to
/// whatever it was meant to override.
#[derive(Debug)]
pub enum TagAttr {
    /// `class="card"`, or a bare boolean attribute, or a client `{…}`
    /// binding: anything whose text is known when it is written. The value
    /// is unescaped here and escaped when the list is built, and `None` is
    /// the bare form: `<input required>`.
    Literal { name: String, value: Option<String> },
    /// `width={pp.props.size}`: the value decides whether the attribute is written.
    Value {
        name: String,
        expr: TokenStream,
        boolean: bool,
    },
    /// `{...pp.props.extra}`: everything the expression carries, folded in at the
    /// point it was written.
    Spread(TokenStream),
}

/// A component's tag: `<Card title="…" on_pick={…}>…</Card>`, server or
/// client alike.
///
/// The call goes through the named-props companion `#[component]` generates
/// beside the function, a struct literal sharing its name, so a missing,
/// unknown or doubled prop fails with rustc's ordinary struct-literal
/// errors, and a prop's value is checked against its parameter's type.
#[derive(Debug)]
pub struct ComponentCall {
    /// The function's name, spanned to the tag, so a component that does not
    /// resolve is reported where it was written.
    pub name: proc_macro2::Ident,
    /// Props in written order. Each value is a Rust expression: the literal
    /// as the author wrote it, or the contents of `{pp.props.…}` parenthesised.
    pub props: Vec<(proc_macro2::Ident, TokenStream)>,
    /// What the tag hands the browser, in written order: a `{…}` prop, a
    /// callback (`on_pick={…}`, written `on-pick`), `key` and `pp-ref`.
    /// Only a client component takes these.
    pub client: Vec<ClientProp>,
    /// Where it stands, only markup rendered on the server works: inside a
    /// `<select>` or a table, whose parser moves a custom element out, or
    /// in a `loading.rs`, which runs nothing. Set to the reason.
    pub server_only: Option<ServerOnly>,
    /// `None` for `<Card />`: nothing is passed, so a component that takes
    /// `children` receives its `Default`, `Html::empty()`. Otherwise the
    /// markup between the tags, written in this template and reading its
    /// scope.
    pub children: Option<Vec<Op>>,
}

/// A client component's tag: `<x-card title="…" count={pp.props.n}>…</x-card>`.
#[derive(Debug)]
pub struct ClientTag {
    /// The tag as written: `x-card`.
    pub name: String,
    pub span: Span,
    /// Its props and tag attributes, in written order.
    pub props: Vec<ClientProp>,
    /// `None` for `<x-card />`. Otherwise the markup between the tags,
    /// written in this template and reading its scope, which the component
    /// places at its `<slot>`s.
    pub children: Option<Vec<Op>>,
}

/// One thing written on a client component's tag.
#[derive(Debug, Clone)]
pub enum ClientProp {
    /// `label="New"`, or a bare `wide`: a string, as an attribute. `value`
    /// is unescaped; `None` is the bare form.
    Literal {
        name: String,
        value: Option<String>,
        span: Span,
    },
    /// `on-pick={(v) => setPicked(v)}`: client code of the writer's scope.
    /// `source` keeps its braces.
    Binding {
        name: String,
        source: String,
        span: Span,
    },
    /// `rows={pp.props.rows}`: a server value, serialized for the prop.
    Server {
        name: String,
        expr: TokenStream,
        span: Span,
    },
    /// `{...rest}`: every key of the object is a prop. `source` keeps its
    /// braces and dots.
    Spread { source: String, span: Span },
}

impl ClientProp {
    /// The attribute name it is written under; `None` for a spread.
    pub fn name(&self) -> Option<&str> {
        match self {
            ClientProp::Literal { name, .. }
            | ClientProp::Binding { name, .. }
            | ClientProp::Server { name, .. } => Some(name),
            ClientProp::Spread { .. } => None,
        }
    }

    /// Is it a prop, rather than `key`, `pp-ref` or `slot`?
    pub fn is_prop(&self) -> bool {
        self.name()
            .is_none_or(|name| !TAG_ATTRIBUTES.contains(&name))
    }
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

/// Where a server value was written, for [`check`] to refuse in a client
/// component.
#[derive(Debug, Clone, Copy)]
pub struct ServerValue {
    pub span: Span,
    /// How it was written, for the message: "`{pp.props.label}`".
    pub what: ServerUse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerUse {
    /// `{...pp.props.attrs}`.
    Spread,
    /// `{pp.props.data}` as a data `<script>` body.
    Script,
}

/// A parsed template, and what [`kind`] and [`check`] need to know of it.
pub struct Parsed {
    pub ops: Vec<Op>,
    /// The name a `#[component]` fn handed down: this is its own template.
    pub forced_component: Option<String>,
    /// That function is a client component, as `#[component]` decided from
    /// its signature and markup: its definition is written `@client`.
    pub forced_client: bool,
    /// The parameters of that function, as `#[component]` lists them.
    pub params: Vec<String>,
    /// The top-level `let`s of that function's body, as `#[component]`
    /// lists them after the parameters: what a derived prop is named after.
    pub body_lets: Vec<String>,
    /// The parameters only the browser holds, `Prop<T>` and `Callback<T>`,
    /// as `#[component]` lists them after the `let`s: a field of one is read
    /// in the browser.
    pub browser_params: Vec<String>,
    /// What the template's top level holds, in order.
    pub roots: Vec<Root>,
    /// The single parent element is `<html>`, so this template is a
    /// document: a root layout.
    pub renders_document: bool,
    /// Index of the first `Op::Children`.
    pub children_at: Option<usize>,
    /// Every piece of client code in the template, children included.
    pub client_code: Vec<ClientSource>,
    /// The `pp-for` directive of every `<template>` in the template,
    /// children included.
    pub loops: Vec<String>,
    /// [`Parsed::client_code`] is not empty.
    pub has_client_code: bool,
    /// The template carries a component `<script>`, an empty one included.
    pub has_script: bool,
    /// Some code of the template reads `pp.props`.
    pub reads_props: bool,
    /// Every server value, in written order.
    pub server_values: Vec<ServerValue>,
    /// Every `<slot>`.
    pub slots: Vec<Span>,
    /// Every client component tag, and where.
    pub client_tags: Vec<(String, Span)>,
    /// When the root is an element: the attribute names written on it, and
    /// the expression of each `{...pp.props.spread}` it takes.
    pub root_element: Option<(Vec<String>, Vec<String>)>,
}

/// The element a template has to render to count as a document.
const DOCUMENT_ROOT: &str = "html";

/// The token a `macro_rules!` variable was replaced by.
///
/// A `$label:literal` reaches a macro inside a group without delimiters, so
/// `title=$label` would be an attribute whose value is a group. A group that
/// holds one token is that token; one that holds an expression is left for
/// `{pp.props.…}`, where its grouping is its precedence.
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

/// Every name written in `tokens` outside the `html! { … }` calls in them:
/// what a server component's markup can read as `pp.props`, its patterns'
/// bindings included.
pub fn names_outside_markup(tokens: TokenStream) -> Vec<String> {
    fn walk(tokens: TokenStream, out: &mut Vec<String>) {
        let toks: Vec<TokenTree> = tokens.into_iter().collect();
        let mut at = 0;
        while at < toks.len() {
            let is_html = matches!(&toks[at], TokenTree::Ident(id) if id == "html")
                && matches!(toks.get(at + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!')
                && matches!(toks.get(at + 2), Some(TokenTree::Group(_)));
            if is_html {
                at += 3;
                continue;
            }
            match &toks[at] {
                TokenTree::Ident(ident) => {
                    let name = ident.to_string();
                    if !out.contains(&name) {
                        out.push(name);
                    }
                }
                TokenTree::Group(group) => walk(group.stream(), out),
                _ => {}
            }
            at += 1;
        }
    }
    let mut out = Vec::new();
    walk(tokens, &mut out);
    out
}

/// Parse a template. What its kind refuses is [`check`]'s to say.
pub fn parse(input: TokenStream) -> Result<Parsed, Error> {
    let call_site = Span::call_site();
    let mut parser = Parser {
        toks: input.into_iter().map(substituted_token).collect(),
        pos: 0,
        last: call_site,
        depth: 0,
        roots: Vec::new(),
        children_at: None,
        scripts: Vec::new(),
        client_code: Vec::new(),
        loops: Vec::new(),
        all_loops: Vec::new(),
        in_children: 0,
        children_depth: Vec::new(),
        in_template: 0,
        loop_rows: Vec::new(),
        row_providers: Vec::new(),
        open: Vec::new(),
        server_values: Vec::new(),
        slots: Vec::new(),
        client_tags: Vec::new(),
        root_element: None,
        own: None,
        client: false,
        undeclared: std::cell::RefCell::new(None),
        length: std::cell::RefCell::new(None),
    };
    let forced_component = parser.named_directive("component");
    let (params, body_lets, browser_params) = if forced_component.is_some() {
        (
            parser.parameter_list(),
            parser.parameter_list(),
            parser.parameter_list(),
        )
    } else {
        (None, None, None)
    };
    let browser_params = browser_params.unwrap_or_default();
    // The lists are written for the component's definition: there `pp.props`
    // holds exactly its parameters and `let`s.
    let listed = params.is_some();
    let (params, body_lets) = (params.unwrap_or_default(), body_lets.unwrap_or_default());
    // A client component's definition says so: its kind is its signature's
    // as much as its markup's, and the markup is read by it.
    let forced_client = listed && parser.named_flag("client");
    parser.client = forced_client;
    if listed {
        parser.own = Some(params.iter().chain(&body_lets).cloned().collect());
    }
    parser.refuse_string_template()?;
    let mut ops = Vec::new();
    parser.nodes(&mut ops)?;

    if let Some(tt) = parser.peek() {
        return Err(Error {
            span: tt.span(),
            msg: "rahti: unexpected `</`: closing tag without a matching opening tag".into(),
        });
    }

    if let (Some(component), Some((name, span))) =
        (&forced_component, parser.undeclared.borrow().clone())
    {
        let component = component.rsplit('#').next().unwrap_or(component);
        let browser = prop_name(&parameter_attribute(&name));
        return Err(Error {
            span,
            msg: crate::authoring::prop_undeclared(component, &browser, &params, ""),
        });
    }
    if let Some((written, span)) = parser.length.borrow().clone() {
        return Err(Error {
            span,
            msg: crate::authoring::props_length(&written),
        });
    }
    check_single_root(&parser.roots, call_site)?;
    check_one_script(&parser.scripts)?;
    for code in &parser.client_code {
        if let Some(tokens) = &code.tokens
            && let Some((span, what)) = rust_syntax(tokens)
        {
            return Err(Error {
                span,
                msg: crate::authoring::rust_in_binding(what),
            });
        }
    }
    let renders_document = parser.roots.iter().any(
        |root| matches!(root, Root::Element(name, _) if name.eq_ignore_ascii_case(DOCUMENT_ROOT)),
    );
    let has_script = !parser.scripts.is_empty()
        || parser
            .client_code
            .iter()
            .any(|code| code.kind == ClientKind::Script);
    let reads_props = parser
        .client_code
        .iter()
        .any(|code| code.source.contains("pp.props") || code.source.contains("pp?.props"));
    Ok(Parsed {
        ops,
        forced_component,
        forced_client,
        params,
        body_lets,
        browser_params,
        roots: parser.roots,
        renders_document,
        children_at: parser.children_at,
        has_client_code: !parser.client_code.is_empty(),
        client_code: parser.client_code,
        loops: parser.all_loops,
        has_script,
        reads_props,
        server_values: parser.server_values,
        slots: parser.slots,
        client_tags: parser.client_tags,
        root_element: parser.root_element,
    })
}

/// Hold a template to what its kind may write.
///
/// `file` is where it is written, as the build names it (`src/app/page.rs`):
/// a `loading.rs` is shown as written and runs nothing.
pub fn check(parsed: &Parsed, kind: Kind, file: &str) -> Result<(), Error> {
    if let Some(span) = parsed.slots.first() {
        return Err(Error {
            span: *span,
            msg: crate::authoring::SLOT.into(),
        });
    }
    if kind == Kind::Client {
        check_client(parsed)?;
    }
    if kind == Kind::Server
        && parsed.has_script
        && let Some(code) = parsed
            .client_code
            .iter()
            .find(|code| code.kind == ClientKind::Script)
    {
        return Err(Error {
            span: code.span,
            msg: crate::authoring::SCRIPT_IN_SERVER_MARKUP.into(),
        });
    }
    if kind == Kind::Route
        && let Some(Root::Fragment(span)) = parsed
            .roots
            .iter()
            .find(|root| matches!(root, Root::Fragment(_)))
    {
        return Err(Error {
            span: *span,
            msg: crate::authoring::FRAGMENT_ROUTE_ROOT.into(),
        });
    }
    if is_loading_file(file) && kind == Kind::Route {
        check_loading(parsed)?;
    }
    Ok(())
}

/// A client component is sent once and rendered in the browser: one
/// element as its root, and no server value in its script or spread on an
/// element. A server value in its markup is a prop (see [`into_client`]).
fn check_client(parsed: &Parsed) -> Result<(), Error> {
    if let Some(value) = parsed.server_values.first() {
        return Err(Error {
            span: value.span,
            msg: crate::authoring::server_value_in_client(value.what),
        });
    }
    match parsed
        .roots
        .iter()
        .find(|root| !matches!(root, Root::Doctype))
    {
        Some(Root::Fragment(span)) => Err(Error {
            span: *span,
            msg: crate::authoring::CLIENT_FRAGMENT_ROOT.into(),
        }),
        _ => Ok(()),
    }
}

/// What a client component's markup asks of its function, which renders
/// its tag: see [`into_client`].
#[derive(Debug, Default)]
pub struct ClientValues {
    /// Each Rust value the markup reads that is not a parameter, in written
    /// order, with the attribute its tag hands it as: a `let` of the
    /// function's body by its own name (`initials`, read as
    /// `pp.props.initials`), any other value as [`computed_attribute`]`(i)`.
    /// Each is worked out where the tag is rendered.
    pub computed: Vec<(String, TokenStream)>,
    /// The top-level `let`s of the component function's body, by name: what
    /// a derived prop is named after.
    pub lets: Vec<String>,
    /// The parameters only the browser holds, `Prop<T>` and `Callback<T>`.
    pub browser: Vec<String>,
    /// Each component the markup places, with the Rust props its tag
    /// passes, for the function to check against that component's
    /// parameters.
    pub nested: Vec<NestedCall>,
}

/// Why a component's tag must render on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerOnly {
    /// Inside this element, which the browser's parser empties of custom
    /// elements.
    Container(String),
    /// In a `loading.rs`.
    Loading,
}

/// Mark every component placed in `ops` as rendered on the server, for a
/// `loading.rs`.
pub fn mark_server_only(ops: &mut [Op]) {
    for op in ops {
        if let Op::Component(call) = op {
            call.server_only.get_or_insert(ServerOnly::Loading);
            if let Some(children) = call.children.as_mut() {
                mark_server_only(children);
            }
        }
    }
}

/// A component placed in a client component's markup.
#[derive(Debug)]
pub struct NestedCall {
    pub name: proc_macro2::Ident,
    /// The Rust props as written: a literal, `true`, or `(expr)`.
    pub props: Vec<(proc_macro2::Ident, TokenStream)>,
    /// The `{…}` props its tag hands it, a `Prop` or a `Callback` each, by
    /// parameter name (`on_pick`, `aria_label`).
    pub bindings: Vec<proc_macro2::Ident>,
    /// Children are written between its tags.
    pub children: bool,
}

/// The attribute the `index`th computed value is handed as, read in the
/// markup as `pp.props.rahtiValue{index}`.
pub fn computed_attribute(index: usize) -> String {
    format!("rahti-value{index}")
}

/// The prop a parameter is sent as: `user_name` is the attribute
/// `user-name`, read as `pp.props.userName`.
pub fn parameter_attribute(param: &str) -> String {
    param.trim_start_matches("r#").replace('_', "-")
}

/// Turn a client component's markup into the template the browser renders.
///
/// The markup is sent once, so a value that differs per instance is a prop
/// of that instance's tag:
///
/// - `{pp.props.userName}`, a parameter, is `{pp.props.userName}`: every parameter
///   but `children` is sent as a prop;
/// - any other `{pp.props.…}` is `{pp.props.rahtiValue0}`, its value worked out by
///   the function where it renders the tag ([`ClientValues::computed`]);
/// - `{pp.props.children}` is `<slot>`, where the tag's children go;
/// - `<Card …>` is its `<x-card …>` tag, its Rust props written as the
///   attributes or bindings they are, and noted for the function to check
///   ([`ClientValues::nested`]).
///
/// Each binding this writes is registered like an authored one, in `code`.
pub fn into_client(
    ops: &mut Vec<Op>,
    params: &[String],
    lets: &[String],
    browser: &[String],
    code: &mut Vec<ClientSource>,
) -> ClientValues {
    let mut values = ClientValues {
        lets: lets.to_vec(),
        browser: browser.to_vec(),
        ..ClientValues::default()
    };
    convert(ops, params, code, &mut values);
    values
}

fn convert(
    ops: &mut Vec<Op>,
    params: &[String],
    code: &mut Vec<ClientSource>,
    values: &mut ClientValues,
) {
    let taken = std::mem::take(ops);
    for op in taken {
        match op {
            Op::Text(expr) => {
                let binding = value_binding(&expr, params, values);
                note(code, &binding, &expr, None, None);
                // The runtime reads `${` as text: a sign before the binding
                // is a binding of its own.
                if let Some(Op::Static(before)) = ops.last_mut()
                    && before.ends_with('$')
                {
                    before.pop();
                    before.push_str("{\"$\"}");
                    note(code, "\"$\"", &expr, None, None);
                }
                ops.push(Op::Static(format!("{{{binding}}}")));
            }
            Op::DollarGuard => {}
            Op::Attr { name, expr, .. } => {
                let binding = value_binding(&expr, params, values);
                note(code, &binding, &expr, Some(name.trim()), None);
                ops.push(Op::Static(format!("{name}=\"{{{binding}}}\"")));
            }
            Op::Children => ops.push(Op::Static("<slot></slot>".into())),
            Op::Component(call) => {
                let tag = component_tag(&call.name.to_string());
                let mut props = Vec::new();
                for (prop, expr) in &call.props {
                    let attribute = parameter_attribute(&prop.to_string());
                    let written = literal_prop(expr).unwrap_or_else(|| {
                        let inner = match expr.clone().into_iter().next() {
                            Some(TokenTree::Group(group))
                                if group.delimiter() == Delimiter::Parenthesis =>
                            {
                                group.stream()
                            }
                            _ => expr.clone(),
                        };
                        Written::Binding(value_binding(&inner, params, values))
                    });
                    let span = prop.span();
                    match written {
                        Written::Text(value) => props.push(ClientProp::Literal {
                            name: attribute,
                            value: Some(value),
                            span,
                        }),
                        Written::Binding(binding) => {
                            note(code, &binding, expr, Some(&attribute), Some(&tag));
                            props.push(ClientProp::Binding {
                                name: attribute,
                                source: format!("{{{binding}}}"),
                                span,
                            });
                        }
                    }
                }
                let bindings = call
                    .client
                    .iter()
                    .filter(|prop| prop.is_prop() && matches!(prop, ClientProp::Binding { .. }))
                    .filter_map(|prop| prop.name())
                    .map(|name| {
                        raw_if_keyword(proc_macro2::Ident::new(
                            &name.replace('-', "_"),
                            call.name.span(),
                        ))
                    })
                    .collect();
                props.extend(call.client);
                values.nested.push(NestedCall {
                    name: call.name.clone(),
                    props: call.props,
                    bindings,
                    children: call.children.is_some(),
                });
                let children = call.children.map(|mut children| {
                    convert(&mut children, params, code, values);
                    children
                });
                ops.push(Op::ClientTag(ClientTag {
                    name: tag,
                    span: call.name.span(),
                    props,
                    children,
                }));
            }
            Op::ClientTag(mut tag) => {
                for prop in &mut tag.props {
                    if let ClientProp::Server { name, expr, span } = prop {
                        let binding = value_binding(expr, params, values);
                        note(code, &binding, expr, Some(name), Some(&tag.name));
                        *prop = ClientProp::Binding {
                            name: std::mem::take(name),
                            source: format!("{{{binding}}}"),
                            span: *span,
                        };
                    }
                }
                if let Some(children) = tag.children.as_mut() {
                    convert(children, params, code, values);
                }
                ops.push(Op::ClientTag(tag));
            }
            other => ops.push(other),
        }
    }
}

/// How a Rust prop's value is written on a tag the browser renders.
enum Written {
    /// A string literal: the attribute's text.
    Text(String),
    /// Anything else, as the binding's code.
    Binding(String),
}

/// A literal prop as it is written on the tag: a string as its text, a
/// number or `true` as a binding of itself. `None` for `(expr)`.
fn literal_prop(expr: &TokenStream) -> Option<Written> {
    if let Some(source) = tag_literal_source(expr) {
        return Some(Written::Binding(source));
    }
    let mut toks = expr.clone().into_iter();
    let (Some(only), None) = (toks.next(), toks.next()) else {
        return None;
    };
    match only {
        TokenTree::Literal(literal) => {
            let repr = literal.to_string();
            Some(match unquote(&repr) {
                Some(text) => Written::Text(text),
                None => Written::Binding(repr),
            })
        }
        TokenTree::Ident(ident) if ident == "true" || ident == "false" => {
            Some(Written::Binding(ident.to_string()))
        }
        _ => None,
    }
}

/// The browser's reading of a braced literal, `3` for `count={3}`: the
/// source `TagLiteral::__literal(3, "{3}")` carries.
fn tag_literal_source(expr: &TokenStream) -> Option<String> {
    let toks: Vec<TokenTree> = expr.clone().into_iter().collect();
    let [.., TokenTree::Ident(call), TokenTree::Group(args)] = toks.as_slice() else {
        return None;
    };
    if call != "__literal" || args.delimiter() != Delimiter::Parenthesis {
        return None;
    }
    let Some(TokenTree::Literal(source)) = args.stream().into_iter().last() else {
        return None;
    };
    let text = unquote(&source.to_string())?;
    Some(text.strip_prefix('{')?.strip_suffix('}')?.to_string())
}

/// The code a server value reads in the browser: a parameter's prop, a
/// `let` of the body's under its own name, or the next computed value's.
fn value_binding(expr: &TokenStream, params: &[String], values: &mut ClientValues) -> String {
    let toks: Vec<TokenTree> = expr.clone().into_iter().collect();
    if let [TokenTree::Ident(ident)] = toks.as_slice() {
        let name = ident.to_string();
        if params.contains(&name) {
            return format!("pp.props.{}", prop_name(&parameter_attribute(&name)));
        }
        if let Some(attribute) = derived_attribute(&name, &values.lets) {
            if !values
                .computed
                .iter()
                .any(|(written, _)| *written == attribute)
            {
                values.computed.push((attribute.clone(), expr.clone()));
            }
            return format!("pp.props.{}", prop_name(&attribute));
        }
    }
    // `card.title` where `card` is a `Prop<Card>`: the browser holds the
    // value, so the browser reads its field. A field of a value the server
    // knows is worked out where the tag renders, as any other value is.
    if let Some((name, read)) = browser_read(&toks)
        && values.browser.contains(&name)
    {
        return read;
    }
    let index = values
        .computed
        .iter()
        .filter(|(attribute, _)| attribute.starts_with("rahti-value"))
        .count();
    let attribute = computed_attribute(index);
    values.computed.push((attribute.clone(), expr.clone()));
    format!("pp.props.{}", prop_name(&attribute))
}

/// `card.title`, a name and the fields after it, as the browser reads it:
/// `card` and `pp.props.card.title`. `None` for anything else.
fn browser_read(toks: &[TokenTree]) -> Option<(String, String)> {
    let Some(TokenTree::Ident(ident)) = toks.first() else {
        return None;
    };
    let path = toks[1..].chunks(2).all(
        |pair| matches!(pair, [TokenTree::Punct(dot), TokenTree::Ident(_)] if dot.as_char() == '.'),
    );
    if !path {
        return None;
    }
    let fields: String = toks[1..]
        .chunks(2)
        .map(|pair| format!(".{}", pair[1]))
        .collect();
    let name = ident.to_string();
    let read = format!(
        "pp.props.{}{fields}",
        prop_name(&parameter_attribute(&name))
    );
    Some((name, read))
}

/// A `{pp.props.…}` written alone in a client component's own markup, in
/// text or as an attribute's value, that reads a parameter: what it names
/// and where.
pub struct AloneRead {
    /// The parameter, as Rust names it: `card`.
    pub name: String,
    /// What the browser reads: `pp.props.card.title`.
    pub read: String,
    /// The attribute it is the value of, ` title`; `None` in text.
    pub attribute: Option<String>,
    pub span: Span,
}

/// Every `{pp.props.name}` and `{pp.props.name.field}` written alone in
/// `ops`, outside the children of a component tag, which read their
/// writer's scope.
pub fn alone_reads(ops: &[Op]) -> Vec<AloneRead> {
    let mut found = Vec::new();
    let mut read = |expr: &TokenStream, attribute: Option<&str>| {
        let toks: Vec<TokenTree> = expr.clone().into_iter().collect();
        if let Some((name, written)) = browser_read(&toks) {
            found.push(AloneRead {
                name,
                read: written,
                attribute: attribute.map(str::to_string),
                span: toks[0].span(),
            });
        }
    };
    for op in ops {
        match op {
            Op::Text(expr) => read(expr, None),
            Op::Attr { name, expr, .. } => read(expr, Some(name)),
            Op::OpenTag(attrs) => {
                for attr in attrs {
                    if let TagAttr::Value { name, expr, .. } = attr {
                        read(expr, Some(name));
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// A `Callback` parameter written alone in text, or as the value of an
/// attribute no event names: a function, which renders as nothing a reader
/// means. Its tag's handler calls it, `onclick={pp.props.onPick(id)}`.
pub fn callback_as_value(ops: &[Op], callbacks: &[String]) -> Option<Error> {
    alone_reads(ops).into_iter().find_map(|read| {
        let event = read
            .attribute
            .as_deref()
            .is_some_and(|name| name.trim().starts_with("on"));
        (callbacks.contains(&read.name) && !event).then(|| Error {
            span: read.span,
            msg: crate::authoring::callback_as_value(&read.read, read.attribute.as_deref()),
        })
    })
}

/// The attribute a body's `let` is handed as, `user_label` as `user-label`:
/// `None` for a name that is no `let`, or one a tag reads as its own.
pub fn derived_attribute(name: &str, lets: &[String]) -> Option<String> {
    let attribute = parameter_attribute(name);
    (lets.iter().any(|own| own == name)
        && !TAG_ATTRIBUTES.contains(&attribute.as_str())
        && !attribute.starts_with("rahti-"))
    .then_some(attribute)
}

/// A component's tag takes its props by value, as a call takes its
/// arguments, so a Rust value read twice in one template would be moved by
/// the first tag and gone for the second, or for the text after it. Each
/// prop whose value is read anywhere else in the template is handed a
/// clone; a value read once is moved, as written, and costs nothing.
pub fn share_repeated(ops: &mut [Op]) {
    let mut reads: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    count_reads(ops, &mut reads);
    clone_repeated(ops, &reads);
}

/// The Rust value a read starts from: `item` in `(item.name)`.
fn read_root(expr: &TokenStream) -> Option<String> {
    let mut first = expr.clone().into_iter().next()?;
    while let TokenTree::Group(group) = &first {
        if group.delimiter() != Delimiter::Parenthesis {
            return None;
        }
        first = group.stream().into_iter().next()?;
    }
    match first {
        TokenTree::Ident(name) if name != "true" && name != "false" => Some(name.to_string()),
        _ => None,
    }
}

fn count_reads(ops: &[Op], reads: &mut std::collections::HashMap<String, usize>) {
    fn read(reads: &mut std::collections::HashMap<String, usize>, expr: &TokenStream) {
        if let Some(root) = read_root(expr) {
            *reads.entry(root).or_default() += 1;
        }
    }
    for op in ops {
        match op {
            Op::Text(expr) | Op::ScriptText(expr) | Op::Attr { expr, .. } => read(reads, expr),
            Op::ScriptData(exprs) => exprs.iter().for_each(|expr| read(reads, expr)),
            Op::OpenTag(attrs) => {
                for attr in attrs {
                    match attr {
                        TagAttr::Value { expr, .. } | TagAttr::Spread(expr) => read(reads, expr),
                        TagAttr::Literal { .. } => {}
                    }
                }
            }
            Op::Component(call) => {
                call.props.iter().for_each(|(_, value)| read(reads, value));
                if let Some(children) = &call.children {
                    count_reads(children, reads);
                }
            }
            Op::ClientTag(tag) => {
                for prop in &tag.props {
                    if let ClientProp::Server { expr, .. } = prop {
                        read(reads, expr);
                    }
                }
                if let Some(children) = &tag.children {
                    count_reads(children, reads);
                }
            }
            Op::Static(_) | Op::Children | Op::DollarGuard => {}
        }
    }
}

fn clone_repeated(ops: &mut [Op], reads: &std::collections::HashMap<String, usize>) {
    for op in ops {
        match op {
            Op::Component(call) => {
                for (_, value) in &mut call.props {
                    if read_root(value).is_some_and(|root| reads[&root] > 1) {
                        let span = value
                            .clone()
                            .into_iter()
                            .next()
                            .map_or_else(Span::call_site, |first| first.span());
                        let mut cloned = proc_macro2::Group::new(
                            Delimiter::Parenthesis,
                            quote::quote_spanned! {span=> ::rahti::client::__share(&#value) },
                        );
                        cloned.set_span(span);
                        *value = TokenTree::Group(cloned).into();
                    }
                }
                if let Some(children) = &mut call.children {
                    clone_repeated(children, reads);
                }
            }
            Op::ClientTag(tag) => {
                if let Some(children) = &mut tag.children {
                    clone_repeated(children, reads);
                }
            }
            _ => {}
        }
    }
}

/// Register a binding `into_client` wrote.
fn note(
    code: &mut Vec<ClientSource>,
    binding: &str,
    expr: &TokenStream,
    attribute: Option<&str>,
    component: Option<&str>,
) {
    let span = expr
        .clone()
        .into_iter()
        .next()
        .map_or_else(Span::call_site, |tt| tt.span());
    code.push(ClientSource {
        kind: ClientKind::Expression,
        key: binding.to_string(),
        source: binding.to_string(),
        span,
        tokens: None,
        loops: Vec::new(),
        attribute: attribute.map(str::to_string),
        element: None,
        component: component.map(str::to_string),
        text: false,
    });
}

/// A `loading.rs` stands in for a page not yet here: HTML and nothing to run.
fn check_loading(parsed: &Parsed) -> Result<(), Error> {
    if let Some(code) = parsed.client_code.first() {
        return Err(Error {
            span: code.span,
            msg: crate::authoring::loading_code(match code.kind {
                ClientKind::Script => "a `<script>`",
                ClientKind::Handler => "a handler",
                ClientKind::Expression => "a binding",
            }),
        });
    }
    if let Some((tag, span)) = parsed.client_tags.first() {
        return Err(Error {
            span: *span,
            msg: crate::authoring::loading_code(&format!("`<{tag}>`, a client component")),
        });
    }
    Ok(())
}

/// Exactly one parent, optionally preceded by a doctype.
///
/// The parent is a literal element, one component tag, or a `<>…</>`
/// fragment. A document is the one shape that must stay literal: the doctype
/// prologue belongs to a template whose parent is `<html>`.
fn check_single_root(roots: &[Root], call_site: Span) -> Result<(), Error> {
    let parents: Vec<(String, Span)> = roots
        .iter()
        .filter_map(|r| match r {
            Root::Element(name, span) | Root::Component(name, span) | Root::Client(name, span) => {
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
                "rahti[RAHTI_ONE_ROOT]: `html!` renders a single parent element, and this template has {} \
                 ({names}).\n  Wrap them in one element (`<div>`, `<section>`, `<main>`), \
                 the way a React component returns a single parent.",
                parents.len()
            ),
        });
    }

    if let Some(Root::Loose(span, what)) = roots.iter().find(|r| matches!(r, Root::Loose(..))) {
        return Err(Error {
            span: *span,
            msg: format!(
                "rahti[RAHTI_ONE_ROOT]: {what} sits outside the parent element.\n  \
                 Everything a template renders goes inside its single parent element."
            ),
        });
    }

    if parents.is_empty() {
        return Err(Error {
            span: call_site,
            msg: "rahti[RAHTI_ONE_ROOT]: `html!` is empty: it must render one parent element."
                .into(),
        });
    }

    if roots.iter().any(|r| matches!(r, Root::Doctype))
        && let Some(Root::Component(name, span) | Root::Client(name, span)) = roots
            .iter()
            .find(|r| matches!(r, Root::Component(..) | Root::Client(..)))
    {
        return Err(Error {
            span: *span,
            msg: format!(
                "rahti[RAHTI_DOCUMENT_ROOT]: a document writes its root element literally, and `<{name}>` is \
                 a component.\n  A root layout's parent element is `<html>`: the \
                 doctype and the document element stay in the layout; components go \
                 inside them."
            ),
        });
    }
    Ok(())
}

/// A file has one scope, so its template carries at most one component
/// `<script>`. The runtime reads one and nothing else: a second would
/// compile, ship, and never run.
fn check_one_script(scripts: &[Span]) -> Result<(), Error> {
    let Some(second) = scripts.get(1) else {
        return Ok(());
    };
    Err(Error {
        span: *second,
        msg: format!(
            "rahti[RAHTI_SECOND_SCRIPT]: this template has {} `<script>`s; a file has one scope \
             and carries one script, inside its root.\n  Merge them into one `<script>`, or \
             give the second its own client component, a `#[component]` whose root element \
             holds it, written as its `<x-…>` tag.",
            scripts.len()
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
    /// Space or tab: something the author typed between two words.
    Space,
    /// A line break, so the gap is the indentation of the markup.
    Newline,
    /// No position information, which is what a tool that expands macros
    /// without the source reports. Words still need separating.
    Unknown,
}

/// What a binding is written on.
#[derive(Clone, Copy)]
enum On<'a> {
    /// In text, between tags.
    Text,
    /// An attribute of this element.
    Element(&'a str),
    /// A prop of this client component's tag.
    Client(&'a str),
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
    children_at: Option<usize>,
    /// Where each component `<script>` opens.
    scripts: Vec<Span>,
    client_code: Vec<ClientSource>,
    /// The `pp-for` of each `<template>` being parsed, outermost first.
    loops: Vec<String>,
    /// See [`Parsed::loops`].
    all_loops: Vec<String>,
    /// How many component tags' children the parser is inside.
    in_children: usize,
    /// The element depth of each component tag's children being parsed: a
    /// fragment at that depth stands directly between the tags.
    children_depth: Vec<usize>,
    /// How many `<template>`s the parser is inside.
    in_template: usize,
    /// The element depth of each loop row being parsed: an element at that
    /// depth stands at the top of a `<template pp-for>`'s row.
    loop_rows: Vec<usize>,
    /// The element depth of the children of each provider at the top of a
    /// loop row: the row is its elements, so text there has no place.
    row_providers: Vec<usize>,
    /// The elements being parsed, outermost first.
    open: Vec<String>,
    server_values: Vec<ServerValue>,
    slots: Vec<Span>,
    client_tags: Vec<(String, Span)>,
    root_element: Option<(Vec<String>, Vec<String>)>,
    /// In a `#[component]`'s template: its parameters and its body's `let`s,
    /// the Rust values its `pp.props` holds.
    own: Option<Vec<String>>,
    /// The template is a client component's definition: `{...pp.props.rest}`
    /// spreads the object a tag hands it, in the browser.
    client: bool,
    /// The first `pp.props` value the template reads that [`Parser::own`]
    /// does not hold, and where.
    undeclared: std::cell::RefCell<Option<(String, Span)>>,
    /// The first value the server renders that ends in `.length`, which a
    /// Rust value has no field for: the path as written, and where.
    length: std::cell::RefCell<Option<(String, Span)>>,
}

/// The Rust value `pp.props.user.name` reads, `user.name`: the tokens
/// after `pp.props.`, when every one after it is a `.` and a name. Anything
/// else (an operator, a call, a literal, `pp.props` alone) is JavaScript.
pub fn props_path(stream: &TokenStream) -> Option<TokenStream> {
    let toks: Vec<TokenTree> = stream.clone().into_iter().collect();
    // `{pp.props.$value}` in a `macro_rules!`: the value the macro is handed.
    if let [
        TokenTree::Ident(pp),
        TokenTree::Punct(first),
        TokenTree::Ident(props),
        TokenTree::Punct(second),
        TokenTree::Group(value),
    ] = toks.as_slice()
        && pp == "pp"
        && props == "props"
        && first.as_char() == '.'
        && second.as_char() == '.'
        && value.delimiter() == Delimiter::None
    {
        return Some(value.stream());
    }
    match toks.as_slice() {
        [
            TokenTree::Ident(pp),
            TokenTree::Punct(first),
            TokenTree::Ident(props),
            TokenTree::Punct(second),
            TokenTree::Ident(_),
            ..,
        ] if pp == "pp"
            && props == "props"
            && first.as_char() == '.'
            && second.as_char() == '.' => {}
        _ => return None,
    }
    for pair in toks[5..].chunks(2) {
        match pair {
            [TokenTree::Punct(dot), TokenTree::Ident(_)] if dot.as_char() == '.' => {}
            _ => return None,
        }
    }
    // The first name is the browser's, `userName`; the Rust value is
    // `user_name`. The fields after it are the value's own.
    let TokenTree::Ident(first) = &toks[4] else {
        unreachable!("matched above");
    };
    // `pp.props.type` reads a parameter declared `r#type`.
    let rust = raw_if_keyword(proc_macro2::Ident::new(
        &rust_name(&first.to_string()),
        first.span(),
    ));
    Some(
        std::iter::once(TokenTree::Ident(rust))
            .chain(toks[5..].iter().cloned())
            .collect(),
    )
}

/// Whether quoted text holds what looks like a value to interpolate, which
/// a quoted value never is: `"Hi {pp.props.name}"`.
fn quotes_a_value(text: &str) -> bool {
    text.contains("{pp.props.")
}

/// `pp.props.children`, as [`props_path`] gives it: the `children: Html`
/// argument.
fn is_children_path(path: &TokenStream) -> bool {
    let mut tokens = path.clone().into_iter();
    matches!(
        (tokens.next(), tokens.next()),
        (Some(TokenTree::Ident(ident)), None) if ident == "children"
    )
}

impl Parser {
    /// The Rust value a `{…}` group reads, when it reads one: the group is
    /// `pp.props.` and a path, nothing else, and the path is the Rust value,
    /// `pp.props.user.name` as `user.name`. It is then written as a server
    /// value: the server renders it, or a client component sends it as a
    /// prop. Anything more in the braces is JavaScript.
    fn rust_value(&self, g: &proc_macro2::Group) -> Option<TokenStream> {
        let path = props_path(&g.stream())?;
        if let Some(own) = &self.own
            && let Some(TokenTree::Ident(first)) = path.clone().into_iter().next()
            && first != "children"
            && !own.iter().any(|own| {
                let first = first.to_string();
                own.strip_prefix("r#").unwrap_or(own) == first.strip_prefix("r#").unwrap_or(&first)
            })
        {
            self.undeclared
                .borrow_mut()
                .get_or_insert((first.to_string(), first.span()));
        }
        // A client definition reads it as JavaScript, where it is a count.
        if !self.client
            && let Some(TokenTree::Ident(last)) = path.clone().into_iter().last()
            && last == "length"
            && path.clone().into_iter().count() > 1
        {
            let written: String = g.stream().to_string().split_whitespace().collect();
            self.length
                .borrow_mut()
                .get_or_insert((written, last.span()));
        }
        Some(path)
    }

    /// `{...attrs}` whose object is a Rust value: the server spread.
    fn rust_spread(&self, g: &proc_macro2::Group) -> Option<TokenStream> {
        if self.client {
            return None;
        }
        let toks: Vec<TokenTree> = g.stream().into_iter().collect();
        let dots = toks
            .iter()
            .take_while(|tt| matches!(tt, TokenTree::Punct(p) if p.as_char() == '.'))
            .count();
        if dots != 3 {
            return None;
        }
        let path: TokenStream = toks[3..].iter().cloned().collect();
        props_path(&path)
    }

    /// Whether the token `n` ahead is a `{pp.props.…}` group, a Rust value.
    fn rust_value_at(&self, n: usize) -> bool {
        matches!(self.peek_at(n), Some(TokenTree::Group(g)) if props_path(&g.stream()).is_some())
    }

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

    fn server_value(&mut self, span: Span, what: ServerUse) {
        self.server_values.push(ServerValue { span, what });
    }

    /// Read a leading `@component "name"`, if there is one.
    ///
    /// Nobody writes this by hand. `#[component]` injects it in front of the
    /// markup the function ends with, so the template knows it is that
    /// component's own, which is the one thing a proc macro cannot see from
    /// the inside. `@` opens nothing in the grammar, so a template that
    /// starts with one is unambiguously the attribute talking.
    /// Read `[user_name count]` after `@component "key"`: the parameters of
    /// the component the template is the markup of, then, in a second list,
    /// its body's top-level `let`s. `#[component]` writes both; a list left
    /// out is empty.
    fn parameter_list(&mut self) -> Option<Vec<String>> {
        match self.peek() {
            Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Bracket => {
                let names = group
                    .stream()
                    .into_iter()
                    .filter_map(|tt| match tt {
                        TokenTree::Ident(ident) => Some(ident.to_string()),
                        _ => None,
                    })
                    .collect();
                self.next();
                Some(names)
            }
            _ => None,
        }
    }

    /// `@client`, and nothing after it: a flag the template is written with.
    fn named_flag(&mut self, flag: &str) -> bool {
        let written = self.is_punct(0, '@')
            && matches!(self.peek_at(1), Some(TokenTree::Ident(ident)) if ident == flag);
        if written {
            self.next();
            self.next();
        }
        written
    }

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
            if self.row_providers.last() == Some(&self.depth)
                && self.peek().is_some()
                && !self.is_punct(0, '<')
            {
                return Err(Error {
                    span: self.span_now(),
                    msg: crate::authoring::provider_row_text(),
                });
            }
            match self.peek() {
                None => return Ok(()),
                // `</` belongs to our caller.
                Some(TokenTree::Punct(p)) if p.as_char() == '<' && self.is_punct(1, '/') => {
                    return Ok(());
                }
                Some(TokenTree::Punct(p)) if p.as_char() == '<' => self.element(ops)?,
                // `{name}` naming a Rust value: rendered here, as `{pp.props.name}` is.
                Some(TokenTree::Group(g))
                    if g.delimiter() == Delimiter::Brace && self.rust_value(g).is_some() =>
                {
                    let g = g.clone();
                    let value = self.rust_value(&g).expect("checked by the guard");
                    self.next();
                    if is_children_path(&value) {
                        self.mark_root(Root::Loose(g.span(), "`{pp.props.children}`"));
                        self.children_at.get_or_insert(ops.len());
                        ops.push(Op::Children);
                    } else {
                        self.mark_root(Root::Loose(g.span(), "`{pp.props.…}`"));
                        ops.push(Op::Text(value));
                    }
                }
                // `{expr}`: the client runtime's, copied through untouched.
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    let g = g.clone();
                    let source = binding_source(&g)?;
                    let span = g.span();
                    if let Some(msg) = crate::authoring::binding_mistake(None, &source) {
                        return Err(Error { span, msg });
                    }
                    self.next();
                    self.mark_root(Root::Loose(span, "`{expr}`"));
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

    /// Does the token `n` ahead close off a run of text?
    fn ends_text_run(&self, n: usize) -> bool {
        match self.peek_at(n) {
            None => true,
            Some(TokenTree::Punct(p)) => p.as_char() == '<',
            Some(TokenTree::Group(g)) => g.delimiter() == Delimiter::Brace,
            _ => false,
        }
    }

    /// Text written the way it is in HTML: `<h1>Rahti</h1>`.
    ///
    /// Each token knows its own source text; what a token stream forgets is
    /// the space between them, and that is what [`Parser::gap`] works out
    /// from the positions.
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
    /// An index outside the template reads as a line break: text at the very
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
        if self.depth == 0 && self.in_children == 0 {
            self.roots.push(root);
        }
    }

    /// The element a tag is written in, when it is one that holds no custom
    /// element.
    fn inside_no_custom_element(&self) -> Option<&str> {
        self.open
            .iter()
            .rev()
            .find(|name| NO_CUSTOM_ELEMENT_IN.contains(&name.as_str()))
            .map(String::as_str)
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

        // A context provider, `<Theme.Provider value={theme}>`, is an
        // element the runtime reads by its name, written with its case.
        let provider = name.contains('.');
        if provider && !name.to_ascii_lowercase().ends_with(".provider") {
            return Err(Error {
                span: open,
                msg: crate::authoring::dotted_tag(&name),
            });
        }

        // A capital letter opens a server component, exactly as in JSX: no
        // HTML tag starts uppercase, and a custom element carries a hyphen.
        if !provider && name.starts_with(|c: char| c.is_ascii_uppercase()) {
            return self.component(name, open, ops);
        }

        if name == DYNAMIC_TAG {
            return self.client_tag(name, open, ops);
        }
        if let Some(function) = tag_component(&name) {
            return Err(Error {
                span: open,
                msg: crate::authoring::client_tag_written(&name, &function),
            });
        }

        if name == "slot" {
            self.slots.push(open);
        }

        self.mark_root(Root::Element(name.clone(), open));
        let is_root = self.depth == 0 && self.in_children == 0;

        if name == "frame" {
            return Err(Error {
                span: open,
                msg: crate::authoring::frame_element(),
            });
        }
        let row_provider = provider && self.loop_rows.last() == Some(&self.depth);

        let mut markup = format!("<{name}");
        let attrs = self.tag_attributes(&name)?;
        // A bare `<script>` is a component script, compiled ahead of time. One
        // with a `type` is a data block, written as it stands.
        if name == "script" {
            self.refuse_script_attributes(&attrs, open)?;
        }
        let component_script = name == "script" && attrs.is_empty();
        if component_script && (self.in_children > 0 || self.in_template > 0) {
            return Err(Error {
                span: open,
                msg: crate::authoring::script_not_in_root(self.in_children > 0),
            });
        }
        // What a `<template pp-for="…">` repeats reads its loop variables.
        let looped = attr_literal(&attrs, "pp-for")
            .filter(|_| name == "template")
            .map(|value| normalize_newlines(&value));
        if looped.is_some() && attrs.len() > 1 {
            let other = attrs
                .iter()
                .find_map(|attr| match attr {
                    TagAttr::Literal { name, .. } | TagAttr::Value { name, .. }
                        if name != "pp-for" =>
                    {
                        Some(format!("`{name}`"))
                    }
                    TagAttr::Literal { .. } | TagAttr::Value { .. } => None,
                    _ => Some("a spread".to_string()),
                })
                .unwrap_or_default();
            return Err(Error {
                span: open,
                msg: crate::authoring::loop_template_attribute(&other),
            });
        }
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
        }
        emit_attributes(attrs, &mut markup, ops);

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
            self.scripts.push(open);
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
            self.open.push(name.clone());
            let template = name == "template";
            if template {
                self.in_template += 1;
            }
            let pushed_loop = looped.is_some();
            // A `<template>` that is no loop is inert: the runtime never
            // reads into it, so a binding in it has nothing to write.
            let inert = template && !pushed_loop;
            let bound_before = self.client_code.len();
            if let Some(directive) = looped {
                self.all_loops.push(directive.clone());
                self.loops.push(directive);
                self.loop_rows.push(self.depth);
            }
            if row_provider {
                self.row_providers.push(self.depth);
            }
            let nodes = self.nodes(ops);
            if row_provider {
                self.row_providers.pop();
            }
            if pushed_loop {
                self.loops.pop();
                self.loop_rows.pop();
            }
            if inert
                && nodes.is_ok()
                && let Some(code) = self.client_code.get(bound_before)
            {
                return Err(Error {
                    span: code.span,
                    msg: crate::authoring::binding_in_inert_template(),
                });
            }
            if template {
                self.in_template -= 1;
            }
            self.open.pop();
            self.depth -= 1;
            nodes?;
        }

        self.close_tag(&name, open)?;
        ops.push(Op::Static(format!("</{name}>")));
        Ok(())
    }

    /// `</name>`, which must close the tag opened at `open`.
    fn close_tag(&mut self, name: &str, open: Span) -> Result<(), Error> {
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
        Ok(())
    }

    /// A `<script>` with attributes is a data block: `type` naming no script
    /// language, so the browser never runs it and the runtime keeps its text.
    /// Code the browser would run is the file's one script, written bare,
    /// except in a document's `<head>`: that is served as written, outside
    /// every template the runtime renders, and loads the entry module.
    fn refuse_script_attributes(&self, attrs: &[TagAttr], open: Span) -> Result<(), Error> {
        if attrs.is_empty() || self.open.iter().any(|name| name == "head") {
            return Ok(());
        }
        let data = attrs.iter().any(|attr| match attr {
            TagAttr::Literal {
                name,
                value: Some(value),
            } if name == "type" => is_data_script_type(value),
            _ => false,
        });
        if data {
            return Ok(());
        }
        Err(Error {
            span: open,
            msg: crate::authoring::SCRIPT_WITH_ATTRIBUTES.into(),
        })
    }

    /// The body of a `<script>` or `<style>`, up to its closing tag.
    ///
    /// HTML calls these raw text elements: nothing inside is markup, and
    /// `&lt;` inside a script is a literal `&lt;`. The author writes the
    /// body as one raw string literal, so it arrives exactly as written:
    /// comments, quotes and template literals included, with no `{…}`
    /// binding, which in JavaScript is a block and in CSS is a rule.
    ///
    /// A data `<script>` is written as text, or as one Rust value,
    /// `{pp.props.data}`, rendered as JSON through `::rahti::RenderJs`.
    /// `<style>` is copied as written: `@media` and the brace of a
    /// `@keyframes` block are CSS, not Rust.
    fn raw_text(&mut self, name: &str, ops: &mut Vec<Op>) -> Result<(), Error> {
        if name == "script"
            && let Some(TokenTree::Group(group)) = self.peek()
            && group.delimiter() == Delimiter::Brace
        {
            let (group, span) = (group.clone(), group.span());
            let Some(value) = props_path(&group.stream()) else {
                return Err(Error {
                    span,
                    msg: crate::authoring::DATA_SCRIPT_VALUE.into(),
                });
            };
            self.next();
            if !self.closes_raw_text(name) {
                return self.err("rahti: a data `<script>` holds one value, `{pp.props.data}`");
            }
            self.server_value(span, ServerUse::Script);
            ops.push(Op::ScriptText(value));
            return Ok(());
        }
        let Some((contents, _)) = self.raw_body(name)? else {
            return Ok(());
        };
        if name == "script" {
            ops.push(Op::Static(contents));
            return Ok(());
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
            // a `"#` (`"#fff"`, `querySelector("#id")`) can end the body.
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
                     written (quotes, `\"#fff\"`, template literals and comments included), \
                     and a route file's script reads a Rust value as `pp.props.name`. Only a body \
                     that contains `\"##` needs a third `#`."
                ),
            });
        };
        Ok(Some((contents, span)))
    }

    /// A component script, compiled ahead of time and registered: the
    /// template carries only `<script pp-script="key" pp-data='[…]'></script>`.
    /// The runtime runs the registered function with the `{pp.props.…}` values from
    /// `pp-data`, in order, as `__pp_server`.
    fn component_script(&mut self, mut markup: String, ops: &mut Vec<Op>) -> Result<(), Error> {
        let Some((body, span)) = self.raw_body("script")? else {
            markup.push('>');
            ops.push(Op::Static(markup));
            return Ok(());
        };
        let source = normalize_newlines(&body);
        if source.trim().is_empty() {
            markup.push('>');
            ops.push(Op::Static(markup));
            return Ok(());
        }

        let key = format!("s{:016x}", fnv1a64(&source));
        markup.push_str(&format!(" {SCRIPT_ATTR}=\"{key}\""));
        ops.push(Op::Static(markup));
        ops.push(Op::Static(">".into()));
        self.client_code.push(ClientSource {
            kind: ClientKind::Script,
            key,
            source,
            span,
            tokens: None,
            loops: self.loops.clone(),
            attribute: None,
            element: None,
            component: None,
            text: false,
        });
        Ok(())
    }

    /// Record a `{…}` binding written in this template: an `on…` attribute's
    /// is a handler, a `{...object}` spread's is the object after its `...`,
    /// and any other is an expression. The key is the source the runtime
    /// reads back off the template.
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
        let element = matches!(on, On::Element(_));
        let (kind, code) = match attr {
            Some(name) if element && is_native_event_name(name) => (ClientKind::Handler, inner),
            None if inner.starts_with("...") => (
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
            attribute: attr.map(str::to_string),
            element: match on {
                On::Element(tag) => Some(tag.to_string()),
                _ => None,
            },
            component: match on {
                On::Client(tag) => Some(tag.to_string()),
                _ => None,
            },
            text: matches!(on, On::Text) && attr.is_none(),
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
                None => return self.err("rahti: unterminated doctype: expected `>`"),
            }
        }
        ops.push(Op::Static(format!("<!{}>", words.join(" "))));
        Ok(())
    }

    /// `<> … </>`: a fragment, several roots for one template.
    ///
    /// JSX's answer to a template that renders siblings. It writes nothing of
    /// its own: the siblings land where the template is placed, which only
    /// server markup can do. Anywhere deeper siblings need no wrapper at all,
    /// so the form is refused there.
    fn fragment(&mut self, ops: &mut Vec<Op>, open: Span) -> Result<(), Error> {
        let between_tags = self.children_depth.last() == Some(&self.depth);
        if (self.depth > 0 || self.in_children > 0) && !between_tags {
            return Err(Error {
                span: open,
                msg: "rahti[RAHTI_FRAGMENT]: `<>` opens a fragment, and a fragment is a template's root.\n  \
                      Inside an element, siblings need no wrapper: write them directly.\n  \
                      For a literal less-than sign in text, write `&lt;`."
                    .into(),
            });
        }
        self.next(); // '>'
        if between_tags {
            // Its siblings are the component's children, written out.
            self.nodes(ops)?;
        } else {
            self.mark_root(Root::Fragment(open));
            self.depth += 1;
            self.nodes(ops)?;
            self.depth -= 1;
        }

        // `</>`
        if !(self.is_punct(0, '<') && self.is_punct(1, '/') && self.is_punct(2, '>')) {
            return Err(Error {
                span: open,
                msg: "rahti: `<>` is never closed: expected `</>`".into(),
            });
        }
        self.next();
        self.next();
        self.next();
        Ok(())
    }

    /// The markup between a component's tags, parsed in this template: it
    /// reads this template's scope wherever the component places it.
    fn children(&mut self, name: &str, open: Span) -> Result<Vec<Op>, Error> {
        let mut ops = Vec::new();
        self.in_children += 1;
        self.children_depth.push(self.depth);
        self.open.push(name.to_string());
        let nodes = self.nodes(&mut ops);
        self.open.pop();
        self.children_depth.pop();
        self.in_children -= 1;
        nodes?;
        self.close_tag(name, open)?;
        Ok(ops)
    }

    /// `<Card title="…" count={pp.props.n}>…</Card>`: a component call.
    ///
    /// The tag names a `#[component]` function; props name its parameters,
    /// by their Rust names. Children become the `children` argument. A
    /// self-closing tag passes no `children` at all, which is the shape for
    /// a component that declares none. Whether the component renders on the
    /// server or in the browser is its own: the call is written the same.
    fn component(&mut self, name: String, open: Span, ops: &mut Vec<Op>) -> Result<(), Error> {
        let name_span = self.last;
        if name.contains('-') {
            return Err(Error {
                span: name_span,
                msg: format!(
                    "rahti: `<{name}>` starts with a capital but carries a `-`.\n  \
                     A component is its function's PascalCase name: `<UserCard>`."
                ),
            });
        }
        self.mark_root(Root::Component(name.clone(), open));
        let ident = proc_macro2::Ident::new(&name, name_span);
        let server_only = self
            .inside_no_custom_element()
            .map(|container| ServerOnly::Container(container.to_string()));
        let (props, client) = self.component_props(&name)?;

        if self.is_punct(0, '/') {
            self.next(); // '/'
            if !self.is_punct(0, '>') {
                return self.err("rahti: expected `>` after `/`");
            }
            self.next();
            ops.push(Op::Component(ComponentCall {
                name: ident,
                props,
                client,
                server_only,
                children: None,
            }));
            return Ok(());
        }

        if !self.is_punct(0, '>') {
            return self.err(format!("rahti: expected `>` or `/>` to close `<{name}`"));
        }
        self.next();
        let children = self.children(&name, open)?;
        ops.push(Op::Component(ComponentCall {
            name: ident,
            props,
            client,
            server_only,
            children: Some(children),
        }));
        Ok(())
    }

    /// The props of a component tag, in written order: the Rust values, and
    /// what the tag hands the browser.
    ///
    /// A Rust prop's value is a Rust expression: a literal as written
    /// (`title="…"`, `count=3`), or `{pp.props.name}`. A bare prop is JSX's boolean
    /// shorthand: `<Card wide>` passes `wide: true`. A `{…}` value is the
    /// writer's client code, handed to a client component: a callback
    /// (`on_pick`), another prop, `key` or `pp-ref`.
    #[allow(clippy::type_complexity)]
    fn component_props(
        &mut self,
        name: &str,
    ) -> Result<(Vec<(proc_macro2::Ident, TokenStream)>, Vec<ClientProp>), Error> {
        let tag = component_tag(name);
        let mut props = Vec::new();
        let mut client: Vec<ClientProp> = Vec::new();
        loop {
            if self.peek().is_none() {
                return self.err(format!(
                    "rahti: unterminated `<{name}`: expected `>` or `/>`"
                ));
            }
            if self.is_punct(0, '>') || (self.is_punct(0, '/') && self.is_punct(1, '>')) {
                return Ok((props, client));
            }

            // `{...pp.props.attrs}`: server attributes, which a component
            // takes as one prop.
            let server_spread = match self.peek() {
                Some(TokenTree::Group(g)) => {
                    let toks: Vec<TokenTree> = g.stream().into_iter().collect();
                    let dots = toks
                        .iter()
                        .take_while(|tt| matches!(tt, TokenTree::Punct(p) if p.as_char() == '.'))
                        .count();
                    let rest: TokenStream = toks.iter().skip(dots).cloned().collect();
                    (dots == 3)
                        .then(|| props_path(&rest))
                        .flatten()
                        .and_then(|path| path.into_iter().next())
                }
                _ => None,
            };
            if let Some(value) = server_spread {
                let prop = browser_name(&value.to_string());
                return self.err(format!(
                    "rahti[RAHTI_SPREAD_ON_COMPONENT]: `{{...pp.props.{prop}}}` on `<{name}>` spreads server \
                     attributes, and a component's props are named.\n  Declare `{value}: rahti::Attrs` on \
                     `{name}`, pass it as one prop, `<{name} {value}={{pp.props.{prop}}} />`, and spread it \
                     on the element inside `{name}` with `{{...pp.props.{prop}}}`. A client component \
                     takes no `Attrs`: spread the writer's JavaScript object on its tag, `{{...rest}}`.\n  \
                     run: cargo rahti explain RAHTI_SPREAD_ON_COMPONENT"
                ));
            }
            // `{...rest}`: the writer's object, every key of it a prop of the
            // client component, as JSX spreads one. A prop written by name
            // wins over the same key, and `key` and `children` are never
            // spread. A server component has no browser to read it in: the
            // tag is then refused as handing it client code.
            if self.brace_at(0) {
                let Some(TokenTree::Group(g)) = self.next() else {
                    unreachable!("checked by `brace_at`");
                };
                let source = client_spread_source(&g)?;
                if let Some(msg) = crate::authoring::binding_mistake(None, &source) {
                    return Err(Error {
                        span: g.span(),
                        msg,
                    });
                }
                if client
                    .iter()
                    .any(|written| matches!(written, ClientProp::Spread { .. }))
                {
                    return Err(Error {
                        span: g.span(),
                        msg: format!(
                            "rahti: `<{name}>` spreads two objects; a tag spreads one.\n  \
                             Join them in the script, `const props = {{ ...a, ...b }};`, and \
                             write `{{...props}}`."
                        ),
                    });
                }
                self.record_binding(On::Client(&tag), None, &source, &g);
                client.push(ClientProp::Spread {
                    source,
                    span: g.span(),
                });
                continue;
            }

            let prop = match self.next() {
                Some(TokenTree::Ident(id)) => id,
                Some(other) => {
                    return Err(Error {
                        span: other.span(),
                        msg: format!(
                            "rahti: expected a prop name on `<{name}>`.\n  \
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
            let hyphenated = self.is_punct(0, '-') || self.is_punct(0, ':');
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
            let bound = self.is_punct(0, '=') && self.brace_at(1);
            // A quoted value is a Rust string, `once="yes"`, and
            // `{pp.props.online}` a Rust value: only client code can be a
            // handler.
            let binding = bound && !self.rust_value_at(1);
            if let Some(msg) = crate::authoring::client_prop_mistake(name, &html_name, binding) {
                return Err(Error {
                    span: prop.span(),
                    msg,
                });
            }
            let tag_attribute = TAG_ATTRIBUTES.contains(&html_name.as_str()) && html_name != "slot";
            if hyphenated && !tag_attribute {
                return Err(Error {
                    span: prop.span(),
                    msg: crate::authoring::component_attribute(name, &html_name),
                });
            }
            // What the browser reads it by: `on_pick` is `on-pick`.
            let attribute = if tag_attribute {
                html_name.clone()
            } else {
                html_name.replace('_', "-")
            };
            if client
                .iter()
                .any(|written| written.name() == Some(attribute.as_str()))
                || props.iter().any(|(written, _)| *written == prop)
            {
                return Err(Error {
                    span: prop.span(),
                    msg: format!(
                        "rahti: `{html_name}` is written twice on `<{name}>`; a tag hands each prop once."
                    ),
                });
            }

            if bound {
                self.next(); // '='
                let Some(TokenTree::Group(g)) = self.next() else {
                    unreachable!("checked by `brace_at`");
                };
                // `count={3}`, `open={false}`, `offset={-3}`: a literal, which
                // means the same in Rust and in JavaScript, fills a Rust
                // parameter or a `Prop` alike.
                if !attribute.starts_with("on-")
                    && !matches!(attribute.as_str(), "key" | "pp-ref")
                    && let Some(literal) = braced_literal(&g)?
                {
                    let (value, source) = literal;
                    let at = g.span();
                    let source = format!("{{{source}}}");
                    props.push((
                        prop,
                        quote::quote_spanned! {at=>
                            ::rahti::client::TagLiteral::__literal(#value, #source)
                        },
                    ));
                    continue;
                }
                // `title={heading}` with a Rust `heading`: a Rust prop, as
                // `title={pp.props.heading}` is.
                if !attribute.starts_with("on-")
                    && !matches!(attribute.as_str(), "key" | "pp-ref")
                    && let Some(value) = self.rust_value(&g)
                {
                    // A type error is at the value's name, as it is in markup.
                    let at = value
                        .clone()
                        .into_iter()
                        .next()
                        .map_or(g.span(), |first| first.span());
                    let mut value = proc_macro2::Group::new(Delimiter::Parenthesis, value);
                    value.set_span(at);
                    props.push((prop, TokenTree::Group(value).into()));
                    continue;
                }
                let source = binding_source(&g)?;
                if let Some(msg) = crate::authoring::binding_mistake(Some(&attribute), &source) {
                    return Err(Error {
                        span: g.span(),
                        msg,
                    });
                }
                let source = object_in_parentheses(source);
                self.record_binding(On::Client(&tag), Some(&attribute), &source, &g);
                client.push(ClientProp::Binding {
                    name: attribute,
                    source,
                    span: g.span(),
                });
                continue;
            }
            if html_name == "pp-ref" {
                return self.err(format!(
                    "rahti: `pp-ref` on `<{name}>` names a ref of the writer: `pp-ref={{box}}`."
                ));
            }
            if attribute.starts_with("on-") && !self.is_punct(0, '=') {
                return Err(Error {
                    span: prop.span(),
                    msg: crate::authoring::handler_as_text(&attribute),
                });
            }

            if !self.is_punct(0, '=') {
                // `<Card wide>`: JSX's boolean shorthand, `wide={true}`.
                let at = prop.span();
                props.push((
                    prop,
                    quote::quote_spanned! {at=>
                        ::rahti::client::TagLiteral::__literal(true, "{true}")
                    },
                ));
                continue;
            }
            self.next(); // '='

            match self.peek().cloned() {
                Some(TokenTree::Literal(lit)) => {
                    if attribute.starts_with("on-") {
                        return Err(Error {
                            span: lit.span(),
                            msg: crate::authoring::handler_as_text(&attribute),
                        });
                    }
                    let repr = lit.to_string();
                    if unquote(&repr).is_none() {
                        return Err(Error {
                            span: lit.span(),
                            msg: crate::authoring::unbraced_literal(name, &html_name, &repr),
                        });
                    }
                    self.next();
                    if unquote(&repr).is_some_and(|text| quotes_a_value(&text)) {
                        return Err(Error {
                            span: lit.span(),
                            msg: crate::authoring::server_value_in_text(&html_name),
                        });
                    }
                    if html_name == "key" {
                        let span = lit.span();
                        let repr = lit.to_string();
                        let value = unquote(&repr).unwrap_or(repr);
                        client.push(ClientProp::Literal {
                            name: attribute,
                            value: Some(value),
                            span,
                        });
                        continue;
                    }
                    props.push((prop, TokenTree::Literal(lit).into()));
                }
                Some(TokenTree::Ident(word)) if word == "true" || word == "false" => {
                    return Err(Error {
                        span: word.span(),
                        msg: crate::authoring::unbraced_literal(
                            name,
                            &html_name,
                            &word.to_string(),
                        ),
                    });
                }
                Some(TokenTree::Punct(minus)) if minus.as_char() == '-' => {
                    let written = match self.peek_at(1) {
                        Some(TokenTree::Literal(lit)) => format!("-{lit}"),
                        _ => "-…".to_string(),
                    };
                    return Err(Error {
                        span: minus.span(),
                        msg: crate::authoring::unbraced_literal(name, &html_name, &written),
                    });
                }
                _ => {
                    return self.err(format!(
                        "rahti: `{html_name}` needs a value: `\"text\"`, a braced literal such as `{{3}}` or `{{false}}`, `{{pp.props.name}}` or `{{…}}`"
                    ));
                }
            }
        }
    }

    /// `<x-card label="New" rows={pp.props.rows} on-pick={(v) => setPicked(v)}>`: a
    /// client component's tag.
    ///
    /// Everything on it is a prop but `key`, `pp-ref` and `slot`. A string
    /// is written as the attribute, a `{…}` is the writer's client code, an
    /// `{pp.props.…}` a server value serialized for the prop, and `{...rest}` makes
    /// every key of the object a prop. The children are this template's
    /// markup, placed at the component's `<slot>`s.
    fn client_tag(&mut self, name: String, open: Span, ops: &mut Vec<Op>) -> Result<(), Error> {
        if let Some(container) = self.inside_no_custom_element() {
            return Err(Error {
                span: open,
                msg: crate::authoring::client_tag_in(&name, container),
            });
        }
        if name == CLIENT_TAG_PREFIX.trim_end_matches('-') || name.len() <= CLIENT_TAG_PREFIX.len()
        {
            return Err(Error {
                span: open,
                msg: "rahti: `<x->` names no component: write its tag, `<x-card>`.".into(),
            });
        }
        self.mark_root(Root::Client(name.clone(), open));
        self.client_tags.push((name.clone(), open));
        let props = self.client_props(&name)?;
        if name == DYNAMIC_TAG && !props.iter().any(|prop| prop.name() == Some("is")) {
            return Err(Error {
                span: open,
                msg: crate::authoring::DYNAMIC_WITHOUT_IS.into(),
            });
        }

        if self.is_punct(0, '/') {
            self.next(); // '/'
            if !self.is_punct(0, '>') {
                return self.err("rahti: expected `>` after `/`");
            }
            self.next();
            ops.push(Op::ClientTag(ClientTag {
                name,
                span: open,
                props,
                children: None,
            }));
            return Ok(());
        }
        if !self.is_punct(0, '>') {
            return self.err(format!("rahti: expected `>` or `/>` to close `<{name}`"));
        }
        self.next();
        let children = self.children(&name, open)?;
        ops.push(Op::ClientTag(ClientTag {
            name,
            span: open,
            props,
            children: Some(children),
        }));
        Ok(())
    }

    /// The props of a client component's tag, in written order.
    fn client_props(&mut self, tag: &str) -> Result<Vec<ClientProp>, Error> {
        let mut props: Vec<ClientProp> = Vec::new();
        loop {
            if self.peek().is_none() {
                return self.err(format!(
                    "rahti: unterminated `<{tag}`: expected `>` or `/>`"
                ));
            }
            if self.is_punct(0, '>') || (self.is_punct(0, '/') && self.is_punct(1, '>')) {
                return Ok(props);
            }

            // `{...object}`, which stands where a name would.
            if self.brace_at(0) {
                let Some(TokenTree::Group(g)) = self.next() else {
                    unreachable!("checked by `brace_at`");
                };
                let source = client_spread_source(&g)?;
                if let Some(msg) = crate::authoring::binding_mistake(None, &source) {
                    return Err(Error {
                        span: g.span(),
                        msg,
                    });
                }
                self.record_binding(On::Client(tag), None, &source, &g);
                props.push(ClientProp::Spread {
                    source,
                    span: g.span(),
                });
                continue;
            }

            let name_span = self.span_now();
            let name = self.attr_name()?;
            let bound = self.is_punct(0, '=') && self.brace_at(1);
            let binding = bound && !self.rust_value_at(1);
            if let Some(msg) = crate::authoring::client_prop_mistake(tag, &name, binding) {
                return Err(Error {
                    span: name_span,
                    msg,
                });
            }
            if props.iter().any(|prop| prop.name() == Some(name.as_str())) {
                return Err(Error {
                    span: name_span,
                    msg: format!(
                        "rahti: `{name}` is written twice on `<{tag}>`; a tag hands each prop once."
                    ),
                });
            }

            if !self.is_punct(0, '=') {
                props.push(ClientProp::Literal {
                    name,
                    value: None,
                    span: name_span,
                });
                continue;
            }
            self.next(); // '='

            match self.peek().cloned() {
                Some(TokenTree::Literal(_)) => {
                    let span = self.span_now();
                    let value = self.literal_text()?;
                    if name.starts_with("on-") {
                        return Err(Error {
                            span,
                            msg: crate::authoring::handler_as_text(&name),
                        });
                    }
                    if quotes_a_value(&value) {
                        return Err(Error {
                            span,
                            msg: crate::authoring::server_value_in_text(&name),
                        });
                    }
                    refuse_raw_brace(&value, span)?;
                    props.push(ClientProp::Literal {
                        name,
                        value: Some(value),
                        span,
                    });
                }
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    let source = binding_source(&g)?;
                    if let Some(msg) = crate::authoring::binding_mistake(Some(&name), &source) {
                        return Err(Error {
                            span: g.span(),
                            msg,
                        });
                    }
                    self.next();
                    let source = object_in_parentheses(source);
                    self.record_binding(On::Client(tag), Some(&name), &source, &g);
                    props.push(ClientProp::Binding {
                        name,
                        source,
                        span: g.span(),
                    });
                }
                _ => {
                    return self.err(format!(
                        "rahti: `{name}` needs a string literal, `{{expr}}` or `{{pp.props.name}}` as \
                         its value"
                    ));
                }
            }
        }
    }

    /// Everything between the tag name and the `>`, in written order.
    ///
    /// Collected before any of it is emitted, because one attribute decides
    /// how all of them are written: a `{...pp.props.spread}` anywhere in the tag means
    /// the open tag is assembled at runtime. See [`emit_attributes`].
    fn tag_attributes(&mut self, tag: &str) -> Result<Vec<TagAttr>, Error> {
        let mut attrs = Vec::new();
        let mut spread = false;

        loop {
            if self.peek().is_none() {
                return self.err("rahti: unterminated tag: expected `>` or `/>`");
            }
            if self.is_punct(0, '>') || (self.is_punct(0, '/') && self.is_punct(1, '>')) {
                return Ok(attrs);
            }

            // `{...attrs}` whose object is a Rust value: the server spread.
            if let Some(TokenTree::Group(g)) = self.peek()
                && g.delimiter() == Delimiter::Brace
                && let Some(path) = self.rust_spread(g)
            {
                let span = g.span();
                self.next();
                self.server_value(span, ServerUse::Spread);
                attrs.push(TagAttr::Spread(path));
                continue;
            }

            // `{...object}`: the client spread, written where an attribute
            // name goes, as the runtime reads it.
            if self.brace_at(0) {
                let Some(TokenTree::Group(g)) = self.next() else {
                    unreachable!("checked by `brace_at`");
                };
                let source = client_spread_source(&g)?;
                if spread {
                    return Err(Error {
                        span: g.span(),
                        msg: format!(
                            "rahti[RAHTI_SPREAD_SYNTAX]: `<{tag}>` spreads twice, and an element takes one \
                             `{{...object}}`.\n  Merge the objects in the script and spread the \
                             result: `const all = {{ ...first, ...second }};`."
                        ),
                    });
                }
                spread = true;
                if let Some(msg) = crate::authoring::binding_mistake(None, &source) {
                    return Err(Error {
                        span: g.span(),
                        msg,
                    });
                }
                self.record_binding(On::Element(tag), None, &source, &g);
                attrs.push(TagAttr::Literal {
                    name: source,
                    value: None,
                });
                continue;
            }

            let name_span = self.span_now();
            let name = self.attr_name()?;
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
                    if quotes_a_value(&value) {
                        return Err(Error {
                            span,
                            msg: crate::authoring::server_value_in_text(&name),
                        });
                    }
                    refuse_raw_brace(&value, span)?;
                    if value.to_ascii_lowercase().contains("__pp_") {
                        return Err(Error {
                            span,
                            msg: crate::authoring::runtime_name_in_value(&name),
                        });
                    }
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
                            attribute: None,
                            element: None,
                            component: None,
                            text: false,
                        });
                    }
                    attrs.push(TagAttr::Literal {
                        name,
                        value: Some(value),
                    });
                }
                // `{name}` naming a Rust value: the attribute as `{pp.props.name}`
                // writes it, or none at all.
                Some(TokenTree::Group(g))
                    if g.delimiter() == Delimiter::Brace
                        && !is_native_event_name(&name)
                        && !matches!(name.as_str(), "key" | "pp-ref")
                        && !tag.contains('.')
                        && self.rust_value(&g).is_some() =>
                {
                    let expr = self.rust_value(&g).expect("checked by the guard");
                    self.next();
                    let boolean = is_boolean_attribute(&name);
                    attrs.push(TagAttr::Value {
                        name,
                        expr,
                        boolean,
                    });
                }
                // `{expr}`: the client runtime binds this attribute.
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    let source = binding_source(&g)?;
                    if let Some(msg) = crate::authoring::binding_mistake(Some(&name), &source) {
                        return Err(Error {
                            span: g.span(),
                            msg,
                        });
                    }
                    if name == "selected" && tag == "option" {
                        return Err(Error {
                            span: g.span(),
                            msg: crate::authoring::BOUND_SELECTED.into(),
                        });
                    }
                    self.next();
                    self.record_binding(On::Element(tag), Some(&name), &source, &g);
                    attrs.push(TagAttr::Literal {
                        name,
                        value: Some(source),
                    });
                }
                _ => {
                    return self.err(format!(
                        "rahti: `{name}` needs a string literal, `{{expr}}` or `{{pp.props.name}}` as \
                         its value"
                    ));
                }
            }
        }
    }

    /// `div`, `x-card`, `Theme.Provider`: idents joined by `-` or `.`.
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
        // `<Theme.Provider value={theme}>`.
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

    /// `class`, `http-equiv`, `xlink:href`, `xml:space`: idents joined by
    /// `-` or `:`.
    ///
    /// `data-*` and `aria-*` may end in digits (`aria-level-2`), which arrive
    /// as literals rather than idents. And a `:` separates a namespace prefix
    /// from the attribute under it, which is how SVG carries `xlink:href`.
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

/// The literal value of the attribute `name` in `attrs`.
fn attr_literal(attrs: &[TagAttr], name: &str) -> Option<String> {
    attrs.iter().find_map(|attr| match attr {
        TagAttr::Literal {
            name: written,
            value: Some(value),
        } if written == name => Some(value.clone()),
        _ => None,
    })
}

/// A `type` that names no script language, as the runtime reads it: a data
/// block (`application/json`, `importmap`, `text/plain`), which the browser
/// never runs.
fn is_data_script_type(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    if value.is_empty() || value == "module" {
        return false;
    }
    let script = ["text/", "application/"].iter().any(|prefix| {
        value.strip_prefix(prefix).is_some_and(|rest| {
            let rest = rest.strip_prefix("x-").unwrap_or(rest);
            rest == "javascript" || rest == "ecmascript"
        })
    });
    !script
}

/// Turn a tag's attributes into writes.
///
/// Without a `{...pp.props.spread}`, every attribute folds into `markup`, which
/// becomes a single `push_str`, and only an `{pp.props.…}` survives as an op; a
/// dynamic attribute takes its name with it, since the value is what decides
/// whether the attribute exists.
///
/// With one, the tag is built at runtime through an `AttrList`, so a later
/// attribute replaces an earlier one, as the same line does in JSX. Only tags
/// that carry a spread pay for it.
fn emit_attributes(attrs: Vec<TagAttr>, markup: &mut String, ops: &mut Vec<Op>) {
    if !attrs.iter().any(|a| matches!(a, TagAttr::Spread(_))) {
        for attr in attrs {
            match attr {
                TagAttr::Literal { name, value } => {
                    markup.push(' ');
                    write_literal_attribute(markup, &name, value.as_deref());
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
            }
        }
        return;
    }

    // The tag name is already in `markup`, and it stays static: a spread
    // cannot rename an element.
    ops.push(Op::Static(std::mem::take(markup)));
    ops.push(Op::OpenTag(attrs));
}

/// `name="value"` as a template carries it: a native handler under its inert
/// `pp-on…` name, so the browser is never asked to compile it, and a client
/// spread (`{...rest}`) as the name it is written as.
pub fn write_literal_attribute(markup: &mut String, name: &str, value: Option<&str>) {
    if name.starts_with('{') {
        markup.push_str(name);
        return;
    }
    if is_native_event_name(name) {
        markup.push_str("pp-");
    }
    markup.push_str(name);
    if let Some(value) = value {
        markup.push_str("=\"");
        markup.push_str(&escape_attr(value));
        markup.push('"');
    }
}

/// The static markup of a client component's tag up to its `>`: every
/// literal and `{…}` prop, written in order. Each `{pp.props.…}` prop is left out,
/// for the caller to write where it stands; `None` stands in for it in the
/// returned pieces.
/// The attributes a component's tag hands the browser, `{…}` props, `key`
/// and `pp-ref`, as they are written after its name: ` key="{row.id}"`.
pub fn client_attributes(props: &[ClientProp]) -> String {
    let tag = ClientTag {
        name: String::new(),
        span: Span::call_site(),
        props: props.to_vec(),
        children: None,
    };
    let mut markup: String = client_tag_pieces(&tag)
        .into_iter()
        .filter_map(Result::ok)
        .collect();
    markup.remove(0); // `<`
    markup.pop(); // `>`
    markup
}

pub fn client_tag_pieces(tag: &ClientTag) -> Vec<Result<String, &ClientProp>> {
    let mut pieces = Vec::new();
    let mut markup = format!("<{}", tag.name);
    for prop in &tag.props {
        match prop {
            ClientProp::Literal { name, value, .. } => {
                markup.push(' ');
                markup.push_str(name);
                if let Some(value) = value {
                    markup.push_str("=\"");
                    markup.push_str(&escape_attr(value));
                    markup.push('"');
                }
            }
            ClientProp::Binding { name, source, .. } => {
                markup.push(' ');
                markup.push_str(name);
                markup.push_str("=\"");
                markup.push_str(&escape_attr(source));
                markup.push('"');
            }
            ClientProp::Spread { source, .. } => {
                markup.push(' ');
                markup.push_str(source);
            }
            ClientProp::Server { .. } => {
                pieces.push(Ok(std::mem::take(&mut markup)));
                pieces.push(Err(prop));
            }
        }
    }
    markup.push('>');
    pieces.push(Ok(markup));
    pieces
}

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
                  JavaScript object, written `{...object}`: three dots, then the object.\n  A \
                  binding is an attribute's value, `title={label}`, and a set of attributes \
                  computed in Rust is spread as `{...pp.props.attrs}`."
                    .into(),
        });
    }
    binding_source(g)
}

// ------------------------------------------------------------------ script
// A script body written as a raw string: JavaScript verbatim.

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

/// A Rust value a template's JavaScript reads as `pp.props.name`: its
/// browser name, each member path read under it (an empty one is the whole
/// value, `*` each element of an array, an empty key a row read for nothing
/// of its own), and where it is first read. `name` is empty for a read of
/// the whole `pp.props`, which names no value.
#[derive(Debug, Clone)]
pub struct RustRead {
    pub name: String,
    pub paths: Vec<Vec<String>>,
    pub span: Span,
}

/// Each `pp.props` value the client code of one template reads inside
/// JavaScript, in the order first read: directly, or through the row of a
/// `pp-for` over it. `loops` is every `pp-for` of the template. A handler is
/// read only when `handlers`: in a template with no script of its own, a
/// handler reads the script of whichever file places it.
pub fn rust_reads(sources: &[ClientSource], loops: &[String], handlers: bool) -> Vec<RustRead> {
    let mut found: Vec<RustRead> = Vec::new();
    let mut add = |name: String, path: Vec<String>, span: Span| match found
        .iter_mut()
        .find(|read| read.name == name)
    {
        Some(read) => {
            if !read.paths.contains(&path) {
                read.paths.push(path);
            }
        }
        None => found.push(RustRead {
            name,
            paths: vec![path],
            span,
        }),
    };
    for source in sources {
        let code = match source.kind {
            ClientKind::Script => crate::Code::Script,
            ClientKind::Expression => crate::Code::Expression,
            ClientKind::Handler if handlers => crate::Code::Handler,
            ClientKind::Handler => continue,
        };
        // What a `pp-for` repeats is read for its rows, which the code
        // inside the loop reads for themselves.
        let collection = source.kind == ClientKind::Expression
            && source.attribute.is_none()
            && source.element.is_none()
            && loops
                .iter()
                .any(|directive| loop_collection(directive).as_deref() == Some(&source.source));
        if collection && let Some((root, mut path)) = js_path(&source.source) {
            path.extend(["*".to_string(), String::new()]);
            if let Some((name, path)) = row_path(&root, path, &source.loops) {
                add(name, path, source.span);
            }
            continue;
        }
        for read in crate::props_reads(code, &source.source) {
            let mut path = vec!["props".to_string()];
            path.extend(read.path);
            if let Some((name, path)) = props_value("pp", path) {
                add(name, path, source.span);
            }
        }
        if source.loops.is_empty() {
            continue;
        }
        for read in crate::name_reads(code, &source.source) {
            if read.name == "pp" {
                continue;
            }
            if let Some((name, path)) = row_path(&read.name, read.path, &source.loops) {
                add(name, path, source.span);
            }
        }
    }
    for read in &mut found {
        if read.paths.iter().any(Vec::is_empty) {
            read.paths = vec![Vec::new()];
        }
    }
    found
}

/// The `pp.props` value a read of `name` under `path` is: `pp` read under
/// `props` and a name. A read of `pp.props` with no name after it is the
/// whole bag, named `""`.
fn props_value(name: &str, path: Vec<String>) -> Option<(String, Vec<String>)> {
    if name != "pp" || path.first().map(String::as_str) != Some("props") {
        return None;
    }
    let mut rest = path.into_iter().skip(1);
    match rest.next() {
        Some(value) => Some((value, rest.collect())),
        None => Some((String::new(), Vec::new())),
    }
}

/// The `pp.props` value and path a read of `name` under `path` reaches,
/// written inside `loops` (outermost first): a loop row's read is a read of
/// each element of what its loop repeats. `None` for anything else.
fn row_path(name: &str, path: Vec<String>, loops: &[String]) -> Option<(String, Vec<String>)> {
    for (at, directive) in loops.iter().enumerate().rev() {
        let rows = crate::scope::loop_names(directive)?;
        let Some(position) = rows.iter().position(|row| *row == name) else {
            continue;
        };
        // The index of a row is a number of the browser's.
        if position > 0 {
            return None;
        }
        let (root, mut full) = js_path(&loop_collection(directive)?)?;
        full.push("*".to_string());
        full.extend(path);
        return row_path(&root, full, &loops[..at]);
    }
    props_value(name, path)
}

/// `project.owner?.name` as its first name and the keys after it; `None`
/// for anything else.
fn js_path(text: &str) -> Option<(String, Vec<String>)> {
    let joined = text.trim().replace("?.", ".");
    let mut parts = joined.split('.').map(str::trim);
    let identifier = |part: &str| {
        part.chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_' || first == '$')
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    };
    let root = parts.next().filter(|part| identifier(part))?.to_string();
    let mut path = Vec::new();
    for part in parts {
        if !identifier(part) {
            return None;
        }
        path.push(part.to_string());
    }
    Some((root, path))
}

/// Declare `declarations` at the top of the template's script, and send
/// `data` after what its script already reads as `__pp_server`. A template
/// with no script is given one, at the end of its root element.
fn declare_in_script(
    ops: &mut Vec<Op>,
    code: &mut Vec<ClientSource>,
    declarations: &str,
    data: Vec<TokenStream>,
    span: Span,
) -> Result<(), Error> {
    if let Some(script) = code.iter_mut().find(|code| code.kind == ClientKind::Script) {
        let written = format!(" {SCRIPT_ATTR}=\"{}\"", script.key);
        script.source = format!("{declarations}{}", script.source);
        script.key = format!("s{:016x}", fnv1a64(&script.source));
        let at = ops
            .iter()
            .position(|op| matches!(op, Op::Static(markup) if markup.contains(&written)))
            .ok_or_else(|| Error {
                span,
                msg: crate::authoring::RUST_READ_SCRIPT_PLACE.into(),
            })?;
        if let Op::Static(markup) = &mut ops[at] {
            *markup = markup.replace(&written, &format!(" {SCRIPT_ATTR}=\"{}\"", script.key));
        }
        if data.is_empty() {
            return Ok(());
        }
        match ops.get_mut(at + 1) {
            Some(Op::ScriptData(values)) => values.extend(data),
            _ => ops.insert(at + 1, Op::ScriptData(data)),
        }
        return Ok(());
    }

    // The root's closing tag is the last one the template writes.
    let place = ops
        .iter()
        .rposition(|op| matches!(op, Op::Static(markup) if markup.contains("</")));
    let Some(at) = place.filter(|at| *at == ops.len() - 1) else {
        return Err(Error {
            span,
            msg: crate::authoring::RUST_READ_SCRIPT_PLACE.into(),
        });
    };
    let Op::Static(markup) = ops.remove(at) else {
        unreachable!("selected as static markup above");
    };
    let close = markup.rfind("</").expect("selected for its closing tag");
    let key = format!("s{:016x}", fnv1a64(declarations));
    let mut written = vec![Op::Static(format!(
        "{}<script {SCRIPT_ATTR}=\"{key}\"",
        &markup[..close]
    ))];
    if !data.is_empty() {
        written.push(Op::ScriptData(data));
    }
    written.push(Op::Static(format!("></script>{}", &markup[close..])));
    ops.splice(at..at, written);
    code.push(ClientSource {
        kind: ClientKind::Script,
        key,
        source: declarations.to_string(),
        span,
        tokens: None,
        loops: Vec::new(),
        attribute: None,
        element: None,
        component: None,
        text: false,
    });
    Ok(())
}

/// The object a route file's JavaScript reads its `pp.props` from. A route
/// file is rendered from the route's description, not a tag, so the runtime
/// holds no props for it: `pp.props.rows` in its code is compiled to read
/// this, which the file's script declares from the server's data.
pub const ROUTE_PROPS: &str = "__pp_props";

/// The Rust name a `pp.props` name reads: `userName` is `user_name`, the
/// reverse of how a parameter's prop is named.
pub fn rust_name(browser: &str) -> String {
    // A constant is read as it is written: `pp.props.PAGE_SIZE`.
    if !browser.chars().any(|c| c.is_ascii_lowercase()) {
        return browser.to_string();
    }
    let mut out = String::with_capacity(browser.len() + 4);
    for c in browser.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The name `pp.props` holds a Rust value under: `user_name` is
/// `userName`, and a constant, `PAGE_SIZE`, is read as it is written.
pub fn browser_name(rust: &str) -> String {
    let rust = rust.strip_prefix("r#").unwrap_or(rust);
    if !rust.chars().any(|c| c.is_ascii_lowercase()) {
        return rust.to_string();
    }
    prop_name(&parameter_attribute(rust))
}

/// A route file's template, once [`kind`] says it is one: each `pp.props`
/// value its JavaScript reads is sent through `pp-data`, cut down to the
/// paths read (`rahti::client::project`), and declared at the top of its
/// script as a key of [`ROUTE_PROPS`], which its code reads in its place.
pub fn into_route(parsed: &mut Parsed) -> Result<(), Error> {
    let handlers = parsed.has_script;
    let reads = rust_reads(&parsed.client_code, &parsed.loops, handlers);
    if reads.is_empty() {
        return Ok(());
    }
    if let Some(whole) = reads.iter().find(|read| read.name.is_empty()) {
        return Err(Error {
            span: whole.span,
            msg: crate::authoring::ROUTE_PROPS_WHOLE.into(),
        });
    }
    for source in &mut parsed.client_code {
        let code = match source.kind {
            ClientKind::Script => crate::Code::Script,
            ClientKind::Expression => crate::Code::Expression,
            ClientKind::Handler if handlers => crate::Code::Handler,
            ClientKind::Handler => continue,
        };
        let mut reads = crate::props_reads(code, &source.source);
        reads.sort_by_key(|read| std::cmp::Reverse(read.span.start));
        for read in reads {
            source.source.replace_range(read.span, ROUTE_PROPS);
        }
    }
    let sent = parsed
        .ops
        .iter()
        .find_map(|op| match op {
            Op::ScriptData(values) => Some(values.len()),
            _ => None,
        })
        .unwrap_or(0);
    let mut declarations = format!("const {ROUTE_PROPS} = {{ ");
    let mut data = Vec::new();
    for (index, read) in reads.iter().enumerate() {
        declarations.push_str(&format!("{}: __pp_server[{}], ", read.name, sent + index));
        let name = raw_if_keyword(proc_macro2::Ident::new(&rust_name(&read.name), read.span));
        // A value read whole is written as it is, so the compiler still
        // knows its type where a state starts from it.
        if read.paths.iter().any(Vec::is_empty) {
            data.push(quote::quote_spanned! {read.span=> #name });
            continue;
        }
        let paths = read.paths.iter().map(|path| {
            let keys = path.iter();
            quote::quote! { &[#(#keys),*] }
        });
        data.push(quote::quote_spanned! {read.span=>
            ::rahti::client::project(&#name, &[#(#paths),*])
        });
    }
    declarations.push_str("}; ");
    let span = reads[0].span;
    declare_in_script(
        &mut parsed.ops,
        &mut parsed.client_code,
        &declarations,
        data,
        span,
    )?;
    parsed.has_script = true;
    parsed.has_client_code = true;
    Ok(())
}

/// What in a binding's tokens is Rust and never JavaScript: a path
/// (`rahti::asset`), a macro (`format!(…)`), a borrow (`&user`) or a `?`
/// that ends it.
fn rust_syntax(tokens: &TokenStream) -> Option<(Span, &'static str)> {
    let toks: Vec<TokenTree> = tokens.clone().into_iter().collect();
    if let Some(TokenTree::Punct(first)) = toks.first()
        && first.as_char() == '&'
        && first.spacing() == proc_macro2::Spacing::Alone
    {
        return Some((first.span(), "borrows with `&`"));
    }
    if let Some(TokenTree::Punct(last)) = toks.last()
        && last.as_char() == '?'
    {
        return Some((last.span(), "ends in `?`"));
    }
    for (at, tt) in toks.iter().enumerate() {
        match tt {
            TokenTree::Punct(p)
                if p.as_char() == ':'
                    && p.spacing() == proc_macro2::Spacing::Joint
                    && matches!(toks.get(at + 1), Some(TokenTree::Punct(q)) if q.as_char() == ':') =>
            {
                return Some((p.span(), "names a Rust path with `::`"));
            }
            TokenTree::Punct(p)
                if p.as_char() == '!'
                    && p.spacing() == proc_macro2::Spacing::Alone
                    && at > 0
                    && matches!(toks[at - 1], TokenTree::Ident(_))
                    && matches!(toks.get(at + 1), Some(TokenTree::Group(_))) =>
            {
                return Some((toks[at - 1].span(), "calls a Rust macro"));
            }
            TokenTree::Group(g) => {
                if let Some(found) = rust_syntax(&g.stream()) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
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

/// Stable registry key fingerprint used to join local trace events to source lines.
pub fn fnv1a64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Could the markup so far end in a dollar sign once it is rendered?
///
/// A value, the children or a component is known only then. Static markup is known
/// now: a `;` is here for a reference such as `&#36;`, which the runtime reads
/// back as `$`. Everything else, an element's `>` above all, closes the text.
fn may_end_in_dollar(ops: &[Op]) -> bool {
    match ops.last() {
        Some(Op::Static(markup)) => markup.ends_with(['$', ';']),
        Some(Op::Text(_) | Op::Children | Op::Component(_) | Op::ClientTag(_)) => true,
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

/// `{3}`, `{-3}`, `{1.5}`, `{true}` or `{false}`: the literal as Rust
/// tokens and as the browser reads it, or `None` for any other `{…}`. A
/// number the browser could not read the same, `{0xff}`, `{3u8}` or
/// `{1e3}`, is refused.
fn braced_literal(g: &proc_macro2::Group) -> Result<Option<(TokenStream, String)>, Error> {
    if g.delimiter() != Delimiter::Brace {
        return Ok(None);
    }
    let toks: Vec<TokenTree> = g.stream().into_iter().collect();
    let (minus, lit) = match toks.as_slice() {
        [TokenTree::Ident(word)] if word == "true" || word == "false" => {
            return Ok(Some((
                TokenTree::Ident(word.clone()).into(),
                word.to_string(),
            )));
        }
        [TokenTree::Literal(lit)] => (false, lit),
        [TokenTree::Punct(p), TokenTree::Literal(lit)] if p.as_char() == '-' => (true, lit),
        _ => return Ok(None),
    };
    let repr = lit.to_string();
    if !repr.starts_with(|c: char| c.is_ascii_digit()) {
        return Ok(None);
    }
    let plain = repr.replace('_', "");
    let decimal = {
        let mut parts = plain.splitn(2, '.');
        let whole = parts.next().unwrap_or("");
        let fraction = parts.next();
        !whole.is_empty()
            && whole.bytes().all(|b| b.is_ascii_digit())
            && fraction.is_none_or(|f| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()))
    };
    if !decimal {
        return Err(Error {
            span: lit.span(),
            msg: format!(
                "rahti: `{{{repr}}}` is not a number the browser reads the same.\n  \
                 Write it as a plain decimal, `{{3}}` or `{{1.5}}`; the parameter's type says \
                 what it is."
            ),
        });
    }
    let source = if minus { format!("-{plain}") } else { plain };
    Ok(Some((g.stream(), source)))
}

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
/// A prop binding that is an object literal, `{{ id: 1 }}`, written as
/// `{({ id: 1 })}`: bare, its two braces are the runtime's server template
/// block, never evaluated.
fn object_in_parentheses(source: String) -> String {
    match source
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
    {
        Some(inner) if inner.trim_start().starts_with('{') => format!("{{({inner})}}"),
        _ => source,
    }
}

fn binding_source(g: &proc_macro2::Group) -> Result<String, Error> {
    let Some(written) = g.span().source_text() else {
        return Ok(printed(&TokenTree::Group(g.clone())));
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

/// Tokens as JavaScript reads them, where their source text is not known:
/// what an editor's macro server hands a macro, which keeps no text. A
/// punctuation mark joined to the next (`?.`, `=>`, `===`) stays joined, and
/// a `.` is written against both its neighbours, so `pp.props.onClick?.(x)`
/// prints as it was written rather than as `pp . props . onClick ? . (x)`.
pub fn printed(tt: &TokenTree) -> String {
    let mut out = String::new();
    print_into(tt, &mut out, &mut true);
    out
}

/// `tight` says the next token is written against the last one.
fn print_into(tt: &TokenTree, out: &mut String, tight: &mut bool) {
    let space = |out: &mut String, tight: &mut bool| {
        if !*tight {
            out.push(' ');
        }
        *tight = false;
    };
    match tt {
        TokenTree::Group(group) => {
            let (open, close) = match group.delimiter() {
                Delimiter::Parenthesis => ("(", ")"),
                Delimiter::Brace => ("{", "}"),
                Delimiter::Bracket => ("[", "]"),
                Delimiter::None => ("", ""),
            };
            // A call or an index is written against what it applies to.
            if !matches!(
                group.delimiter(),
                Delimiter::Parenthesis | Delimiter::Bracket
            ) {
                space(out, tight);
            }
            out.push_str(open);
            *tight = true;
            for inner in group.stream() {
                print_into(&inner, out, tight);
            }
            out.push_str(close);
            *tight = false;
        }
        TokenTree::Punct(punct) => {
            if punct.as_char() == '.' {
                // An optional chain, `?.`, is written against its object as
                // `.` is: the space put before its `?` goes.
                if out.ends_with(" ?") {
                    out.remove(out.len() - 2);
                }
            } else {
                space(out, tight);
            }
            out.push(punct.as_char());
            *tight = punct.as_char() == '.' || punct.spacing() == proc_macro2::Spacing::Joint;
        }
        other => {
            space(out, tight);
            out.push_str(&other.to_string());
        }
    }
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
/// A brace reference, `&#123;`, is how a template writes a brace that is
/// text rather than the start of a binding, and it reaches the runtime as
/// written: the runtime reads a template with its own scanner, so one layer
/// is the whole of it.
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
                    out.push_str(&tail[..len]);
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
