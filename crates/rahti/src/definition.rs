//! Client components: their definitions, the tags that write them, and the
//! app description a document carries.
//!
//! A client component is a `#[component]` whose template has a `<script>`
//! or reads `pp.props`. Its template is the same for every instance, so
//! `html!` writes it once, as a [`Definition`], and a page writes only its
//! tag, `<x-card label="Ada">`. The runtime makes the component from its
//! definition in the browser.
//!
//! A route file's template (a page, a layout, an error page) is written per
//! request. [`Uses`] is what a template carries beside its text: the
//! definitions its tags name, which the route's description lists so the
//! runtime can resolve each tag. [`write_description`] writes the
//! description, `<script type="application/json" pp-app>`, in one pass.

use std::borrow::Cow;
use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::{LazyLock, OnceLock};

use serde::Serialize;

use crate::html::{Html, Render, escape_attr_into, escape_source_attr_into};

#[cfg(test)]
#[path = "tests/definition.rs"]
mod tests;

/// A client component's definition: its template, sent to the browser as
/// written, and the definitions of the tags it writes. Written by `html!`;
/// never by hand.
#[derive(Debug)]
pub struct Definition {
    /// The component's file and function, `src/components/card.rs#Card`,
    /// which is what a runtime message names.
    pub key: &'static str,
    /// The template, as the runtime reads it.
    pub template: &'static str,
    /// Each tag the template writes, and the definition it names.
    pub imports: &'static [Import],
    /// Resolve server calls in this template once per response.
    pub compose: Option<fn() -> Html>,
}

/// Only compiler-generated definitions have build-stable import functions.
#[doc(hidden)]
pub struct RegisteredDefinition(pub &'static Definition);
inventory::collect!(RegisteredDefinition);

static DEFINITIONS: LazyLock<HashMap<usize, OnceLock<PreparedDefinition>>> = LazyLock::new(|| {
    inventory::iter::<RegisteredDefinition>
        .into_iter()
        .filter(|item| item.0.compose.is_none())
        .map(|item| (std::ptr::from_ref(item.0).addr(), OnceLock::new()))
        .collect()
});

// Use the same sorted, unambiguous keys both when emitting the registry
// and when deciding which entries the browser can supply. A name shared by
// linked crates stays inline, as does any server-composed definition.
static SHARED: LazyLock<std::collections::BTreeMap<&'static str, &'static Definition>> =
    LazyLock::new(|| {
        let mut by_key = std::collections::BTreeMap::new();
        for registered in inventory::iter::<RegisteredDefinition> {
            let definition = registered.0;
            by_key
                .entry(definition.key)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(definition));
        }
        by_key
            .into_iter()
            .filter_map(|(key, value)| value.filter(|d| d.compose.is_none()).map(|d| (key, d)))
            .collect()
    });

pub(crate) fn registry_json() -> String {
    let mut bytes = vec![b'{'];
    for definition in SHARED.values() {
        if bytes.len() > 1 {
            bytes.push(b',');
        }
        bytes.extend_from_slice(&definition.prepared().expect("registered definition").bytes);
    }
    bytes.push(b'}');
    String::from_utf8(bytes).expect("compiled templates are UTF-8")
}

/// Only direct edges are resolved here. A recursive import never initializes
/// another definition's storage while this one is being filled.
pub(crate) struct PreparedDefinition {
    bytes: Vec<u8>,
    imports: Vec<&'static Definition>,
    projection: OnceLock<Option<String>>,
}

impl Definition {
    pub(crate) fn projection(&self) -> Option<&str> {
        self.prepared()?
            .projection
            .get_or_init(|| {
                if !self.imports.is_empty() {
                    return None;
                }
                crate::ssr::leaf_projection(self.template)
            })
            .as_deref()
    }

    fn prepared(&self) -> Option<&'static PreparedDefinition> {
        let storage = DEFINITIONS.get(&std::ptr::from_ref(self).addr())?;
        Some(storage.get_or_init(|| {
            let mut bytes = Vec::with_capacity(self.template.len() + 32);
            let mut imports = Vec::with_capacity(self.imports.len());
            json_string(self.key, &mut bytes);
            write_template(
                self.template,
                self.imports.iter().map(|(tag, made)| (*tag, made())),
                &mut bytes,
                &mut imports,
            );
            PreparedDefinition {
                bytes,
                imports,
                projection: OnceLock::new(),
            }
        }))
    }
}

impl PreparedDefinition {
    pub(crate) fn for_markup(text: &str, uses: &Uses) -> Self {
        let mut bytes = Vec::with_capacity(text.len() + 32);
        let mut imports = Vec::new();
        write_template(text, uses.iter(), &mut bytes, &mut imports);
        Self {
            bytes,
            imports,
            projection: OnceLock::new(),
        }
    }

    fn append(&self, out: &mut Vec<u8>, pending: &mut Vec<&'static Definition>) {
        out.extend_from_slice(&self.bytes);
        pending.extend_from_slice(&self.imports);
    }
}

/// A tag a template writes, `x-card`, and the definition it names.
pub type Import = (&'static str, fn() -> &'static Definition);

/// The definitions a template's tags name, each tag once.
///
/// `html!` notes a tag here as it writes one, and a value it places that is
/// markup brings its own: a server component's template carries the tags it
/// wrote up to the route file that places it.
#[derive(Clone, Default)]
pub struct Uses(Vec<Import>);

impl std::fmt::Debug for Uses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|(tag, _)| tag))
            .finish()
    }
}

impl Uses {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub const fn new() -> Self {
        Uses(Vec::new())
    }

    /// Note that the template writes `tag`, the component `definition` is.
    pub fn tag(&mut self, tag: &'static str, definition: fn() -> &'static Definition) {
        match self.0.iter().find(|(known, _)| *known == tag) {
            None => self.0.push((tag, definition)),
            // The same tag again: the same component, or one of the same
            // name from another module, which the route cannot hold.
            Some((_, known)) => {
                if !std::ptr::fn_addr_eq(*known, definition) {
                    report_shared_tag(tag, known(), definition());
                }
            }
        }
    }

    /// Add what `other` uses.
    pub(crate) fn join(&mut self, other: &Uses) {
        for (tag, definition) in &other.0 {
            self.tag(tag, *definition);
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&'static str, &'static Definition)> + '_ {
        self.0.iter().map(|(tag, definition)| (*tag, definition()))
    }
}

/// What is said when `tag` names both `first` and `second` in one route, or
/// `None` when they are one component.
///
/// The runtime defines one element per tag, so two components of one name
/// that reach the same page would both render as whichever was noted first.
pub(crate) fn shared_tag(tag: &str, first: &Definition, second: &Definition) -> Option<String> {
    if first.key == second.key {
        return None;
    }
    Some(format!(
        "rahti[RAHTI_TAG_TWO_COMPONENTS]: `<{tag}>` names two client components in one route.\n  \
         {}\n  {}\n  \
         A tag is its component's name and one component in a page, so the browser renders \
         the first for both.\n  \
         Rename one of the functions.\n  \
         run: cargo rahti explain RAHTI_TAG_TWO_COMPONENTS",
        first.key, second.key
    ))
}

/// Say in development, once per tag, that it names two components.
fn report_shared_tag(tag: &'static str, first: &Definition, second: &Definition) {
    static SAID: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
    if !crate::dev::enabled() {
        return;
    }
    let Some(message) = shared_tag(tag, first, second) else {
        return;
    };
    let mut said = SAID.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !said.contains(&tag) {
        said.push(tag);
        crate::dev::record_server("error", "components", &message);
    }
}

/// The first tag of a route that names two components: across its route
/// files, and the definitions their tags reach.
pub(crate) fn route_shared_tag(
    entries: &[Entry],
    composed: &Uses,
) -> Option<(&'static str, &'static Definition, &'static Definition)> {
    let mut named: Vec<(&'static str, &'static Definition)> = Vec::new();
    let mut seen: Vec<&'static str> = Vec::new();
    let mut pending: Vec<(&'static str, &'static Definition)> = entries
        .iter()
        .flat_map(|entry| entry.html.uses().iter())
        .chain(composed.iter())
        .collect();
    while let Some((tag, definition)) = pending.pop() {
        match named.iter().find(|(known, _)| *known == tag) {
            Some((_, known)) if known.key != definition.key => {
                return Some((tag, known, definition));
            }
            Some(_) => {}
            None => named.push((tag, definition)),
        }
        if !seen.contains(&definition.key) {
            seen.push(definition.key);
            if let Some(prepared) = definition.prepared() {
                pending.extend(
                    definition
                        .imports
                        .iter()
                        .zip(&prepared.imports)
                        .map(|((tag, _), child)| (*tag, *child)),
                );
            } else {
                pending.extend(definition.imports.iter().map(|(tag, made)| (*tag, made())));
            }
        }
    }
    None
}

/// A value a template places, with the definitions it uses noted in
/// `uses`. `html!` writes this around each value, so one expression is both
/// noted and rendered.
#[doc(hidden)]
#[inline(always)]
pub fn used<'a, T: Render + ?Sized>(value: &'a T, uses: &mut Uses) -> &'a T {
    if let Some(carried) = value.uses() {
        uses.join(carried);
    }
    value
}

/// A type a client component's prop can be: every prop is sent to the
/// browser, so it serializes.
/// What a client component's prop is: a value the browser reads, so one
/// that serializes, or a [`Callback`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be a client component's prop",
    label = "this prop is sent to the browser",
    note = "a prop's type derives `serde::Serialize`: `&str`, a number, a `bool`, a slice or `Vec`, an `Option`, or a struct of them; a function the writer hands over is a `::rahti::client::Callback<T>`, `T` being what it is called with",
    note = "markup is not a prop: take it as `children: Html` and place it with `@{{children}}`",
    note = "a set of attributes, `Attrs`, is a server component's: a client component's writer spreads a JavaScript object on its tag, `{{...rest}}`, each key a prop it declares",
    note = "run: cargo rahti explain RAHTI_CLIENT_PROP_TYPE"
)]
pub trait ToProp {
    /// The prop as it is written on the tag; `None` writes nothing.
    fn to_prop(&self) -> Option<PropValue>;
}

impl<T: Serialize + ?Sized> ToProp for T {
    fn to_prop(&self) -> Option<PropValue> {
        Some(prop(self))
    }
}

/// A function the writer hands a client component, written at its tag as
/// client code: `<Picker on_pick={(id) => setPicked(id)} />`, read in the
/// component's script as `pp.props.onPick`.
///
/// A component declares one as a parameter, so the tag that passes it is
/// checked like any other prop, and `T` says what the component calls it
/// with: `on_close: Callback` with nothing, `on_change: Callback<String>`
/// with one value, `on_pick: Callback<(u32, String)>` with two. The script
/// check types `pp.props.onPick` from it. Its code is the writer's and runs
/// in the browser; on the server it is the text of that code, and `T` only
/// types it.
pub struct Callback<T = ()> {
    source: Option<&'static str>,
    arguments: PhantomData<fn(T)>,
}

impl<T> Default for Callback<T> {
    fn default() -> Self {
        Self {
            source: None,
            arguments: PhantomData,
        }
    }
}

impl<T> Clone for Callback<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Callback<T> {}

impl<T> PartialEq for Callback<T> {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl<T> Eq for Callback<T> {}

impl<T> std::fmt::Debug for Callback<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Callback")
            .field("source", &self.source)
            .finish()
    }
}

impl<T> ToProp for Callback<T> {
    fn to_prop(&self) -> Option<PropValue> {
        self.source
            .map(|source| PropValue(Written::Json(Cow::Borrowed(source))))
    }
}

/// A value the writer works out in the browser and hands a client
/// component, written at its tag as client code: `<Counted value={word} />`,
/// read in the component's script as `pp.props.value`.
///
/// A component declares one as a parameter, so every prop its tag can pass
/// is in its signature, and `T` says what the value is: the script check
/// types `pp.props.value` from it, and checks each tag's value against it.
/// The value is the writer's code and is worked out in the writer's scope,
/// in the browser, on every render; on the server it is the text of that
/// code, and `T` only types it.
///
/// `Prop<T>` is a prop the tag has to pass; `Option<Prop<T>>` is one it may
/// leave out.
pub struct Prop<T> {
    source: Option<&'static str>,
    value: PhantomData<fn() -> T>,
}

impl<T> Default for Prop<T> {
    fn default() -> Self {
        Self {
            source: None,
            value: PhantomData,
        }
    }
}

impl<T> Clone for Prop<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Prop<T> {}

impl<T> PartialEq for Prop<T> {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl<T> Eq for Prop<T> {}

impl<T> std::fmt::Debug for Prop<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prop")
            .field("source", &self.source)
            .finish()
    }
}

impl<T> ToProp for Prop<T> {
    fn to_prop(&self) -> Option<PropValue> {
        self.source
            .map(|source| PropValue(Written::Json(Cow::Borrowed(source))))
    }
}

/// An `Option<Prop<T>>` or `Option<Callback<T>>` parameter as the prop its
/// tag writes: nothing when the tag left it out, neither `null` nor an empty
/// binding. `#[component]` writes this for such a parameter; an `Option` of
/// a value that serializes is that value's [`ToProp`].
#[doc(hidden)]
pub fn optional_prop<T: ToProp>(value: &Option<T>) -> Option<PropValue> {
    value.as_ref().and_then(ToProp::to_prop)
}

/// A parameter a tag's `{…}` binding can fill: a [`Prop`], a [`Callback`],
/// or an `Option` of either. `html!` fills the parameter through this, so a
/// binding handed to a parameter that takes a server value is reported at
/// the binding.
#[diagnostic::on_unimplemented(
    message = "`{Self}` takes a value the server knows, and this tag hands it a `{{…}}` binding",
    label = "a `{{…}}` value is worked out in the browser, in the writer's scope",
    note = "a value the server knows is written `name=\"…\"` or `name=@{{…}}`",
    note = "a value of the writer's client state is declared `name: ::rahti::client::Prop<T>`, and a function the component calls `name: ::rahti::client::Callback<T>`; `Option<…>` around either lets a tag leave it out"
)]
pub trait FromBinding {
    /// The parameter a tag's binding fills, `{word}`, braces included.
    /// `html!` writes this; the code is registered with the writer's.
    #[doc(hidden)]
    fn __binding(source: &'static str) -> Self;
}

impl<T> FromBinding for Prop<T> {
    fn __binding(source: &'static str) -> Self {
        Self {
            source: Some(source),
            value: PhantomData,
        }
    }
}

impl<T> FromBinding for Callback<T> {
    fn __binding(source: &'static str) -> Self {
        Self {
            source: Some(source),
            arguments: PhantomData,
        }
    }
}

impl<T: FromBinding> FromBinding for Option<T> {
    fn __binding(source: &'static str) -> Self {
        Some(T::__binding(source))
    }
}

/// A parameter a tag's braced literal can fill, `count={3}`, `open={false}`
/// or `offset={-3}`: a `bool` or a number, a [`Prop`] of one, or an `Option`
/// of either. The literal means the same in Rust and in JavaScript, so a
/// Rust parameter takes it as the value and a `Prop` as the code that is
/// that value. `html!` fills the parameter through this.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot take the literal `{L}` this tag hands it",
    label = "a braced literal fills a `bool`, a number or a `Prop` of one",
    note = "a string is written `name=\"…\"`; a Rust value is written `name=@{{…}}`",
    note = "a float takes a float literal: `{{1.0}}`, not `{{1}}`"
)]
pub trait TagLiteral<L> {
    /// The parameter `value` fills; `source` is the literal as the browser
    /// reads it, `{3}`. `html!` writes this.
    #[doc(hidden)]
    fn __literal(value: L, source: &'static str) -> Self;
}

macro_rules! tag_literal {
    ($($ty:ty),*) => {$(
        impl TagLiteral<$ty> for $ty {
            #[inline(always)]
            fn __literal(value: $ty, _: &'static str) -> Self {
                value
            }
        }
    )*};
}

tag_literal!(
    bool, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

impl<T, L> TagLiteral<L> for Prop<T> {
    #[inline(always)]
    fn __literal(_: L, source: &'static str) -> Self {
        Self::__binding(source)
    }
}

impl<T: TagLiteral<L>, L> TagLiteral<L> for Option<T> {
    #[inline(always)]
    fn __literal(value: L, source: &'static str) -> Self {
        Some(T::__literal(value, source))
    }
}

/// The props a component's tag has to pass: each [`Prop`] and [`Callback`]
/// parameter not in an `Option`, with the refusal a tag that leaves it out
/// gets. `#[component]` implements it on the component's props struct, and
/// `html!` checks each tag against it with [`require`].
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a `#[component]`",
    label = "a tag names a component, a `#[component]` function returning `Html`"
)]
pub trait Required {
    #[doc(hidden)]
    const FIXED: bool = false;
    /// Each required prop, by the parameter's Rust name, and its refusal.
    const PROPS: &'static [(&'static str, &'static str)];
}

/// Refuse, while the program compiles, a tag that does not pass every prop
/// `required` lists. `passed` is each prop the tag writes, by its Rust name.
/// `html!` writes this as `const _: () = require(…);` at each tag, so the
/// refusal is rustc's, at the tag.
#[doc(hidden)]
pub const fn require(required: &[(&str, &str)], passed: &[&str]) {
    let mut i = 0;
    while i < required.len() {
        let (name, refusal) = required[i];
        let mut j = 0;
        let mut found = false;
        while j < passed.len() {
            if same_name(name, passed[j]) {
                found = true;
                break;
            }
            j += 1;
        }
        if !found {
            panic!("{}", refusal);
        }
        i += 1;
    }
}

/// `a == b`, where a `const fn` can compare it.
const fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// A client component: one whose markup has a `<script>` or reads
/// `pp.props`, sent once as its definition and rendered in the browser.
/// `#[component]` implements it; a client component's markup names the
/// components it places through it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is a server component, and a client component's markup is rendered in the browser",
    label = "a server component renders on the server, where its tag stands",
    note = "place `{Self}` in a server template (a page, a layout or a server component), and place its output at `@{{children}}`",
    note = "or give `{Self}` a `<script>` of its own, which makes it a client component"
)]
pub trait ClientComponent {
    /// Its definition.
    fn definition() -> &'static Definition;
}

/// A server call or a browser tag that can occur in a client definition.
#[diagnostic::on_unimplemented(
    message = "`{Self}` works out a value on the server for each tag, and here the browser renders its tag",
    label = "placed in a client component's markup",
    note = "inside `{Self}`, read a parameter as `{{pp.props.name}}` or in its script, and leave the working-out to the script; or place `{Self}` in a server template"
)]
pub trait Nests {
    /// A browser tag names its definition. A server call contributes markup.
    const CLIENT: Option<fn() -> &'static Definition>;
}

#[doc(hidden)]
pub fn nested_definition<T: Nests>() -> &'static Definition {
    T::CLIENT.expect("only browser tags are imported")()
}

/// A server-rendered part supplied by one instance of a client component.
#[doc(hidden)]
pub fn fragment(name: &'static str, content: Html) -> Html {
    let (body, uses, _) = content.into_parts();
    Html::__using(
        format!(r#"<template slot="{name}">{body}</template>"#),
        uses,
    )
}

/// What `<Card on_pick={…}>` asks of `Card` beyond its props: a tag that
/// hands the browser client code, `key` or `pp-ref` names a client
/// component.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is a server component, and this tag hands it client code",
    label = "`{{…}}`, `{{...object}}`, `key` and `pp-ref` go on a client component's tag",
    note = "a server component renders on the server and has no scope of its own: write the code in the markup it places, which reads its writer's scope",
    note = "or give it a `<script>` of its own, which makes it a client component",
    note = "run: cargo rahti explain RAHTI_CLIENT_CODE_ON_SERVER_COMPONENT"
)]
pub trait TakesClientCode {}

/// A server component: rendered on the server where its tag stands, into
/// markup and nothing else. `#[component]` implements it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is a client component, rendered in the browser, and where its tag stands only markup rendered on the server works",
    label = "a client component's tag",
    note = "inside a `<select>`, an `<optgroup>` or a `<colgroup>`, the browser's parser moves a custom element out, so it never renders there: write the `<option>`s or `<col>`s themselves, repeated with a `<template pp-for>`",
    note = "a `loading.rs` is shown as written and runs nothing: keep it to markup and server components",
    note = "run: cargo rahti explain RAHTI_MOVED_TAG"
)]
pub trait RendersOnServer {}

/// Check that `T` renders on the server, inside a `<select>`.
#[doc(hidden)]
pub const fn renders_in_select<T: RendersOnServer + ?Sized>() {}

/// Check that `T` renders on the server, inside an `<optgroup>`.
#[doc(hidden)]
pub const fn renders_in_optgroup<T: RendersOnServer + ?Sized>() {}

/// Check that `T` renders on the server, inside a `<colgroup>`.
#[doc(hidden)]
pub const fn renders_in_colgroup<T: RendersOnServer + ?Sized>() {}

/// Check that `T` renders on the server, in a `loading.rs`.
#[doc(hidden)]
pub const fn renders_while_loading<T: RendersOnServer + ?Sized>() {}

/// Check that `T` can be placed by a tag the browser renders.
#[doc(hidden)]
pub const fn nests<T: Nests + ?Sized>() {}

/// Check that `T` is a client component, where a client component's markup
/// places it.
#[doc(hidden)]
pub fn definition_of<T: ClientComponent + ?Sized>() -> &'static Definition {
    T::definition()
}

/// Check that a component's parameter of type `T` has a default, which a
/// tag that leaves the prop out is handed, as React fills a prop it was not
/// given. `#[component]` checks each parameter here, at its type: derive
/// `Default` on a struct a component takes, or take it as `Option<T>`.
#[doc(hidden)]
pub const fn a_tag_may_leave_out_this_prop_so_its_type_has_a_default<T: Default>() {}

/// Check that `T` takes client code on its tag.
#[doc(hidden)]
pub const fn takes_client_code<T: TakesClientCode + ?Sized>() {}

/// One prop, written at a client component's tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropValue(Written);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Written {
    /// A string, the attribute's own text.
    Text(String),
    /// Anything else, as the JSON binding the runtime reads as its value; a
    /// binding a tag wrote is borrowed, never copied per render.
    Json(Cow<'static, str>),
}

/// `value` as a prop: a string as the attribute's text, anything else as
/// JSON in braces (`count="{3}"`), which the runtime reads as that value
/// and runs nothing to read.
pub fn prop<T: Serialize + ?Sized>(value: &T) -> PropValue {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(text)) => PropValue(Written::Text(text)),
        Ok(value) => {
            if super::exact::watching() {
                super::exact::notice::<T>("a component is given", &value.to_string());
            }
            PropValue(Written::Json(Cow::Owned(json_binding(&value))))
        }
        // A map keyed by something other than a string has no JSON.
        Err(_) => PropValue(Written::Json(Cow::Borrowed("null"))),
    }
}

/// `value` as a binding the runtime reads as JSON. Inside a string a brace
/// is `\u007b`, so the binding's own braces are the only ones the
/// runtime sees, and `<` is `\u003c`. An object is written in parentheses,
/// `{({"id":1})}`: written bare, its brace would open the binding as `{{`,
/// which the runtime reads as a server template block.
fn json_binding(value: &serde_json::Value) -> String {
    let json = value.to_string();
    let object = value.is_object();
    let mut out = String::with_capacity(json.len() + 4);
    out.push_str(if object { "{(" } else { "{" });
    let mut in_string = false;
    let mut escaped = false;
    for c in json.chars() {
        match c {
            _ if escaped => {
                escaped = false;
                out.push(c);
            }
            '\\' if in_string => {
                escaped = true;
                out.push(c);
            }
            '"' => {
                in_string = !in_string;
                out.push(c);
            }
            '{' if in_string => out.push_str("\\u007b"),
            '}' if in_string => out.push_str("\\u007d"),
            '<' => out.push_str("\\u003c"),
            _ => out.push(c),
        }
    }
    out.push_str(if object { ")}" } else { "}" });
    out
}

/// Write one prop as an attribute of the tag being written: `attribute` is
/// its name with the space before it.
pub fn write_prop(attribute: &str, value: PropValue, out: &mut String) {
    out.push_str(attribute);
    out.push_str("=\"");
    match value.0 {
        Written::Text(text) => escape_attr_into(&text, out),
        Written::Json(binding) => escape_source_attr_into(&binding, out),
    }
    out.push('"');
}

/// A client component's tag, as its function renders it: `Card(label)` is
/// `<x-card label="…">`, the children between the tags.
pub fn render_tag(
    tag: &'static str,
    definition: fn() -> &'static Definition,
    props: &[(&str, Option<PropValue>)],
    children: Html,
) -> Html {
    let (inner, mut uses, _) = children.into_parts();
    let mut out = String::with_capacity(inner.len() + tag.len() * 2 + 5 + props.len() * 24);
    out.push('<');
    out.push_str(tag);
    for (name, value) in props {
        if let Some(value) = value {
            out.push(' ');
            write_prop(name, value.clone(), &mut out);
        }
    }
    out.push('>');
    out.push_str(&inner);
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
    uses.tag(tag, definition);
    Html::__using(out, uses)
}

/// A client component's tag with what its writer hands the browser on it:
/// `attributes` is written, as `html!` escaped it, after the tag's name.
/// The `{…}` props, `key` and `pp-ref` are the writer's code, so they are
/// written where the tag stands rather than by the component.
pub fn with_attributes(tag: Html, attributes: &'static str) -> Html {
    let (text, uses, file) = tag.into_parts();
    let at = text[1..].find([' ', '>']).map_or(text.len(), |at| at + 1);
    let mut out = String::with_capacity(text.len() + attributes.len());
    out.push_str(&text[..at]);
    out.push_str(attributes);
    out.push_str(&text[at..]);
    Html::from_parts(out, uses, file)
}

/// One route file of a description: the file that wrote it, and its
/// template.
#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) key: &'static str,
    pub(crate) html: Html,
}

/// Write the description of a route: `entries` from the root layout to the
/// page, every definition their tags reach once, and the loading markup.
pub(crate) fn write_description(
    entries: &[Entry],
    loading: Option<&str>,
    params: Option<&str>,
    document: &mut String,
) {
    // Only composition discovers imports while writing. Keep those for
    // development diagnostics without running a server component twice.
    let mut composed = Uses::new();
    let room: usize = entries.iter().map(|entry| entry.html.as_str().len()).sum();
    // Keep one byte buffer until the description is complete. Validating the
    // accumulating document after each JSON string rereads the earlier fields.
    let mut bytes = std::mem::take(document).into_bytes();
    let out = &mut bytes;
    out.reserve(room + room / 16 + 128);
    out.extend_from_slice(b"<script type=\"application/json\" pp-app>{\"components\":{");
    let mut written: Vec<&'static str> = Vec::new();
    let mut registry = None;
    let mut first = true;
    let mut pending: Vec<&'static Definition> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        if !first {
            out.push(b',');
        }
        first = false;
        json_string(&key_of(entry, index), out);
        write_markup(&entry.html, out, &mut pending);
    }
    while let Some(definition) = pending.pop() {
        if written.contains(&definition.key) {
            continue;
        }
        written.push(definition.key);
        if crate::assets::active_prefix().is_some()
            && SHARED
                .get(definition.key)
                .is_some_and(|shared| std::ptr::eq(*shared, definition))
            && let Some(prepared) = definition.prepared()
        {
            // A shared parent can still import a request-composed child.
            pending.extend_from_slice(&prepared.imports);
            registry = Some(crate::client::module().etag.as_bytes());
            continue;
        }
        out.push(b',');
        if let Some(compose) = definition.compose {
            json_string(definition.key, out);
            let html = compose();
            if crate::dev::enabled() {
                composed.join(html.uses());
            }
            write_markup(&html, out, &mut pending);
        } else if let Some(prepared) = definition.prepared() {
            prepared.append(out, &mut pending);
        } else {
            json_string(definition.key, out);
            write_template(
                definition.template,
                definition.imports.iter().map(|(tag, made)| (*tag, made())),
                out,
                &mut pending,
            );
        }
    }
    if crate::dev::enabled()
        && let Some((tag, first, second)) = route_shared_tag(entries, &composed)
    {
        report_shared_tag(tag, first, second);
    }
    out.push(b'}');
    if let Some(version) = registry {
        out.extend_from_slice(b",\"registry\":");
        out.extend_from_slice(version);
    }
    out.extend_from_slice(b",\"route\":[");
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(b"{\"component\":");
        json_string(&key_of(entry, index), out);
        out.push(b'}');
    }
    out.push(b']');
    if let Some(params) = params {
        out.extend_from_slice(br#","params":"#);
        out.extend_from_slice(params.as_bytes());
    }
    if let Some(loading) = loading {
        out.extend_from_slice(b",\"loading\":");
        out.extend_from_slice(loading.as_bytes());
    }
    out.extend_from_slice(b"}</script>");
    *document = String::from_utf8(bytes).expect("description contains only UTF-8 and ASCII");
}

/// A route file's key: the file, or for markup no route file wrote, its
/// place in the route.
fn key_of(entry: &Entry, index: usize) -> std::borrow::Cow<'static, str> {
    if entry.key.is_empty() {
        std::borrow::Cow::Owned(format!("route#{index}"))
    } else {
        std::borrow::Cow::Borrowed(entry.key)
    }
}

fn write_markup(html: &Html, out: &mut Vec<u8>, pending: &mut Vec<&'static Definition>) {
    if let Some(value) = html.prepared() {
        if let Some((id, suffix)) = value.wire() {
            if crate::ssr::negotiated(Some(id)) {
                out.extend_from_slice(br#":{"plan":["#);
                json_string(id, out);
                out.extend_from_slice(br#"],"values":[],"imports":{"#);
                write_imports(html.uses().iter(), out, pending);
                out.extend_from_slice(b"}}");
            } else {
                value.json().append(out, pending);
                out.pop();
                out.extend_from_slice(suffix.as_bytes());
            }
        } else {
            value.json().append(out, pending);
        }
    } else if let Some(segments) = html.segments() {
        out.extend_from_slice(b":{");
        segments.wire(html.as_str(), out);
        out.extend_from_slice(br#","imports":{"#);
        write_imports(html.uses().iter(), out, pending);
        out.extend_from_slice(b"}}");
    } else {
        write_template(html.as_str(), html.uses().iter(), out, pending);
    }
}

fn write_template<'a>(
    text: &str,
    imports: impl Iterator<Item = (&'a str, &'static Definition)>,
    out: &mut Vec<u8>,
    pending: &mut Vec<&'static Definition>,
) {
    out.extend_from_slice(b":{\"template\":");
    json_string(text, out);
    out.extend_from_slice(b",\"imports\":{");
    write_imports(imports, out, pending);
    out.extend_from_slice(b"}}");
}

fn write_imports<'a>(
    imports: impl Iterator<Item = (&'a str, &'static Definition)>,
    out: &mut Vec<u8>,
    pending: &mut Vec<&'static Definition>,
) {
    for (index, (tag, definition)) in imports.enumerate() {
        if index > 0 {
            out.push(b',');
        }
        json_string(tag, out);
        out.push(b':');
        json_string(definition.key, out);
        pending.push(definition);
    }
}

/// What [`json_string`] does with each byte: copy it, put a `\\` before it,
/// look at what follows a `<`, or write a control character's escape.
const COPY: u8 = 0;
const QUOTE: u8 = 1;
const OPEN: u8 = 2;
const CONTROL: u8 = 3;
static CLASS: [u8; 256] = {
    let mut class = [COPY; 256];
    let mut byte = 0;
    while byte < 0x20 {
        class[byte] = CONTROL;
        byte += 1;
    }
    class[b'"' as usize] = QUOTE;
    class[b'\\' as usize] = QUOTE;
    class[b'<' as usize] = OPEN;
    class
};

/// `text` as a JSON string that nothing in it can end the `<script>` it is
/// written in. Inside a script the HTML parser reads two sequences: `</script`
/// in any case, which closes it and is written `<\/script`, and `<!`, which
/// starts a comment and is written `\u003c!`. Every other `</` is left as it
/// is.
///
/// A backslash precedes each quote. The quote starts the next copied run.
pub(crate) fn json_string(text: &str, written: &mut Vec<u8>) {
    let bytes = text.as_bytes();
    written.reserve(bytes.len() + bytes.len() / 8 + 2);
    written.push(b'"');
    json_contents(text, written);
    written.push(b'"');
}

pub(crate) fn json_contents(text: &str, written: &mut Vec<u8>) {
    let bytes = text.as_bytes();
    let mut from = 0;
    let mut at = 0;
    // Locate possible escapes in blocks. The scalar writer sees the full suffix,
    // including any script terminator that crosses the block boundary.
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    while let Some(block) = bytes[at..].first_chunk::<19>() {
        let mut mask = json_candidates(block);
        while mask != 0 {
            let index = at + mask.trailing_zeros() as usize;
            // Markup is mostly attributes, so most escapes are a quote a
            // few bytes after the last one.
            if !quote_after_short_run(bytes, index, &mut from, written) {
                escape_at(bytes, index, &mut from, written);
            }
            mask &= mask - 1;
        }
        at += 16;
    }
    while at < bytes.len() {
        if CLASS[bytes[at] as usize] != COPY {
            escape_at(bytes, at, &mut from, written);
        }
        at += 1;
    }
    written.extend_from_slice(&bytes[from..]);
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline]
fn json_candidates(block: &[u8; 19]) -> u32 {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is enabled and each unaligned 16-byte load ends within the 19-byte array.
    unsafe {
        let data = _mm_loadu_si128(block.as_ptr().cast());
        let eq = |byte: u8| _mm_cmpeq_epi8(data, _mm_set1_epi8(byte as i8));
        let control = _mm_cmpeq_epi8(_mm_min_epu8(data, _mm_set1_epi8(31)), data);
        let quotes = _mm_or_si128(eq(b'"'), eq(b'\\'));
        // Only <! and </script can require special handling at a '<'.
        // Filter common tags using the '!' or the 'c' three bytes ahead.
        let next = _mm_loadu_si128(block.as_ptr().add(1).cast());
        let fourth = _mm_loadu_si128(block.as_ptr().add(3).cast());
        let comment = _mm_cmpeq_epi8(next, _mm_set1_epi8(b'!' as i8));
        let script = _mm_cmpeq_epi8(
            _mm_or_si128(fourth, _mm_set1_epi8(32)),
            _mm_set1_epi8(b'c' as i8),
        );
        let open = _mm_and_si128(eq(b'<'), _mm_or_si128(comment, script));
        _mm_movemask_epi8(_mm_or_si128(quotes, _mm_or_si128(control, open))) as u32
    }
}

/// The longest run [`quote_after_short_run`] copies.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
const SHORT_RUN: usize = 32;

/// Write `bytes[*from..at]` and the `\\` before the quote or backslash at
/// `at`, when the run is short. `false`, with nothing written, for any other
/// byte or a longer run, which [`escape_at`] writes.
///
/// A run between two attribute quotes is a few bytes, and a copy of a length
/// known only as it is made costs more than the bytes do. This copies
/// [`SHORT_RUN`] bytes whatever the run's length and keeps the run's share
/// of them: the rest lie past the end that is set, and the next write
/// starts over them.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline(always)]
fn quote_after_short_run(bytes: &[u8], at: usize, from: &mut usize, written: &mut Vec<u8>) -> bool {
    let run = at - *from;
    if CLASS[bytes[at] as usize] != QUOTE || run > SHORT_RUN || bytes.len() - *from < SHORT_RUN {
        return false;
    }
    written.reserve(SHORT_RUN + 1);
    let len = written.len();
    // SAFETY: `bytes` has `SHORT_RUN` bytes from `*from`, checked above, and
    // `written` has room for `SHORT_RUN + 1` past its length, reserved above.
    // The two are separate buffers, one borrowed shared and one uniquely. The
    // new length covers `run` copied bytes and the backslash written at
    // `run`, all of them initialized, and `run + 1 <= SHORT_RUN + 1`.
    unsafe {
        let source = bytes.as_ptr().add(*from);
        let target = written.as_mut_ptr().add(len);
        std::ptr::copy_nonoverlapping(source, target, SHORT_RUN);
        target.add(run).write(b'\\');
        written.set_len(len + run + 1);
    }
    *from = at;
    true
}

#[inline]
fn escape_at(bytes: &[u8], at: usize, from: &mut usize, written: &mut Vec<u8>) {
    match CLASS[bytes[at] as usize] {
        COPY => {}
        QUOTE => {
            written.extend_from_slice(&bytes[*from..at]);
            written.push(b'\\');
            *from = at;
        }
        OPEN => {
            let next = &bytes[at + 1..];
            if next.first() == Some(&b'!') {
                written.extend_from_slice(&bytes[*from..at]);
                written.extend_from_slice(b"\\u003c");
                *from = at + 1;
            } else if next.len() >= 7
                && next[0] == b'/'
                && next[1..7].eq_ignore_ascii_case(b"script")
            {
                written.extend_from_slice(&bytes[*from..=at]);
                written.push(b'\\');
                *from = at + 1;
            }
        }
        _ => {
            written.extend_from_slice(&bytes[*from..at]);
            let byte = bytes[at];
            match byte {
                b'\n' => written.extend_from_slice(b"\\n"),
                b'\r' => written.extend_from_slice(b"\\r"),
                b'\t' => written.extend_from_slice(b"\\t"),
                _ => {
                    const HEX: &[u8; 16] = b"0123456789abcdef";
                    written.extend_from_slice(b"\\u00");
                    written.push(HEX[usize::from(byte >> 4)]);
                    written.push(HEX[usize::from(byte & 15)]);
                }
            }
            *from = at + 1;
        }
    }
}
