//! The HTML value type and the escaping rules around it.

use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};

use crate::attrs::Presence;
use crate::unscoped::Carried;

#[cfg(test)]
#[path = "tests/html.rs"]
mod tests;

/// A finished chunk of markup.
///
/// The inner string is trusted: it comes out of `html!`, which escapes
/// everything interpolated into it. Building one from an untrusted string
/// means going through [`Html::from_raw`], and that is the only place raw
/// markup can enter.
///
/// In a build with debug assertions it also carries the names a script-less
/// template in it reads, until a block with a scope places it; see
/// [`crate::unscoped`]. They are not part of the value.
#[derive(Clone, Default)]
pub struct Html(String, Carried);

impl std::fmt::Debug for Html {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Html").field(&self.0).finish()
    }
}

impl PartialEq for Html {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Html {}

impl Html {
    /// Take a string as markup, unescaped.
    ///
    /// Callers are responsible for the contents. `html!` uses this after it
    /// has escaped every interpolated value.
    pub fn from_raw(raw: String) -> Self {
        Html(raw, Carried::none())
    }

    /// The same markup, carrying `carried` as well.
    #[cfg(debug_assertions)]
    pub(crate) fn carrying(mut self, carried: Carried) -> Self {
        self.1.join(&carried);
        self
    }

    /// Nothing at all — what a caller passes for `children` it has no content
    /// for.
    ///
    /// This is also `Html`'s [`Default`], which is what a component tag takes
    /// for a `children: Html` prop it leaves out: `<Card title="…" />` and
    /// `<Card title="…"></Card>` both arrive here. A component checks for it
    /// with [`Html::is_empty`] when it wants to render a fallback instead.
    pub fn empty() -> Self {
        Html(String::new(), Carried::none())
    }

    /// Join several fragments into one value.
    ///
    /// `html!` renders a single parent element, so a list built in a loop is
    /// several `Html` values rather than one. This is how they become the one
    /// value a `children` argument takes — the pieces land side by side
    /// wherever `@{children}` puts them, inside whatever element the component
    /// wraps them in.
    pub fn concat<I: IntoIterator<Item = Html>>(parts: I) -> Self {
        let mut parts = parts.into_iter();
        let Some(Html(mut out, mut carried)) = parts.next() else {
            return Html::empty();
        };
        // A list's rows are about the same size, so the first one and the
        // number still to come say how much room the rest need. The first
        // row's own buffer is the one that grows, once: later rows run a
        // little longer than the first — an id gains a digit — so an eighth
        // is added, where room for exact copies of the first had the buffer
        // fill near the end and double.
        let (remaining, _) = parts.size_hint();
        let rest = out.len().saturating_mul(remaining);
        out.reserve(rest.saturating_add(rest / 8));
        for part in parts {
            out.push_str(&part.0);
            carried.join(&part.1);
        }
        Html(out, carried)
    }

    /// Escape a string and wrap the result, for markup built by hand.
    pub fn escape(text: &str) -> Self {
        let mut out = String::with_capacity(text.len());
        escape_text_into(text, &mut out);
        Html(out, Carried::none())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Marks a response whose body is a page fragment a layout may wrap.
///
/// Layout layers sit above every route in their subtree, including API
/// handlers and static files. Without this, `route.rs` returning JSON would
/// come back wrapped in `<!DOCTYPE html>`.
#[derive(Debug, Clone, Copy)]
pub struct PageBody;

impl IntoResponse for Html {
    fn into_response(self) -> Response {
        crate::unscoped::unplaced(&self.1);
        let mut res = self.0.into_response();
        res.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        res.extensions_mut().insert(PageBody);
        res
    }
}

/// Room left after a piece of markup that outgrows the buffer it is written
/// into, for what its block writes behind it.
const ROOM_AFTER_MARKUP: usize = 256;

/// Make room in `out` for `len` bytes of markup and the rest of its block.
///
/// `html!` sizes a buffer for its own markup and a short value in each
/// place. A value that is itself markup — a list, a page — outgrows that,
/// and a buffer grown to fit it exactly doubles when the block's closing
/// tags arrive: a second copy of the page, for a few bytes.
fn reserve_for_markup(out: &mut String, len: usize) {
    if out.capacity() - out.len() < len {
        out.reserve(len + ROOM_AFTER_MARKUP);
    }
}

/// A value `html!` can interpolate.
///
/// Implemented by hand rather than blanket-over-`Display`, so that `Html`
/// can opt out of escaping while everything else cannot.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be written into `html!` with `@{{…}}`",
    label = "write `@{{value.to_string()}}`, or interpolate a field of it",
    note = "markup and attributes take a string, a number, a `bool`, a `char`, `Html`, or an `Option` of one",
    note = "a list is rendered in Rust first: `@{{Html::concat(rows.iter().map(|row| html! {{ <li>@{{&row.name}}</li> }}))}}`",
    note = "to hand the value to a `<script>` as data, write `@{{Json(&value)}}` inside the script",
    note = "run: cargo rahti explain RAHTI_RENDER"
)]
pub trait Render {
    /// Write into element content.
    fn render_into(&self, out: &mut String);

    /// Write into a double-quoted attribute value. Defaults to the text
    /// rules plus `"`.
    fn render_attr_into(&self, out: &mut String) {
        self.render_into(out);
    }

    /// Does this value put an attribute on the element at all?
    ///
    /// Defaults to [`Presence::Value`] — a value is written — which is the
    /// answer for a string, a number, and anything an application implements
    /// this trait for. The two that answer differently are the two JSX treats
    /// specially: `Option::None` writes nothing, and a `bool` on a boolean
    /// attribute writes `name=""` or nothing at all.
    ///
    /// `boolean` says whether the attribute is one HTML reads by presence.
    /// `html!` decides that from the name at compile time, because the same
    /// `false` means opposite things on `disabled` and on `aria-hidden`: the
    /// first must disappear, and the second must stay and say `false`.
    fn attribute_presence(&self, boolean: bool) -> Presence {
        let _ = boolean;
        Presence::Value
    }

    /// Whether this value may write markup of its own, rather than text.
    ///
    /// `html!` asks it of the values a `#[component]` with no client code
    /// writes: text is escaped and can carry nothing the client runtime
    /// reads, so a component that writes only text needs no name on its
    /// root, while markup handed in from elsewhere may hold bindings that
    /// read the component's scope. The answer for a type this crate does not
    /// know is "it may".
    #[doc(hidden)]
    fn is_markup(&self) -> bool {
        true
    }

    /// The bindings this value carries from a script-less template, which
    /// the block that places it answers for. Only markup carries any.
    #[doc(hidden)]
    fn carried(&self) -> Option<&Carried> {
        None
    }
}

impl Render for Html {
    /// Already escaped — passes through, which is what makes `@{children}` and
    /// nested components compose.
    fn render_into(&self, out: &mut String) {
        reserve_for_markup(out, self.0.len());
        out.push_str(&self.0);
    }

    fn is_markup(&self) -> bool {
        !self.0.is_empty()
    }

    fn carried(&self) -> Option<&Carried> {
        Some(&self.1)
    }
}

impl Render for str {
    fn render_into(&self, out: &mut String) {
        escape_text_into(self, out);
    }

    fn render_attr_into(&self, out: &mut String) {
        escape_attr_into(self, out);
    }

    fn is_markup(&self) -> bool {
        false
    }
}

impl Render for String {
    fn render_into(&self, out: &mut String) {
        escape_text_into(self, out);
    }

    fn render_attr_into(&self, out: &mut String) {
        escape_attr_into(self, out);
    }

    fn is_markup(&self) -> bool {
        false
    }
}

impl<T: Render + ?Sized> Render for &T {
    fn render_into(&self, out: &mut String) {
        (**self).render_into(out);
    }

    fn render_attr_into(&self, out: &mut String) {
        (**self).render_attr_into(out);
    }

    fn attribute_presence(&self, boolean: bool) -> Presence {
        (**self).attribute_presence(boolean)
    }

    fn is_markup(&self) -> bool {
        (**self).is_markup()
    }

    fn carried(&self) -> Option<&Carried> {
        (**self).carried()
    }
}

/// A value on its way into a block that asks whether it was handed markup:
/// `markup` is set when the value is, and the value goes on to be written.
/// `html!` writes this around the value so the one expression is both asked
/// and rendered, and a type that cannot be rendered is reported there.
#[doc(hidden)]
#[inline(always)]
pub fn mark<'a, T: Render + ?Sized>(value: &'a T, markup: &mut bool) -> &'a T {
    *markup |= value.is_markup();
    value
}

/// Renders the value if present, nothing if not — the usual way to make an
/// attribute or a block conditional.
impl<T: Render> Render for Option<T> {
    fn render_into(&self, out: &mut String) {
        if let Some(value) = self {
            value.render_into(out);
        }
    }

    fn render_attr_into(&self, out: &mut String) {
        if let Some(value) = self {
            value.render_attr_into(out);
        }
    }

    /// Absent means the attribute is not written — `href=@{None}` renders no
    /// `href`, rather than an empty one pointing at the current page. What is
    /// present answers for itself, so `Option<bool>` behaves like the `bool`
    /// inside it.
    fn attribute_presence(&self, boolean: bool) -> Presence {
        match self {
            Some(value) => value.attribute_presence(boolean),
            None => Presence::Absent,
        }
    }

    fn is_markup(&self) -> bool {
        self.as_ref().is_some_and(Render::is_markup)
    }

    fn carried(&self) -> Option<&Carried> {
        self.as_ref().and_then(Render::carried)
    }
}

/// A flag, which on a boolean attribute is the attribute itself.
///
/// `disabled=@{false}` writes no `disabled`, because HTML reads that attribute
/// by whether it is there — `disabled="false"` disables the control. On any
/// other name the flag is an ordinary value: `aria-hidden=@{false}` writes
/// `aria-hidden="false"`, which is a different thing from writing nothing.
impl Render for bool {
    fn render_into(&self, out: &mut String) {
        out.push_str(if *self { "true" } else { "false" });
    }

    fn attribute_presence(&self, boolean: bool) -> Presence {
        match (boolean, self) {
            (false, _) => Presence::Value,
            (true, true) => Presence::Empty,
            (true, false) => Presence::Absent,
        }
    }

    fn is_markup(&self) -> bool {
        false
    }
}

/// Numbers need no escaping, so they go straight in.
macro_rules! render_via_display {
    ($($ty:ty),* $(,)?) => {
        $(impl Render for $ty {
            fn render_into(&self, out: &mut String) {
                use ::std::fmt::Write;
                let _ = write!(out, "{self}");
            }

            fn is_markup(&self) -> bool {
                false
            }
        })*
    };
}

/// Integers are the values a list writes most — an id in every row — so
/// their digits are written directly rather than through the formatter.
macro_rules! render_integer {
    (unsigned: $($ty:ty),*) => {
        $(impl Render for $ty {
            fn render_into(&self, out: &mut String) {
                push_integer(out, false, *self as u64);
            }

            fn is_markup(&self) -> bool {
                false
            }
        })*
    };
    (signed: $($ty:ty),*) => {
        $(impl Render for $ty {
            fn render_into(&self, out: &mut String) {
                push_integer(out, *self < 0, self.unsigned_abs() as u64);
            }

            fn is_markup(&self) -> bool {
                false
            }
        })*
    };
}

/// Write an integer's sign and decimal digits.
fn push_integer(out: &mut String, negative: bool, mut magnitude: u64) {
    // 20 digits hold `u64::MAX`.
    let mut digits = [0_u8; 20];
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (magnitude % 10) as u8;
        magnitude /= 10;
        if magnitude == 0 {
            break;
        }
    }
    if negative {
        out.push('-');
    }
    // Every byte written above is an ASCII digit.
    out.push_str(std::str::from_utf8(&digits[at..]).unwrap_or_default());
}

/// A character is a one-character string, and is escaped as one.
impl Render for char {
    fn render_into(&self, out: &mut String) {
        escape_text_into(self.encode_utf8(&mut [0; 4]), out);
    }

    fn render_attr_into(&self, out: &mut String) {
        escape_attr_into(self.encode_utf8(&mut [0; 4]), out);
    }

    fn is_markup(&self) -> bool {
        false
    }
}

render_integer!(unsigned: u8, u16, u32, u64, usize);
render_integer!(signed: i8, i16, i32, i64, isize);
render_via_display!(u128, i128, f32, f64);

// ------------------------------------------------------------------- script
// The script half of interpolation. Mirrors `Render` from the document side
// rather than sharing it, for the reasons below; everything in this section
// is reached inside a `<script>` body where the macro lifts `@{expr}` past the
// raw-text rule that would otherwise copy it through as JS source.

/// What `@{…}` inside a `<script>` body can interpolate.
///
/// `@{…}` outside a script renders as HTML: a value is escaped as text or an
/// attribute, and a string lands without quotes. Inside a script body the
/// same value has to arrive as self-contained JavaScript source — a number
/// literal for a number, a quoted string for a string, a JSON literal for a
/// struct — because the client runtime evaluates the body verbatim. That is a
/// different set of rules, owned by JS rather than HTML, so it has its own
/// trait rather than overloading `Render`.
///
/// ```ignore
/// html! {
///     <section>
///         <p>"Logged in as "@{user.name}</p>
///         <script>r##"
///             const [count, setCount] = pp.state(@{42});
///             const [name, setName] = pp.state(@{"Ada"});
///             const user = @{Json(&user)};
///         "##</script>
///     </section>
/// }
/// ```
///
/// Primitives write themselves through `Display` — a number is `42`, a flag
/// is `true` — which is the same spelling JS uses. Strings go through
/// `serde_json::to_string`, which is the JSON string literal the author would
/// have written by hand. Anything larger wraps itself in [`Json`] and goes
/// through `serde_json`, which lands as a JSON object, array or literal that
/// JS reads as its own source before the runtime ever sees it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be written into a `<script>` with `@{{…}}`",
    label = "wrap it as `Json(&value)`",
    note = "a script takes a string, a number, a `bool`, a `char` or an `Option` of one as written; anything else is `@{{Json(&value)}}`, whose type derives `serde::Serialize`",
    note = "run: cargo rahti explain RAHTI_RENDER_JS"
)]
pub trait RenderJs {
    /// Write the value as valid, self-contained JavaScript source.
    ///
    /// Nothing in the output may close the surrounding `<script>` or open a
    /// conditional comment, which is what [`neutralise_script_breakouts`] is
    /// for; implementations route quoted or serialised text through it.
    fn render_js_into(&self, out: &mut String);
}

impl RenderJs for str {
    fn render_js_into(&self, out: &mut String) {
        // A JSON string literal is the spelling the author would have written,
        // and `serde_json`'s escaping is the one nobody re-implements. The
        // `<` neutralisation below is what stops a string carrying
        // `</script>` from ending the script early.
        let body = serde_json::to_string(self).expect("a `str` always serialises to a JSON string");
        out.push_str(&neutralise_script_breakouts(&body));
    }
}

impl RenderJs for String {
    fn render_js_into(&self, out: &mut String) {
        str::render_js_into(self, out);
    }
}

impl<T: RenderJs + ?Sized> RenderJs for &T {
    fn render_js_into(&self, out: &mut String) {
        (**self).render_js_into(out);
    }
}

/// Renders the value if present, `null` if not — the literal JS spells for an
/// absent optional, the way `Render` spells it as nothing in markup.
impl<T: RenderJs> RenderJs for Option<T> {
    fn render_js_into(&self, out: &mut String) {
        match self {
            Some(value) => value.render_js_into(out),
            None => out.push_str("null"),
        }
    }
}

/// Integers and flags need no quoting, so they go straight in — JSON, JS and
/// HTML spell them the same way.
macro_rules! render_js_via_display {
    ($($ty:ty),* $(,)?) => {
        $(impl RenderJs for $ty {
            fn render_js_into(&self, out: &mut String) {
                use ::std::fmt::Write;
                let _ = write!(out, "{self}");
            }
        })*
    };
}

render_js_via_display!(
    bool, u8, u16, u32, u64, u128, usize, i8, i16, i32, i64, i128, isize
);

/// A float is written as a number, and `NaN` or an infinity as `null`: a
/// component script's values arrive as JSON, which has no spelling for them.
macro_rules! render_js_float {
    ($($ty:ty),*) => {
        $(impl RenderJs for $ty {
            fn render_js_into(&self, out: &mut String) {
                use ::std::fmt::Write;
                if self.is_finite() {
                    let _ = write!(out, "{self}");
                } else {
                    out.push_str("null");
                }
            }
        })*
    };
}

render_js_float!(f32, f64);

/// A character is a one-character string.
impl RenderJs for char {
    fn render_js_into(&self, out: &mut String) {
        let mut buffer = [0; 4];
        str::render_js_into(self.encode_utf8(&mut buffer), out);
    }
}

/// A `Serialize` value interpolated as a JSON literal inside a `<script>`.
///
/// This is the bridge for anything that is not a primitive or a string — a
/// struct, a map, a `Vec`, a `serde_json::Value` — the way `pp.state(…)`
/// expects to be seeded: with one literal, not a hand-built object.
///
/// ```ignore
/// let user = User { name: "Ada", admin: true };
/// let rows: Vec<Row> = query().await?;
/// html! {
///     <script>r##"
///         const user = @{Json(&user)};
///         const rows = @{Json(&rows)};
///     "##</script>
/// }
/// ```
///
/// `serde_json` spells booleans, `null`, numbers, strings and the rest the way
/// JS does, so its output passes straight through. The one retailoring is
/// [`neutralise_script_breakouts`]: a `<` inside a string value would close
/// the surrounding `<script>` in the HTML parser, so it is rewritten as a JS
/// unicode escape that the HTML parser ignores and the JS parser decodes
/// back to `<`.
pub struct Json<T: serde::Serialize>(pub T);

impl<T: serde::Serialize> RenderJs for Json<T> {
    fn render_js_into(&self, out: &mut String) {
        let body = serde_json::to_string(&self.0).expect(
            "Rahti: `serde_json::to_string` failed on a `Json` interpoland. Its \
             `Serialize` impl returned an error, or a map in it has a key that is not a \
             string. `NaN` and the infinities are not the cause: they are written as `null`.",
        );
        out.push_str(&neutralise_script_breakouts(&body));
    }
}

/// `JSON.parse`-safe and `<script>`-safe in one step.
///
/// The HTML parser ends a `<script>` on the first `</`, no matter whose string
/// literal it sits in, and a `<!--` inside the body opens a comment that the
/// parser only ends back out of with `-->` if it ever sees one. JSON has `<`
/// only inside string values, never as a structural token, so rewriting every
/// `<` to `\u003c` is invisible to a JSON reader and removes both holes at
/// once: the JS parser decodes the escape back to `<`, but the HTML parser
/// never sees a tag start or a comment open.
fn neutralise_script_breakouts(json: &str) -> String {
    if !json.contains('<') {
        // The common case — NaN-free numbers, structs without string data —
        // so the `\u003c` rewrite does not allocate a fresh `String`.
        return json.to_string();
    }
    json.replace('<', "\\u003c")
}

// A value's braces are written as character references, in text and in
// attributes alike. PulsePoint compiles nothing on the page, but it looks up
// every live `{…}` it finds: a bare name reads the block's state and the exact
// source of a compiled binding runs that binding. Braces are not HTML-special,
// so a stored `{count}` would pass HTML escaping untouched and show the
// block's state instead of the user's text. `&#123;` shows a brace
// wherever the browser renders it, and inside the root layout's deferred
// `<template pp-component>` it is raised one more layer (see
// [`render_deferred_children`]) so the runtime reads a reference rather than
// the start of an expression. `Html::from_raw` is the trust boundary: markup
// built through it keeps its braces live.

fn escape_text_into(text: &str, out: &mut String) {
    escape_into(text, out, false, true);
}

pub(crate) fn escape_attr_into(text: &str, out: &mut String) {
    escape_into(text, out, true, true);
}

/// The attribute rules for client source an author wrote — a `{…}` binding
/// `html!` hands down — whose braces are the expression and stay live.
pub(crate) fn escape_source_attr_into(text: &str, out: &mut String) {
    escape_into(text, out, true, false);
}

/// Write `text` with its markup characters as references: the quotes too
/// when `attr`, and the braces when `braces`.
///
/// Most text needs no escaping at all, so it is copied a run at a time
/// rather than a character at a time. Every character that is escaped is
/// ASCII, so a run always ends on a character boundary.
fn escape_into(text: &str, out: &mut String, attr: bool, braces: bool) {
    out.reserve(text.len());
    let mut from = 0;
    for (at, byte) in text.bytes().enumerate() {
        let reference = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' if attr => "&quot;",
            b'\'' if attr => "&#39;",
            b'{' if braces => "&#123;",
            b'}' if braces => "&#125;",
            _ => continue,
        };
        out.push_str(&text[from..at]);
        out.push_str(reference);
        from = at + 1;
    }
    out.push_str(&text[from..]);
}

/// Write a root layout's children into the deferred `<template
/// pp-component>` that `html!` wraps around its `@{children}`.
///
/// The browser decodes one layer of character references while it parses
/// the response, so a value's `&#123;` would reach the runtime as a bare `{`
/// and be compiled as an expression. Every single-layer brace reference is
/// written as `&amp;#123;` instead: the parse leaves `&#123;` standing, and
/// the runtime renders a literal brace. A reference that is already doubled
/// has no `&#` to match and passes through, as does everything inside
/// `<script>` and `<style>`, whose bodies the browser never decodes.
#[doc(hidden)]
pub fn render_deferred_children(children: &Html, out: &mut String) {
    let html = children.as_str();
    let bytes = html.as_bytes();
    reserve_for_markup(out, html.len() + 32);
    // Only a brace reference is rewritten, and a page has few `&` and far
    // fewer of those, so the pass goes from one `&` to the next and copies
    // everything between in one piece. `from` is where the text not yet
    // written starts.
    let mut from = 0;
    // Where the pass has read to: past a reference written, or past a body
    // the browser never decodes.
    let mut past = 0;
    // Tags are read only as far as a reference makes it necessary: up to
    // here, the document is known to be outside `<script>` and `<style>`.
    let mut outside = 0;
    for at in memchr::memchr_iter(b'&', bytes) {
        if at < past {
            continue;
        }
        let Some(reference) = brace_reference_len(&bytes[at..]) else {
            continue;
        };
        if let Some(end) = raw_text_around(html, &mut outside, at) {
            // Inside a body the browser never decodes: as written.
            past = end;
            continue;
        }
        out.push_str(&html[from..at]);
        out.push_str("&amp;");
        from = at + 1;
        past = at + reference;
    }
    out.push_str(&html[from..]);
}

/// A block with client code, with every brace reference a value carried
/// raised one layer, as [`render_deferred_children`] raises a document's.
///
/// The runtime compiles such a block from the DOM wherever it lands — in a
/// layout's chrome outside `@{children}` as much as inside them — and the
/// browser's parse turns a single-layer `&#123;` into a bare `{` there, which
/// the runtime would read as an expression. Raised, the parse leaves
/// `&#123;`, and the runtime renders a brace. A reference already raised
/// passes through, so a block placed in another, or in a document's deferred
/// children, comes out the same. Most blocks carry no brace reference and are
/// handed back untouched.
#[doc(hidden)]
pub fn raise_braces(block: Html) -> Html {
    let bytes = block.as_str().as_bytes();
    if !memchr::memchr_iter(b'&', bytes).any(|at| brace_reference_len(&bytes[at..]).is_some()) {
        return block;
    }
    let mut out = String::new();
    render_deferred_children(&block, &mut out);
    Html::from_raw(out)
}

/// Room a document's buffer is given beyond the page it wraps. See
/// [`render_document_children`].
const DOCUMENT_ROOM: usize = 2048;

/// Write a root layout's children inside the layout's boundary, named `id`.
///
/// Children with no client code are written live, inside a layout-invisible
/// `<pp-fragment>` — the element the client runtime turns the deferred
/// template into — so the page shows, and reads, without JavaScript. The
/// fragment is marked `pp-static`: the runtime keeps its markup as served and
/// never compiles it, so a brace in its text is a character, whoever wrote it.
/// Any other children go into a deferred `<template>` through
/// [`render_deferred_children`]: the browser then never sees a `{…}` in an
/// attribute, a URL or a table before the runtime has rendered it.
///
/// Client code is anything the runtime would evaluate or mount: a bare `{`,
/// a `<script>`, a `<template>` (a loop or children owned by another block).
/// A brace reference is not: it is text — a value's brace, or one an author
/// wrote as `&#123;` — and a live page shows it through
/// [`render_live_children`]. A `<style>` body is CSS, and its braces decide
/// nothing.
#[doc(hidden)]
pub fn render_document_children(children: &Html, id: &str, out: &mut String) {
    // Room for the page, and for what the wrap writes into the finished
    // document afterwards — its head furniture, the metadata tags and their
    // template — so that neither copies the document to make it.
    out.reserve(children.as_str().len() + DOCUMENT_ROOM);
    if has_client_code(children.as_str()) {
        out.push_str("<template pp-component=\"");
        out.push_str(id);
        out.push_str("\">");
        render_deferred_children(children, out);
        out.push_str("</template>");
    } else {
        out.push_str("<pp-fragment style=\"display:contents\" pp-component=\"");
        out.push_str(id);
        out.push_str("\" pp-static>");
        render_live_children(children.as_str(), out);
        out.push_str("</pp-fragment>");
    }
}

/// Write children with no client code where the browser shows them as they
/// are: every brace reference one encoding layer down.
///
/// `html!` sends a brace an author wrote doubled, `&amp;#123;`, for the
/// runtime to read back inside a deferred template. Served live, nothing reads
/// it back, so it goes out as `&#123;`, which the browser shows as `{` — the
/// brace a value carries already arrives that way. Bodies the browser never
/// decodes, `<script>` and `<style>`, are written as they are.
fn render_live_children(html: &str, out: &mut String) {
    let bytes = html.as_bytes();
    // As in `render_deferred_children`: from one `&` to the next.
    let mut from = 0;
    let mut past = 0;
    let mut outside = 0;
    for at in memchr::memchr_iter(b'&', bytes) {
        if at < past {
            continue;
        }
        let doubled = bytes
            .get(at + 1..at + 5)
            .is_some_and(|name| name.eq_ignore_ascii_case(b"amp;"));
        if !doubled || brace_reference_len(&bytes[at + 4..]).is_none() {
            continue;
        }
        if let Some(end) = raw_text_around(html, &mut outside, at) {
            past = end;
            continue;
        }
        // `&amp;#123;` → `&#123;`: keep the `&`, drop the `amp;`.
        out.push_str(&html[from..=at]);
        from = at + 5;
        past = from;
    }
    out.push_str(&html[from..]);
}

/// Whether `html` holds anything the client runtime evaluates or mounts. See
/// [`render_document_children`].
///
/// Every page passes through here, so the scan looks only for what is rare:
/// the two tags, whole, and a `{`. Tags are read only around a brace found,
/// to tell a `<style>` body from markup. `html!` writes element names in
/// lower case — an upper-case tag is a component call — so the tags are
/// matched as written, in either case for trusted markup.
fn has_client_code(html: &str) -> bool {
    // A searcher is built once: building one costs more than running it over
    // a page.
    static TAGS: std::sync::LazyLock<[memchr::memmem::Finder<'static>; 4]> =
        std::sync::LazyLock::new(|| {
            ["<script", "<template", "<SCRIPT", "<TEMPLATE"].map(memchr::memmem::Finder::new)
        });
    let bytes = html.as_bytes();
    if TAGS.iter().any(|tag| tag.find(bytes).is_some()) {
        return true;
    }
    let mut outside = 0;
    // Where a `<style>` body the scan found itself in ends.
    let mut past = 0;
    for at in memchr::memchr_iter(b'{', bytes) {
        if at < past {
            continue;
        }
        match raw_text_around(html, &mut outside, at) {
            // A `<style>` body: CSS, whose braces open nothing.
            Some(end) => past = end,
            None => return true,
        }
    }
    false
}

/// The length of the brace reference `tail` starts with, if it starts with
/// one. `tail` starts at the reference's `&`, which is not looked at: a
/// doubled reference is read from the `;` of its `&amp;`.
///
/// A page of escaped text has an `&` in every `&amp;` and `&lt;`, and this
/// is asked of each, so it is decided a byte at a time: `&lt;` is turned
/// away at its third byte, with nothing compared against the whole list.
fn brace_reference_len(tail: &[u8]) -> Option<usize> {
    let matches = |reference: &str| {
        tail.get(1..reference.len())
            .is_some_and(|rest| rest.eq_ignore_ascii_case(&reference.as_bytes()[1..]))
            .then_some(reference.len())
    };
    match (tail.get(1)?, tail.get(2)?) {
        (b'#', b'1') => matches("&#123;").or_else(|| matches("&#125;")),
        (b'#', b'x' | b'X') => matches("&#x7b;").or_else(|| matches("&#x7d;")),
        (b'l' | b'L', b'b' | b'B') => matches("&lbrace;"),
        (b'r' | b'R', b'b' | b'B') => matches("&rbrace;"),
        _ => None,
    }
}

/// The end of the `<script>` or `<style>` element `at` lies inside, if it
/// lies inside one.
///
/// `outside` is how far the document's tags have been read, and is moved on
/// to `at`, or past the element found around it. Elements are read in order
/// from there because a `<script` inside a script's own text opens nothing.
fn raw_text_around(html: &str, outside: &mut usize, at: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    while *outside < at {
        let Some(found) = memchr::memchr(b'<', &bytes[*outside..at]) else {
            break;
        };
        let open = *outside + found;
        // Only `<script` and `<style` open such a body, so the next letter
        // rules out every other tag.
        let len = match bytes.get(open + 1) {
            Some(b's' | b'S') => raw_text_element_len(&html[open..]).unwrap_or(1),
            _ => 1,
        };
        *outside = open + len;
        if *outside > at {
            return Some(*outside);
        }
    }
    *outside = (*outside).max(at);
    None
}

/// Separate a dollar sign from the client binding `html!` is about to write.
///
/// PulsePoint keeps `${…}` as literal text, which is right for text that says
/// so, but a `"$"` and a `{price}` are two things the author wrote, and side by
/// side in a string they read as that one placeholder. So the sign goes out as
/// a binding of its own, `{"$"}{price}`, which every render path already
/// understands and which `html!` registers like any other. It is a constant,
/// so a value that ends in `$` decides nothing but whether it is written.
///
/// Every trailing sign moves, or the first one left would meet the new brace.
#[doc(hidden)]
pub fn guard_binding_dollar(out: &mut String) {
    let mut signs = 0;
    while let Some(len) = trailing_dollar_len(out) {
        out.truncate(out.len() - len);
        signs += 1;
    }
    for _ in 0..signs {
        out.push_str("{\"$\"}");
    }
}

/// The length of the dollar sign `markup` ends in, whether written as itself
/// or as a character reference, which the browser's parse turns into the sign.
fn trailing_dollar_len(markup: &str) -> Option<usize> {
    if markup.ends_with('$') {
        return Some(1);
    }
    let body = markup.strip_suffix(';')?;
    let name = &body[body.rfind('&')? + 1..];
    let is_dollar = match name.strip_prefix('#') {
        Some(number) => {
            let (digits, radix) = match number.strip_prefix(['x', 'X']) {
                Some(hex) => (hex, 16),
                None => (number, 10),
            };
            digits.bytes().all(|b| b.is_ascii_hexdigit())
                && u32::from_str_radix(digits, radix) == Ok(u32::from('$'))
        }
        None => name == "dollar",
    };
    is_dollar.then_some(name.len() + 2)
}

/// The length of the `<script>…</script>` or `<style>…</style>` element that
/// `tail` opens, through its end tag — or the rest of the input when the end
/// tag is missing. `None` when `tail` opens anything else.
fn raw_text_element_len(tail: &str) -> Option<usize> {
    let name = ["script", "style"].into_iter().find(|name| {
        let after = 1 + name.len();
        tail.get(1..after)
            .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
            && tail[after..].starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
    })?;
    // Each `</` is a candidate, compared in place: lowercasing a copy of the
    // input to search it would copy the rest of the document once per
    // `<script>` on the page.
    let mut from = 1;
    while let Some(found) = tail[from..].find("</") {
        let close_at = from + found;
        let after = close_at + 2;
        if tail
            .get(after..after + name.len())
            .is_some_and(|tag| tag.eq_ignore_ascii_case(name))
        {
            return Some(
                tail[close_at..]
                    .find('>')
                    .map_or(tail.len(), |end| close_at + end + 1),
            );
        }
        from = after;
    }
    Some(tail.len())
}
