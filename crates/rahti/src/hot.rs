//! Template edits applied to a running development server.
//!
//! A template is static markup with values written between its pieces, and
//! most edits to one change only the markup: a word, a class, an element.
//! Those need no compiler. In a build with debug assertions `html!` records
//! each template's pieces in a [`Template`] and writes them through
//! [`fixed`], which lets the text of a piece be replaced while the process
//! runs. The development tool works out what an edit changed, and the server
//! takes it as a patch: for each template of one file, text to find in its
//! compiled pieces and what stands there now, and the client code the edit
//! added, already compiled.
//!
//! A patch is refused whole when it does not fit what was compiled, and the
//! tool then builds as it does for any other edit. A release build records
//! nothing and writes each piece as the literal it is.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

use serde_json::Value;

use crate::client::{ClientCode, ClientKind, ClientOrigin};

/// One `html!` as it was compiled: where it is written, and its static
/// markup in the order it is written to a page.
#[derive(Debug)]
pub struct Template {
    /// The file, as the build names it: `src/app/page.rs`.
    pub file: &'static str,
    /// The line and column of the `html!`, both from 1.
    pub line: u32,
    pub column: u32,
    /// How far into the rendered block a name may be inserted after it is
    /// rendered: text before this offset keeps its length. `0` is none.
    pub late: u32,
    pub statics: &'static [&'static str],
}

/// A [`Template`] linked into this binary. Submitted by `html!`.
#[derive(Debug)]
pub struct Registered(pub &'static Template);

inventory::collect!(Registered);

/// Whether any piece has been replaced: the one thing a render reads when
/// none has.
static PATCHED: AtomicBool = AtomicBool::new(false);

/// The replaced pieces, by template and index, and which of them each file's
/// last patch wrote.
#[derive(Default)]
struct Replaced {
    text: HashMap<(usize, usize), String>,
    by_file: HashMap<String, Vec<(usize, usize)>>,
    /// For each patched file, the mark the tool gave the source the patch
    /// was made from, and whether its templates read as compiled: a file
    /// edited and put back renders what was built.
    sources: HashMap<String, (String, bool)>,
}

static REPLACED: RwLock<Option<Replaced>> = RwLock::new(None);

/// Client code patches added, leaked: the registry holds `&'static str`.
static CLIENT: Mutex<Vec<&'static ClientCode>> = Mutex::new(Vec::new());

/// For each patched file, as the build names it, where its client code is
/// written now, leaked: a diagnostic holds `&'static` origins.
static ORIGINS: Mutex<Vec<(String, Vec<&'static ClientOrigin>)>> = Mutex::new(Vec::new());

fn address(template: &'static Template) -> usize {
    std::ptr::from_ref(template) as usize
}

/// For each path a request asked for, the files whose templates rendered
/// while it was answered, in every request since this server started.
#[cfg(debug_assertions)]
static RENDERED: Mutex<Option<HashMap<String, Vec<&'static str>>>> = Mutex::new(None);

/// The files whose templates rendered outside any request, as a loading
/// region does once at startup: their markup is on every page.
#[cfg(debug_assertions)]
static UNREQUESTED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Note that a template of `file` rendered for the request being answered,
/// or outside one.
#[cfg(debug_assertions)]
fn rendered(file: &'static str) {
    if crate::auth::with_request_path(|path| rendered_for(path, file)).is_none()
        && let Ok(mut unrequested) = UNREQUESTED.lock()
        && !unrequested.iter().any(|known| std::ptr::eq(*known, file))
    {
        unrequested.push(file);
    }
}

#[cfg(debug_assertions)]
fn rendered_for(path: &str, file: &'static str) {
    let Ok(mut rendered) = RENDERED.lock() else {
        return;
    };
    let rendered = rendered.get_or_insert_with(HashMap::new);
    match rendered.get_mut(path) {
        Some(files) if files.iter().any(|known| std::ptr::eq(*known, file)) => {}
        Some(files) => files.push(file),
        None => {
            rendered.insert(path.to_string(), vec![file]);
        }
    }
}

/// The paths whose pages a template of `file` has rendered for, which are
/// the routes an edit to that file can reach: none when no request has
/// rendered one, since no page has shown it yet. `None` when a template of
/// the file rendered outside a request, as a loading region does: its
/// markup is on every page.
#[cfg(debug_assertions)]
pub(crate) fn routes_rendering(file: &str) -> Option<Vec<String>> {
    let same = |known: &&'static str| known.replace('\\', "/") == file;
    if UNREQUESTED.lock().ok()?.iter().any(same) {
        return None;
    }
    let rendered = RENDERED.lock().ok()?;
    let mut routes: Vec<String> = rendered
        .iter()
        .flatten()
        .filter(|(_, files)| files.iter().any(same))
        .map(|(path, _)| path.clone())
        .collect();
    routes.sort();
    Some(routes)
}

/// A build without debug assertions records no templates.
#[cfg(not(debug_assertions))]
pub(crate) fn routes_rendering(_file: &str) -> Option<Vec<String>> {
    None
}

/// Write piece `index` of `template`: its replacement when a patch gave one,
/// and the compiled text otherwise.
#[inline]
pub fn fixed(out: &mut String, template: &'static Template, index: usize) {
    #[cfg(debug_assertions)]
    if index == 0 {
        rendered(template.file);
    }
    if PATCHED.load(Ordering::Relaxed)
        && let Ok(replaced) = REPLACED.read()
        && let Some(text) = replaced
            .as_ref()
            .and_then(|replaced| replaced.text.get(&(address(template), index)))
    {
        out.push_str(text);
        return;
    }
    out.push_str(template.statics[index]);
}

/// Each patched file with the mark of the source its patch was made from,
/// which is how the tool tells a file this server renders as it reads now
/// from one edited since. `as_compiled` picks the files whose patch put
/// their templates back as they were built, or the ones it changed.
pub(crate) fn patched(as_compiled: bool) -> Value {
    let replaced = REPLACED.read().ok();
    let sources = replaced
        .as_ref()
        .and_then(|replaced| replaced.as_ref())
        .map(|replaced| &replaced.sources);
    Value::Object(
        sources
            .into_iter()
            .flatten()
            .filter(|(_, (_, compiled))| *compiled == as_compiled)
            .map(|(file, (mark, _))| (file.clone(), Value::String(mark.clone())))
            .collect(),
    )
}

/// The client code patches have added to what was compiled.
pub(crate) fn client_code() -> Vec<&'static ClientCode> {
    CLIENT.lock().map(|code| code.clone()).unwrap_or_default()
}

/// Where each patched file writes its client code now.
pub(crate) fn client_origins() -> Vec<(String, Vec<&'static ClientOrigin>)> {
    ORIGINS
        .lock()
        .map(|origins| origins.clone())
        .unwrap_or_default()
}

/// The block that wrote code the edited file has at `line`, which the build
/// compiled at line `was` under `key`: the compiled code there, else the
/// first compiled code after it. Empty when the file has none.
/// The block a piece of patched code is written in. Code in children with
/// a `<script>` of their own carries the line of their component tag
/// (`child`), and is named as `html!` names that block: after the file's
/// convention block (`convention`), or outside a convention file after the
/// template's own. Any other code is the template's own block's.
fn block_of<'a>(
    compiled: impl Iterator<Item = &'a ClientOrigin> + Clone,
    key: &str,
    was: u64,
    child: Option<u64>,
    convention: Option<&str>,
) -> &'static str {
    let own = block_at(compiled, key, was);
    match child {
        Some(tag) => format!("{}_c{tag}", convention.unwrap_or(own)).leak(),
        None => own,
    }
}

fn block_at<'a>(
    compiled: impl Iterator<Item = &'a ClientOrigin> + Clone,
    key: &str,
    was: u64,
) -> &'static str {
    let at = |origin: &&ClientOrigin| u64::from(origin.line) == was;
    // A template's own code is in its own block, never in a child block
    // written inside it, which the patch names on its own.
    let compiled =
        compiled.filter(|origin| crate::client::writer_of(origin.component) == origin.component);
    compiled
        .clone()
        .find(|origin| at(origin) && origin.key == key)
        .or_else(|| compiled.clone().find(at))
        .or_else(|| {
            compiled
                .filter(|origin| u64::from(origin.line) >= was)
                .min_by_key(|origin| origin.line)
        })
        .map_or("", |origin| origin.component)
}

/// Apply a patch for one file, replacing whatever the last patch for that
/// file did. Nothing changes unless all of it fits. Answers whether a page
/// can render differently for it: an edit to a comment patches nothing.
///
/// ```json
/// { "file": "src/app/page.rs", "source": "9f2c…",
///   "templates": [{ "line": 9, "column": 5,
///                   "edits": [{ "find": "…", "replace": "…" }] }],
///   "client": [{ "kind": "expression", "key": "…", "js": "…" }],
///   "origins": [{ "kind": "expression", "key": "…", "line": 12, "was": 11 }] }
/// ```
///
/// `origins` is every piece of client code the file writes as it reads now,
/// with the line it starts on and the line the build compiled it at, so a
/// browser error is placed on the edited file's lines.
pub(crate) fn apply(patch: &Value) -> Result<bool, String> {
    apply_to(
        inventory::iter::<Registered>().map(|registered| registered.0),
        inventory::iter::<ClientOrigin>(),
        patch,
    )
}

fn kind_of(name: Option<&str>) -> Result<ClientKind, String> {
    match name {
        Some("expression") => Ok(ClientKind::Expression),
        Some("handler") => Ok(ClientKind::Handler),
        Some("script") => Ok(ClientKind::Script),
        other => Err(format!("{other:?} is not a kind of client code")),
    }
}

fn apply_to<'a>(
    templates: impl Iterator<Item = &'static Template> + Clone,
    compiled_origins: impl Iterator<Item = &'a ClientOrigin> + Clone,
    patch: &Value,
) -> Result<bool, String> {
    let file = patch["file"].as_str().ok_or("the patch names no file")?;
    let mut text = Vec::new();
    for template_patch in patch["templates"].as_array().into_iter().flatten() {
        let (line, column) = (&template_patch["line"], &template_patch["column"]);
        let template = templates
            .clone()
            .find(|template| {
                template.file.replace('\\', "/") == file
                    && line.as_u64() == Some(template.line.into())
                    && column.as_u64() == Some(template.column.into())
            })
            .ok_or_else(|| format!("no template was compiled at {file}:{line}:{column}"))?;
        let mut pieces: HashMap<usize, String> = HashMap::new();
        for edit in template_patch["edits"].as_array().into_iter().flatten() {
            let (find, replace) = (
                edit["find"].as_str().unwrap_or(""),
                edit["replace"].as_str().unwrap_or(""),
            );
            let index =
                place(template, find).map_err(|why| format!("{file}:{line}: {why}: {find:?}"))?;
            let piece = pieces
                .entry(index)
                .or_insert_with(|| template.statics[index].to_string());
            if !piece.contains(find) {
                return Err(format!("{file}:{line}: two edits overlap: {find:?}"));
            }
            *piece = piece.replacen(find, replace, 1);
        }
        text.extend(
            pieces
                .into_iter()
                .map(|(index, piece)| ((address(template), index), piece)),
        );
    }
    let mut client = Vec::new();
    for code in patch["client"].as_array().into_iter().flatten() {
        let kind = kind_of(code["kind"].as_str())?;
        let (Some(key), Some(js)) = (code["key"].as_str(), code["js"].as_str()) else {
            return Err("client code needs a key and its JavaScript".to_string());
        };
        client.push((kind, key.to_string(), js.to_string()));
    }

    let in_file = compiled_origins.filter(|origin| origin.file.replace('\\', "/") == file);
    let mut origins = Vec::new();
    for code in patch["origins"].as_array().into_iter().flatten() {
        let kind = kind_of(code["kind"].as_str())?;
        let (Some(key), Some(line), Some(was)) = (
            code["key"].as_str(),
            code["line"]
                .as_u64()
                .and_then(|line| u32::try_from(line).ok()),
            code["was"].as_u64(),
        ) else {
            return Err("an origin needs a key, a line and the line it was compiled at".into());
        };
        let component = block_of(
            in_file.clone(),
            key,
            was,
            code["child"].as_u64(),
            crate::dev::convention_block(file),
        );
        let attribute: &'static str = match code["attribute"].as_str() {
            Some(attribute) => attribute.to_string().leak(),
            None => "",
        };
        origins.push((kind, key.to_string(), line, component, attribute));
    }

    let mut replaced = REPLACED
        .write()
        .map_err(|_| "the patch store is poisoned")?;
    let replaced = replaced.get_or_insert_with(Replaced::default);
    let mut before: Vec<_> = replaced
        .by_file
        .remove(file)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|key| Some((key, replaced.text.remove(&key)?)))
        .collect();
    before.sort();
    text.sort();
    let mut changed = before != text;
    replaced
        .by_file
        .insert(file.to_string(), text.iter().map(|(key, _)| *key).collect());
    replaced.text.extend(text);
    let as_compiled = replaced.by_file[file].is_empty() && client_added_by(patch).is_empty();
    match patch["source"].as_str() {
        Some(mark) => replaced
            .sources
            .insert(file.to_string(), (mark.to_string(), as_compiled)),
        None => replaced.sources.remove(file),
    };
    if let Ok(mut known) = CLIENT.lock() {
        for (kind, key, js) in client {
            if !known
                .iter()
                .any(|code| code.kind == kind && code.key == key)
            {
                changed = true;
                known.push(Box::leak(Box::new(ClientCode {
                    kind,
                    key: key.leak(),
                    js: js.leak(),
                })));
            }
        }
    }
    if let Ok(mut known) = ORIGINS.lock() {
        let file_name: &'static str = file.to_string().leak();
        let now: Vec<&'static ClientOrigin> = origins
            .into_iter()
            .map(|(kind, key, line, component, attribute)| {
                &*Box::leak(Box::new(ClientOrigin {
                    kind,
                    key: key.leak(),
                    file: file_name,
                    line,
                    component,
                    attribute,
                }))
            })
            .collect();
        known.retain(|(patched, _)| patched != file);
        known.push((file.to_string(), now));
    }
    PATCHED.store(true, Ordering::Relaxed);
    Ok(changed)
}

/// The keys of the client code a patch carries.
fn client_added_by(patch: &Value) -> Vec<&str> {
    patch["client"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|code| code["key"].as_str())
        .collect()
}

/// The piece of `template` that `find` is in, when it is in exactly one
/// place of the compiled markup and replacing it moves nothing a name is
/// later inserted in front of.
fn place(template: &Template, find: &str) -> Result<usize, &'static str> {
    if find.is_empty() {
        return Err("an edit has nothing to find");
    }
    let mut found = None;
    for (index, piece) in template.statics.iter().enumerate() {
        let mut matches = piece.match_indices(find);
        if let Some((at, _)) = matches.next() {
            if found.is_some() || matches.next().is_some() {
                return Err("the compiled markup has this text more than once");
            }
            found = Some((index, at));
        }
    }
    match found {
        None => Err("the compiled markup does not have this text"),
        Some((0, at)) if at < template.late as usize => {
            Err("this text is ahead of a name the block is given when it renders")
        }
        Some((index, _)) => Ok(index),
    }
}

#[cfg(test)]
#[path = "tests/hot.rs"]
mod tests;
