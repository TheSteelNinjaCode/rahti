//! The page's client registry: every piece of client code `html!` compiled,
//! served as one same-origin module.
//!
//! The browser runtime never compiles page text — it runs only what this
//! module registers with `pp.registerClient`. That is what lets the default
//! Content-Security-Policy leave out `'unsafe-eval'`, and what keeps markup
//! injected into a page inert: a `{…}` no template wrote is not in the
//! registry, so the runtime renders it as text.
//!
//! `html!` submits one [`ClientCode`] per binding, handler and component
//! script it compiles; [`module`] gathers them on first use. The generated
//! router serves the module at [`PATH`], and `public/js/main.js` imports it
//! after the runtime and before `pp.mount()`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::html::RenderJs;

pub use crate::definition::{
    Callback, ClientComponent, Definition, FromBinding, Import, Nests, Prop, PropValue,
    RendersOnServer, Required, TagLiteral, TakesClientCode, ToProp, Uses,
    a_tag_may_leave_out_this_prop_so_its_type_has_a_default, definition_of, nests, optional_prop,
    prop, render_tag, renders_in_colgroup, renders_in_optgroup, renders_in_select,
    renders_while_loading, require, takes_client_code, used, with_attributes, write_prop,
};

#[cfg(test)]
#[path = "tests/client.rs"]
mod tests;

/// Where the generated router serves the client registry.
pub const PATH: &str = "/_rahti/client.js";

/// What a registry entry is, which decides the table it lands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ClientKind {
    /// A `{…}` binding: `(scope) => value`.
    Expression,
    /// An `on…={…}` handler: `function (scope, event)`.
    Handler,
    /// A component `<script>`: `function (pp, __pp_server)`.
    Script,
}

/// One compiled piece of client code. Submitted by `html!`; not written by
/// hand.
#[derive(Debug)]
pub struct ClientCode {
    pub kind: ClientKind,
    /// The source as the runtime reads it back off the page, or a script's
    /// `pp-script` key.
    pub key: &'static str,
    /// The registry function, as JavaScript source.
    pub js: &'static str,
    /// A script that reads nothing of `pp` but `pp.props`, which the runtime
    /// then mounts with no hooks system (`propsOnly` in the registry).
    pub props_only: bool,
}

inventory::collect!(ClientCode);

/// Where a template wrote one piece of client code. `html!` submits one per
/// binding, handler and script in a build with debug assertions and none in
/// a release build, so a development diagnostic can name the Rust line a
/// failing expression was written on and a release binary carries nothing.
#[derive(Debug)]
pub struct ClientOrigin {
    pub kind: ClientKind,
    /// The [`ClientCode::key`] of the code written there.
    pub key: &'static str,
    /// The file, as the build names it: `src/app/page.rs`.
    pub file: &'static str,
    /// The line the code starts on.
    pub line: u32,
    /// The component that wrote it, by the key the route's description gives
    /// it and a runtime message names it by: a client component's
    /// `file#Function`, a route file's path; empty for markup a server
    /// component wrote, which is its placing file's.
    pub component: &'static str,
    /// The attribute the code is the value of, as HTML writes it (`key`,
    /// `onclick`); empty for text, a script and a `pp-for`.
    pub attribute: &'static str,
}

inventory::collect!(ClientOrigin);

/// The registry module and its validator.
#[derive(Debug)]
pub struct Module {
    pub source: String,
    pub etag: String,
}

/// The registry module for every [`ClientCode`] linked into this binary.
pub fn module() -> &'static Module {
    static MODULE: OnceLock<Module> = OnceLock::new();
    MODULE.get_or_init(|| build(inventory::iter::<ClientCode>()))
}

/// The compiled code of the component script registered under `key`.
pub fn script(key: &str) -> Option<&'static str> {
    inventory::iter::<ClientCode>()
        .find(|entry| entry.kind == ClientKind::Script && entry.key == key)
        .map(|entry| entry.js)
}

fn build<'a>(entries: impl IntoIterator<Item = &'a ClientCode>) -> Module {
    build_placed(entries).0
}

/// One registry entry and the lines of the module it occupies, from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placed {
    kind: ClientKind,
    key: &'static str,
    first_line: usize,
    last_line: usize,
}

fn build_placed<'a>(entries: impl IntoIterator<Item = &'a ClientCode>) -> (Module, Vec<Placed>) {
    // Sorted and de-duplicated, so the module — and its ETag — depends only
    // on what was compiled, never on link order.
    let mut tables: BTreeMap<ClientKind, BTreeMap<&'static str, &'static str>> = BTreeMap::new();
    let mut props_only = std::collections::BTreeSet::new();
    for entry in entries {
        tables
            .entry(entry.kind)
            .or_default()
            .entry(entry.key)
            .or_insert(entry.js);
        if entry.kind == ClientKind::Script && entry.props_only {
            props_only.insert(entry.key);
        }
    }

    let mut placed = Vec::new();
    let mut source = String::from(
        "// Generated by Rahti: this application's client code, compiled ahead of time.\n\
         // An identifier the code does not declare reads the scope, then the global object.\n",
    );
    // Keep the generated line count identical for diagnostic locations.
    if cfg!(debug_assertions) {
        source.push_str("const __pp_trace = globalThis[Symbol.for('rahti.trace')]; \
            const __pp_table = __pp_trace ? __pp_trace.table : (_, table) => table; \
            const __pp_read = (scope, name) => name in scope ? (__pp_trace?.read(name), scope[name]) : globalThis[name];\n");
    } else {
        source.push_str("const __pp_read = (scope, name) => (name in scope ? scope[name] : globalThis[name]);\n");
    }
    source.push_str("globalThis.pp.registerClient({\n");
    // The line the next entry starts on, counted as the module is written.
    let mut line = source.matches('\n').count() + 1;
    for (kind, name) in [
        (ClientKind::Expression, "expressions"),
        (ClientKind::Handler, "handlers"),
        (ClientKind::Script, "scripts"),
    ] {
        if cfg!(debug_assertions) {
            source.push_str(&format!("  {name}: __pp_table('{name}', {{\n"));
        } else {
            source.push_str(&format!("  {name}: {{\n"));
        }
        line += 1;
        for (key, js) in tables.get(&kind).into_iter().flatten() {
            let quoted = serde_json::to_string(key).expect("a string always serializes");
            source.push_str(&format!("    {quoted}: {js},\n"));
            let last_line = line + js.matches('\n').count();
            placed.push(Placed {
                kind,
                key,
                first_line: line,
                last_line,
            });
            line = last_line + 1;
        }
        source.push_str(if cfg!(debug_assertions) {
            "  }),\n"
        } else {
            "  },\n"
        });
        line += 1;
    }
    // One line, so no entry above moves.
    let keys: Vec<String> = props_only
        .iter()
        .map(|key| serde_json::to_string(key).expect("a string always serializes"))
        .collect();
    source.push_str(&format!("  propsOnly: [{}],\n", keys.join(", ")));
    source.push_str("});\n");

    let etag = format!("\"{:016x}\"", fnv1a64(&source));
    (Module { source, etag }, placed)
}

/// Where a development diagnostic's client code was written, as
/// `file.rs:line` strings.
///
/// Development only: the origins exist in a build with debug assertions, and
/// the lookup tables are built by the first diagnostic that asks.
pub(crate) struct Origins {
    placed: Vec<Placed>,
    written: Vec<&'static ClientOrigin>,
}

impl Origins {
    /// The origins of every piece of client code linked into this binary.
    fn linked() -> &'static Origins {
        static ORIGINS: OnceLock<Origins> = OnceLock::new();
        ORIGINS.get_or_init(|| Origins {
            placed: build_placed(inventory::iter::<ClientCode>()).1,
            written: inventory::iter::<ClientOrigin>().collect(),
        })
    }

    /// Run `with` over the origins of the code this server serves: what was
    /// compiled, and once a template patch has been applied, the code the
    /// patch added, with each patched file's code placed where that file
    /// now writes it.
    pub(crate) fn with_current<R>(with: impl FnOnce(&Origins) -> R) -> R {
        let added = crate::hot::client_code();
        let patched = crate::hot::client_origins();
        if added.is_empty() && patched.is_empty() {
            return with(Self::linked());
        }
        let current = Origins {
            placed: build_placed(inventory::iter::<ClientCode>().chain(added)).1,
            written: patched_origins(inventory::iter::<ClientOrigin>(), &patched),
        };
        with(&current)
    }

    /// The origins of `codes` as `written` records them.
    #[cfg(test)]
    pub(crate) fn of(codes: &[ClientCode], written: &'static [ClientOrigin]) -> Origins {
        Origins {
            placed: build_placed(codes).1,
            written: written.iter().collect(),
        }
    }

    /// Whether `key` is the source of a registered binding or handler.
    pub(crate) fn knows(&self, key: &str) -> bool {
        self.written
            .iter()
            .any(|origin| origin.kind != ClientKind::Script && origin.key == key)
    }

    /// Every place the binding or handler whose source is `key` was written.
    pub(crate) fn of_source(&self, key: &str) -> Vec<Place> {
        self.places(
            |origin| origin.kind != ClientKind::Script && origin.key == key,
            0,
        )
    }

    /// The source of the binding or handler a stack frame at `line` of the
    /// registry module ran, and the places it was written. A frame inside a
    /// component script has no source to quote and names the line of the
    /// script it is on, because a script's lines are served as written.
    pub(crate) fn of_module_line(&self, line: usize) -> Option<(Option<&'static str>, Vec<Place>)> {
        let entry = self
            .placed
            .iter()
            .find(|entry| (entry.first_line..=entry.last_line).contains(&line))?;
        let into_script = match entry.kind {
            // The entry's first line opens the function, and the script's
            // own first line follows it.
            ClientKind::Script => line.saturating_sub(entry.first_line + 1),
            _ => 0,
        };
        let places = self.places(
            |origin| origin.kind == entry.kind && origin.key == entry.key,
            into_script,
        );
        Some((
            (entry.kind != ClientKind::Script).then_some(entry.key),
            places,
        ))
    }

    /// The files whose blocks render as the boundary a page called `id`.
    /// The runtime numbers the instances of one block (`card_3b91f0ae_2`),
    /// so an id names a block exactly or with such a number after it.
    pub(crate) fn files_of_component(&self, id: &str) -> Vec<&'static str> {
        let mut files: Vec<&'static str> = self.of_block(id).map(|origin| origin.file).collect();
        files.sort_unstable();
        files.dedup();
        files
    }

    /// Where the block a page called `id` starts writing client code: its
    /// script, or without one its first binding.
    pub(crate) fn start_of_block(&self, id: &str) -> Option<String> {
        let first = |kind: fn(&ClientKind) -> bool| {
            self.of_block(id)
                .filter(|origin| kind(&origin.kind))
                .min_by_key(|origin| (origin.file, origin.line))
        };
        first(|kind| *kind == ClientKind::Script)
            .or_else(|| first(|_| true))
            .map(|origin| format!("{}:{}", origin.file, origin.line))
    }

    /// Where the block a page called `id` writes its rows' `key={…}`: the
    /// places a report about duplicate keys is about.
    pub(crate) fn keys_of_block(&self, id: &str) -> Vec<Place> {
        let mut places: Vec<Place> = self
            .of_block(id)
            .filter(|origin| origin.attribute == "key")
            .map(|origin| Place {
                file: origin.file,
                line: origin.line as usize,
                component: origin.component,
            })
            .collect();
        places.sort();
        places.dedup();
        places
    }

    /// The code the block a page called `id` wrote. A block `html!` named
    /// with a number of its own, as a scripted child block is
    /// (`page_3b91f0ae_2`), reads like an instance of the block it is
    /// written in, so the block of exactly that name answers first.
    fn of_block<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'static ClientOrigin> + 'a {
        // The block of exactly that name, else the block the runtime
        // numbered this instance of.
        let exact = self.written.iter().any(|origin| origin.component == id);
        self.written
            .iter()
            .copied()
            .filter(move |origin| match exact {
                true => origin.component == id,
                false => names(id, origin.component),
            })
    }

    /// The places of the matching origins, in file and then line order.
    fn places(&self, matches: impl Fn(&ClientOrigin) -> bool, add: usize) -> Vec<Place> {
        let mut places: Vec<Place> = self
            .written
            .iter()
            .filter(|origin| matches(origin))
            .map(|origin| Place {
                file: origin.file,
                line: origin.line as usize + add,
                component: origin.component,
            })
            .collect();
        places.sort();
        places.dedup();
        places
    }
}

/// `compiled` with the origins of each file a template patch rewrote
/// replaced by where that file writes its code now. `patched` holds each
/// such file, as the build names it, and its code.
fn patched_origins(
    compiled: impl Iterator<Item = &'static ClientOrigin>,
    patched: &[(String, Vec<&'static ClientOrigin>)],
) -> Vec<&'static ClientOrigin> {
    let rewritten = |file: &str| {
        let file = file.replace('\\', "/");
        patched.iter().any(|(patched, _)| *patched == file)
    };
    compiled
        .filter(|origin| !rewritten(origin.file))
        .chain(
            patched
                .iter()
                .flat_map(|(_, origins)| origins.iter().copied()),
        )
        .collect()
}

/// One place client code was written, and the block that wrote it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    pub(crate) file: &'static str,
    pub(crate) line: usize,
    /// [`ClientOrigin::component`]: empty when the template is no block of
    /// its own.
    pub(crate) component: &'static str,
}

impl std::fmt::Display for Place {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}:{}", self.file, self.line)
    }
}

/// Whether the component a page names `id` is the one `html!` recorded as
/// `component`: a route file by its path, a client component by its
/// `file#Function`. A message that names only the file matches every
/// component of it.
pub(crate) fn names(id: &str, component: &str) -> bool {
    !component.is_empty() && (id == component || component.split('#').next() == Some(id))
}

/// The route serving [`module`] at [`PATH`].
pub fn routes() -> Router {
    Router::new().route(PATH, get(serve))
}

pub(crate) async fn serve(headers: HeaderMap) -> Response {
    // A development server that took a template patch serves the code the
    // patch added with what was compiled.
    let added = crate::hot::client_code();
    if !added.is_empty() {
        let patched = build(inventory::iter::<ClientCode>().chain(added));
        return (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/javascript; charset=utf-8"),
                ),
                (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            ],
            patched.source,
        )
            .into_response();
    }
    let module = module();
    let etag = HeaderValue::from_str(&module.etag).expect("a hex ETag is a valid header");
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|value| value == etag)
    {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/javascript; charset=utf-8"),
            ),
            // Revalidated on every load, so a redeploy is picked up at once.
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            (header::ETAG, etag),
        ],
        // Borrowed from the process-wide module rather than copied per request.
        Bytes::from_static(module.source.as_bytes()),
    )
        .into_response()
}

/// A copy of a value a template hands to more than one component tag.
///
/// A tag takes its props by value, so `html!` hands each tag of a value read
/// twice its own copy. Through a generic function the copy is the same
/// `Clone::clone` call, and a `Copy` value such as a `&str` is not reported
/// by `clippy::clone_on_copy` in the application that wrote the template.
///
/// `html!` writes the call; an application never does.
#[doc(hidden)]
#[inline(always)]
pub fn __share<T: Clone>(value: &T) -> T {
    value.clone()
}

/// A Rust value a route's JavaScript reads, cut down to the paths it reads.
///
/// `{project.owner.name}` and `project.title` in a script send
/// `{"owner":{"name":…},"title":…}` and nothing else of `project`, so a field
/// the page never reads never reaches the browser. A path is the keys read
/// in order; `*` is each element of an array, and an empty path is the
/// whole value at that point. A key the value does not have (`length` on an
/// array, a method's name on a string) keeps what the browser needs to read
/// it: an array's length, a string or number whole.
///
/// `html!` writes the call; an application never does.
pub fn project<T: serde::Serialize + ?Sized>(value: &T, paths: &[&[&str]]) -> serde_json::Value {
    let value = serde_json::to_value(value).expect(
        "Rahti: a Rust value a template's JavaScript reads did not serialise. Its \
         `Serialize` impl returned an error, or a map in it has a key that is not a string.",
    );
    prune(value, paths)
}

/// `value` with only what `paths` read in it.
fn prune(value: serde_json::Value, paths: &[&[&str]]) -> serde_json::Value {
    use serde_json::Value;
    if paths.iter().any(|path| path.is_empty()) {
        return value;
    }
    match value {
        Value::Object(mut map) => {
            let mut kept = serde_json::Map::new();
            for path in paths {
                let key = path[0];
                if kept.contains_key(key) {
                    continue;
                }
                let Some(child) = map.remove(key) else {
                    continue;
                };
                let tails: Vec<&[&str]> = paths
                    .iter()
                    .filter(|other| other[0] == key)
                    .map(|other| &other[1..])
                    .collect();
                kept.insert(key.to_string(), prune(child, &tails));
            }
            Value::Object(kept)
        }
        Value::Array(items) => {
            // `rows.length` reads how many, `row.title` in a loop reads each.
            let each: Vec<&[&str]> = paths
                .iter()
                .filter(|path| path[0] == "*")
                .map(|path| &path[1..])
                .collect();
            if each.is_empty() {
                return Value::Array(vec![Value::Null; items.len()]);
            }
            Value::Array(items.into_iter().map(|item| prune(item, &each)).collect())
        }
        // A loop that reads nothing of its rows sends how many there are.
        _ if paths.iter().all(|path| path[0].is_empty()) => Value::Null,
        scalar => scalar,
    }
}

/// Write a component script's server values as its `pp-data` attribute: one
/// JSON array, in the order the script reads them as `__pp_server`.
///
/// The attribute is single-quoted. JSON is mostly double quotes, and each
/// written as `&quot;` made the attribute twice the size of its JSON; a
/// single quote is rare in JSON. `<` and `>` stay references so that nothing
/// reading the markup for its tags takes one inside the value for a tag's.
pub fn write_script_data(values: &[&dyn RenderJs], out: &mut String) {
    let mut json = String::from("[");
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        value.render_js_into(&mut json);
    }
    json.push(']');

    out.reserve(json.len() + 11);
    out.push_str(" pp-data='");
    let mut written = 0;
    for (at, byte) in json.bytes().enumerate() {
        let reference = match byte {
            b'&' => "&amp;",
            b'\'' => "&#39;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            _ => continue,
        };
        out.push_str(&json[written..at]);
        out.push_str(reference);
        written = at + 1;
    }
    out.push_str(&json[written..]);
    out.push('\'');
}

fn fnv1a64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
