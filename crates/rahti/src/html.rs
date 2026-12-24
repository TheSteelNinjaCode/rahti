//! The HTML value type and the escaping rules around it.

use std::cell::Cell;
use std::sync::OnceLock;

use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};

use crate::attrs::Presence;
use crate::definition::{PreparedDefinition, Uses};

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
/// Beside its text it carries what a route's description needs of it: the
/// client components its tags name ([`crate::client::Uses`]), and for a
/// route file's template, the file. Neither is part of the value.
#[derive(Clone, Default)]
pub struct Html {
    content: Content,
    file: &'static str,
}

#[derive(Clone)]
enum Content {
    Owned(String, Uses),
    Mixed(String, Segments),
    Fixed(&'static PreparedMarkup),
}

impl Default for Content {
    fn default() -> Self {
        Self::Owned(String::new(), Uses::new())
    }
}

mod segments;
pub(crate) use segments::Segments;
pub use segments::{Nested, SegmentPlan};

/// The largest buffer kept for the next template: a list row's, not a page's.
const SPARE_ROOM: usize = 1024;

thread_local! {
    /// The buffer the last small template [`Html::concat`] copied gave up,
    /// empty. See [`Html::__buffer`].
    static SPARE: Cell<String> = const { Cell::new(String::new()) };
}

/// One immutable placement, shared by all requests for this build.
#[doc(hidden)]
pub struct PreparedMarkup {
    text: String,
    uses: Uses,
    file: &'static str,
    json: OnceLock<PreparedDefinition>,
    wire: OnceLock<(String, String)>,
    ssr: OnceLock<String>,
}

impl PreparedMarkup {
    fn html(&'static self) -> Html {
        Html {
            content: Content::Fixed(self),
            file: self.file,
        }
    }

    pub(crate) fn json(&self) -> &PreparedDefinition {
        self.json
            .get_or_init(|| PreparedDefinition::for_markup(&self.text, &self.uses))
    }

    pub(crate) fn wire(&self) -> Option<&(String, String)> {
        let prefix = crate::assets::active_prefix()?;
        (160..=65535).contains(&self.text.len()).then(|| {
            self.wire.get_or_init(|| {
                let id = segments::plan_id(prefix, [self.text.as_bytes()]);
                let suffix = format!(r#","plan":["{id}",{}]}}"#, self.text.encode_utf16().count());
                (id, suffix)
            })
        })
    }

    pub(crate) fn ssr(&self) -> &str {
        self.ssr.get_or_init(|| {
            let mut out = String::new();
            crate::ssr::sanitize_into(&self.text, &self.uses, &mut out);
            out
        })
    }
}

impl std::fmt::Debug for Html {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Html").field(&self.as_str()).finish()
    }
}

impl PartialEq for Html {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Html {}

impl Html {
    /// Take a string as markup, unescaped.
    ///
    /// Callers are responsible for the contents. `html!` uses this after it
    /// has escaped every interpolated value.
    pub fn from_raw(raw: String) -> Self {
        Html {
            content: Content::Owned(raw, Uses::new()),
            file: "",
        }
    }

    /// Markup `html!` wrote, with the client components its tags name.
    #[doc(hidden)]
    pub fn __using(raw: String, uses: Uses) -> Self {
        Html {
            content: Content::Owned(raw, uses),
            file: "",
        }
    }

    #[doc(hidden)]
    pub fn __segmented(
        text: String,
        uses: Uses,
        plan: Option<&'static SegmentPlan>,
        ends: [usize; 4],
    ) -> Self {
        if let Some(plan) = plan
            && uses.is_empty()
        {
            if let Some(parts) = plan.bind(&text, ends) {
                return Self {
                    content: Content::Mixed(text, parts),
                    file: "",
                };
            }
            return Self::__using(text, plan.uses.clone());
        }
        Self::__using(text, uses)
    }

    pub(crate) fn segments(&self) -> Option<&Segments> {
        match &self.content {
            Content::Mixed(_, parts) => Some(parts),
            _ => None,
        }
    }

    /// Generated only for a placement with no request-dependent operations.
    #[doc(hidden)]
    pub fn __prepare(
        storage: &'static OnceLock<PreparedMarkup>,
        render: impl FnOnce() -> Html,
    ) -> Self {
        storage
            .get_or_init(|| {
                let (text, uses, file) = render().into_parts();
                PreparedMarkup {
                    text,
                    uses,
                    file,
                    json: OnceLock::new(),
                    wire: OnceLock::new(),
                    ssr: OnceLock::new(),
                }
            })
            .html()
    }

    pub(crate) fn prepared(&self) -> Option<&'static PreparedMarkup> {
        match self.content {
            Content::Owned(..) | Content::Mixed(..) => None,
            Content::Fixed(value) => Some(value),
        }
    }

    /// The same markup, as the template of the route file `file`. `html!`
    /// writes this in a page, a layout, an error page and a 404.
    #[doc(hidden)]
    pub fn __route(mut self, file: &'static str) -> Self {
        if self.file.is_empty() {
            self.file = file;
        }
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
        Html::default()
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
        let Some(first) = parts.next() else {
            return Html::empty();
        };
        // A list's rows are about the same size, so the first one and the
        // number still to come say how much room the rest need. The first
        // row's own buffer is the one that grows, once: later rows run a
        // little longer than the first — an id gains a digit — so an eighth
        // is added, where room for exact copies of the first had the buffer
        // fill near the end and double.
        let (remaining, _) = parts.size_hint();
        let (mut text, mut uses, mut file) = first.into_parts();
        let rest = text.len().saturating_mul(remaining);
        text.reserve(rest.saturating_add(rest / 8));
        for part in parts {
            text.push_str(part.as_str());
            uses.join(part.uses());
            if file.is_empty() {
                file = part.file;
            }
            // The row is copied, and the next one is about to ask for a
            // buffer of the size this one is giving up.
            part.spare();
        }
        Html::from_parts(text, uses, file)
    }

    /// The buffer a template of `room` bytes is written into.
    ///
    /// A list is rendered a row at a time, each row into a buffer of its
    /// own that [`Html::concat`] copies and lets go. The buffer the last row
    /// gave up is handed to the next one here, so a list of a hundred rows
    /// asks the allocator for two buffers, not a hundred.
    #[doc(hidden)]
    #[inline]
    pub fn __buffer(room: usize) -> String {
        if room <= SPARE_ROOM
            && let Ok(spare) = SPARE.try_with(Cell::take)
        {
            if spare.capacity() >= room {
                return spare;
            }
            if spare.capacity() > 0 {
                // Too small for this template; the next may be its size.
                let _ = SPARE.try_with(|kept| kept.set(spare));
            }
        }
        String::with_capacity(room)
    }

    /// Keep this markup's buffer for the next small template on this thread.
    fn spare(self) {
        if let Content::Owned(mut text, _) | Content::Mixed(mut text, _) = self.content
            && (1..=SPARE_ROOM).contains(&text.capacity())
        {
            // Emptied before it is kept: nothing of one template is ever
            // read through another.
            text.clear();
            let _ = SPARE.try_with(|spare| spare.set(text));
        }
    }

    /// Escape a string and wrap the result, for markup built by hand.
    pub fn escape(text: &str) -> Self {
        let mut out = String::with_capacity(text.len());
        escape_text_into(text, &mut out);
        Html::from_raw(out)
    }

    pub fn as_str(&self) -> &str {
        match &self.content {
            Content::Owned(text, _) | Content::Mixed(text, _) => text,
            Content::Fixed(value) => &value.text,
        }
    }

    pub fn into_string(self) -> String {
        self.into_parts().0
    }

    pub fn is_empty(&self) -> bool {
        self.as_str().is_empty()
    }

    /// The client components this markup's tags name.
    pub(crate) fn uses(&self) -> &Uses {
        match &self.content {
            Content::Owned(_, uses) => uses,
            Content::Mixed(_, parts) => &parts.plan.uses,
            Content::Fixed(value) => &value.uses,
        }
    }

    /// The route file this is the template of, or `""`.
    pub(crate) fn file(&self) -> &'static str {
        self.file
    }

    /// Text, uses and file, apart.
    pub(crate) fn into_parts(self) -> (String, Uses, &'static str) {
        match self.content {
            Content::Owned(text, uses) => (text, uses, self.file),
            Content::Mixed(text, parts) => (text, parts.plan.uses.clone(), self.file),
            Content::Fixed(value) => (value.text.clone(), value.uses.clone(), self.file),
        }
    }

    /// Markup put back together from [`Html::into_parts`].
    pub(crate) fn from_parts(text: String, uses: Uses, file: &'static str) -> Self {
        Html {
            content: Content::Owned(text, uses),
            file,
        }
    }
}

/// What a page response carries beside its text, for the layouts that wrap
/// it: the client components it names and the route file it is.
#[derive(Clone)]
pub(crate) struct Template {
    file: &'static str,
    source: Source,
}

#[derive(Clone)]
enum Source {
    Owned(Uses),
    Mixed(Segments),
    Fixed(&'static PreparedMarkup),
}

impl Template {
    pub(crate) fn split(html: Html) -> (axum::body::Body, Self) {
        let (body, source) = match html.content {
            Content::Owned(text, uses) => (text.into(), Source::Owned(uses)),
            Content::Mixed(text, parts) => (text.into(), Source::Mixed(parts)),
            Content::Fixed(value) => (value.text.as_str().into(), Source::Fixed(value)),
        };
        (
            body,
            Self {
                file: html.file,
                source,
            },
        )
    }

    pub(crate) fn restore(
        template: Option<Self>,
        bytes: axum::body::Bytes,
    ) -> Result<Html, std::string::FromUtf8Error> {
        let Some(Self { file, source }) = template else {
            return String::from_utf8(bytes.into()).map(Html::from_raw);
        };
        // A layer can replace the response while retaining extensions.
        let content = match source {
            Source::Fixed(value) if std::ptr::eq(value.text.as_bytes(), bytes.as_ref()) => {
                Content::Fixed(value)
            }
            Source::Fixed(value) => {
                Content::Owned(String::from_utf8(bytes.into())?, value.uses.clone())
            }
            Source::Owned(uses) => Content::Owned(String::from_utf8(bytes.into())?, uses),
            Source::Mixed(parts) => {
                let text = String::from_utf8(bytes.into())?;
                if parts.matches(&text) {
                    Content::Mixed(text, parts)
                } else {
                    Content::Owned(text, parts.plan.uses.clone())
                }
            }
        };
        Ok(Html { content, file })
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
        let (body, template) = Template::split(self);
        let mut res = Response::new(body);
        res.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        res.extensions_mut().insert(PageBody);
        res.extensions_mut().insert(template);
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
    label = "call `.to_string()`, or interpolate a field of it",
    note = "markup and attributes take a string, a number, a `bool`, a `char`, `Html`, or an `Option` of one",
    note = "a list is rendered in Rust: `@{{Html::concat(rows.iter().map(|row| html! {{ <li>@{{row.name}}</li> }}))}}`",
    note = "to hand the value to a `<script>` as data, write `@{{value}}` inside the script",
    note = "run: cargo rahti explain RAHTI_RENDER"
)]
pub trait Render {
    /// Write into element content.
    fn render_into(&self, out: &mut String);

    #[doc(hidden)]
    fn __rahti_markup(&self) -> Option<&Html> {
        None
    }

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

    /// The client components this value's tags name, which the template
    /// placing it carries on. Only markup names any.
    #[doc(hidden)]
    fn uses(&self) -> Option<&Uses> {
        None
    }
}

impl Render for Html {
    fn __rahti_markup(&self) -> Option<&Html> {
        Some(self)
    }

    /// Already escaped — passes through, which is what makes `@{children}` and
    /// nested components compose.
    fn render_into(&self, out: &mut String) {
        reserve_for_markup(out, self.as_str().len());
        out.push_str(self.as_str());
    }

    fn uses(&self) -> Option<&Uses> {
        Some(Html::uses(self))
    }
}

impl Render for str {
    fn render_into(&self, out: &mut String) {
        escape_text_into(self, out);
    }

    fn render_attr_into(&self, out: &mut String) {
        escape_attr_into(self, out);
    }
}

impl Render for String {
    fn render_into(&self, out: &mut String) {
        escape_text_into(self, out);
    }

    fn render_attr_into(&self, out: &mut String) {
        escape_attr_into(self, out);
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

    fn uses(&self) -> Option<&Uses> {
        (**self).uses()
    }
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

    fn uses(&self) -> Option<&Uses> {
        self.as_ref().and_then(Render::uses)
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
}

/// Numbers need no escaping, so they go straight in.
macro_rules! render_via_display {
    ($($ty:ty),* $(,)?) => {
        $(impl Render for $ty {
            fn render_into(&self, out: &mut String) {
                use ::std::fmt::Write;
                let _ = write!(out, "{self}");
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
        })*
    };
    (signed: $($ty:ty),*) => {
        $(impl Render for $ty {
            fn render_into(&self, out: &mut String) {
                push_integer(out, *self < 0, self.unsigned_abs() as u64);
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
/// struct — because the script reads it as data. That is a
/// different set of rules, owned by JS rather than HTML, so it has its own
/// trait rather than overloading `Render`.
///
/// ```ignore
/// html! {
///     <section>
///         <p>"Logged in as "@{user.name}</p>
///         <script>r##"
///             const [count, setCount] = pp.state(@{count});
///             const user = @{user};
///         "##</script>
///     </section>
/// }
/// ```
///
/// Every value goes through `serde_json`, whose JSON is the literal JS reads
/// as its own source before the runtime ever sees it, so any type that
/// derives `serde::Serialize` stands in a script as it is written.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be written into a `<script>` with `@{{…}}`",
    label = "add `#[derive(serde::Serialize)]` to `{Self}`",
    note = "a script takes any value whose type implements `serde::Serialize`, written as JSON: `const rows = @{{rows}};`",
    note = "run: cargo rahti explain RAHTI_RENDER_JS"
)]
pub trait RenderJs {
    /// Write the value as valid, self-contained JavaScript source.
    ///
    /// Nothing in the output may close the surrounding `<script>` or open a
    /// conditional comment, which is what [`neutralise_script_breakouts_into`] is
    /// for; implementations route quoted or serialised text through it.
    fn render_js_into(&self, out: &mut String);
}

/// Every `Serialize` value is written as its JSON literal, the spelling JS
/// reads as its own source: a number is `42`, a flag `true`, a string a quoted
/// literal, `None` and a non-finite float `null`, and a struct, map or `Vec`
/// the object or array the author would have written by hand.
///
/// The one retailoring is [`neutralise_script_breakouts_into`]: a `<` inside a
/// string value would close the surrounding `<script>` in the HTML parser, so
/// it is rewritten as a JS unicode escape that the HTML parser ignores and the
/// JS parser decodes back to `<`.
impl<T: serde::Serialize + ?Sized> RenderJs for T {
    fn render_js_into(&self, out: &mut String) {
        let body = serde_json::to_string(self).expect(
            "Rahti: `serde_json::to_string` failed on a `<script>` server value. Its \
             `Serialize` impl returned an error, or a map in it has a key that is not a \
             string. `NaN` and the infinities are not the cause: they are written as `null`.",
        );
        super::exact::notice::<T>("a script reads", &body);
        neutralise_script_breakouts_into(&body, out);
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
fn neutralise_script_breakouts_into(json: &str, out: &mut String) {
    let mut from = 0;
    for (at, byte) in json.bytes().enumerate() {
        if byte == b'<' {
            out.push_str(&json[from..at]);
            out.push_str("\\u003c");
            from = at + 1;
        }
    }
    out.push_str(&json[from..]);
}

// A value's braces are written as character references, in text and in
// attributes alike. A route file's template reaches the runtime as text, and
// the runtime looks up every `{…}` in it: a bare name reads the file's
// state, and the exact source of a compiled binding runs that binding.
// Braces are not HTML-special, so a stored `{count}` would pass HTML
// escaping untouched and show the file's state instead of the user's text.
// The runtime reads `&#123;` as a brace and never as a binding.
// `Html::from_raw` is the trust boundary: markup built through it keeps its
// braces live.

pub(crate) fn escape_text_into(text: &str, out: &mut String) {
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
