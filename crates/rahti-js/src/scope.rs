//! The names a file's client code reads that nothing can supply.
//!
//! A route file and a client component each have one scope: what their
//! script declares. A binding reads that scope, the rows of the loops it is
//! written in, and `pp`; a handler reads its event too. A script reads what it declares itself. Either may
//! read the window. A name that is none of those is `undefined` on the page,
//! or a `ReferenceError` when the code runs:
//!
//! ```text
//! <p hidden={domians.length > 0}>"No domains yet."</p>     // no such name
//! <button onclick={laod()}>"Reload"</button>               // no such name
//! <script>r##"
//!     const [domains, setDomains] = pp.state([]);
//!     async function load() {
//!         setDomians(await pp.rpc("list_domains", {}));    // no such name
//!     }
//! "##</script>
//! ```
//!
//! Children written between a component's tags are written in the same file
//! and read the same scope. Server markup, a template with no client code of
//! its own, renders in the scope of whichever file places it, which `html!`
//! cannot see; its names are not checked here, and the runtime names the tag
//! and file of one that fails.

use std::collections::HashSet;
use std::ops::Range;

use crate::Code;
use crate::template::{ClientKind, ClientSource};

/// What a handler may call its event, and the element it fired on.
pub const EVENT_NAMES: [&str; 6] = ["event", "e", "$event", "target", "currentTarget", "el"];

/// What the Tailwind scaffold's `main.js` publishes on the window before
/// mounting.
pub const PUBLISHED: [&str; 1] = ["twMerge"];

/// Set by `rahti-build` via `cargo:rustc-env` to the project's `css.engine`.
pub const CSS_ENGINE_ENV: &str = "RAHTI_CSS_ENGINE";

/// The names `main.js` publishes under this `css.engine`.
///
/// Only the Tailwind scaffold imports the merge helper, so under `plain` or
/// `none` a bare `twMerge` is a name nothing supplies and a `ReferenceError`
/// in the browser. A crate with no Rahti build script, a component library,
/// has no engine to consult, and its code runs in whichever application
/// mounts it, so the name is admitted there.
pub fn published(engine: Option<&str>) -> &'static [&'static str] {
    match engine {
        None | Some("tailwind") => &PUBLISHED,
        Some(_) => &[],
    }
}

/// A name some piece of the file's code reads and nothing supplies.
#[derive(Debug, PartialEq)]
pub struct Unknown {
    /// Which of the sources reads it.
    pub source: usize,
    /// `script`, `binding` or `handler`.
    pub place: &'static str,
    pub name: String,
    /// Where in that source the name is first written.
    pub span: Range<usize>,
    /// The names that code could have read instead, sorted.
    pub known: Vec<String>,
}

/// Every name the code of one file's template reads that nothing supplies,
/// in source order.
pub fn unknown(sources: &[ClientSource]) -> Vec<Unknown> {
    unknown_under(sources, std::env::var(CSS_ENGINE_ENV).ok().as_deref())
}

/// [`unknown`], for a project on the named `css.engine`.
pub fn unknown_under(sources: &[ClientSource], engine: Option<&str>) -> Vec<Unknown> {
    // Most templates have no client code at all.
    if sources.is_empty() {
        return Vec::new();
    }
    let published = published(engine);
    let scope = file_scope(sources);
    let mut found = Vec::new();

    for (index, source) in sources.iter().enumerate() {
        let (code, place, mut known): (Code, &'static str, HashSet<&str>) = match source.kind {
            ClientKind::Script => {
                let Ok(script) = crate::component_script(&source.source) else {
                    continue;
                };
                let own: HashSet<&str> = scope
                    .iter()
                    .flatten()
                    .map(String::as_str)
                    .filter(|name| script.bindings.iter().any(|own| own == name))
                    .collect();
                (Code::Script, "script", own)
            }
            ClientKind::Expression | ClientKind::Handler => {
                // A script that does not compile is reported by itself.
                let Some(scope) = &scope else {
                    continue;
                };
                let Some(read) = markup_code(source, scope.iter().map(String::as_str).collect())
                else {
                    continue;
                };
                read
            }
        };
        known.extend(published);
        for (name, span) in crate::free_names(code, &source.source) {
            if known.contains(name.as_str()) || crate::is_global(&name) {
                continue;
            }
            let mut known: Vec<String> = known
                .iter()
                .filter(|name| !EVENT_NAMES.contains(name) && !PUBLISHED.contains(name))
                .map(|name| name.to_string())
                .collect();
            known.sort();
            found.push(Unknown {
                source: index,
                place,
                name,
                span,
                known,
            });
        }
    }
    found
}

/// What the file's one script declares: none for a template without one,
/// and `None` for a script that does not compile.
pub fn file_scope(sources: &[ClientSource]) -> Option<Vec<String>> {
    match sources
        .iter()
        .find(|source| source.kind == ClientKind::Script)
    {
        Some(script) => crate::component_script(&script.source)
            .ok()
            .map(|script| script.bindings),
        None => Some(Vec::new()),
    }
}

/// How a binding or handler is read, and the names it can read: `scope`,
/// `pp`, the rows of the loops it is written in, and a handler's event. `None` inside a `pp-for`
/// written some other way than the two forms whose rows are known.
pub fn markup_code<'a>(
    source: &'a ClientSource,
    mut known: HashSet<&'a str>,
) -> Option<(Code, &'static str, HashSet<&'a str>)> {
    known.insert("pp");
    for directive in &source.loops {
        known.extend(loop_names(directive)?);
    }
    Some(if source.kind == ClientKind::Handler {
        known.extend(EVENT_NAMES);
        (Code::Handler, "handler", known)
    } else {
        (Code::Expression, "binding", known)
    })
}

/// The names a `pp-for="item in items"` or `pp-for="(item, index) in items"`
/// gives its rows; `None` when the directive is written some other way.
pub fn loop_names(directive: &str) -> Option<Vec<&str>> {
    let (variables, _) = directive.split_once(" in ")?;
    let variables = variables.trim();
    let names: Vec<&str> = match variables
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        Some(pair) => pair.split(',').map(str::trim).collect(),
        None => vec![variables],
    };
    names
        .iter()
        .all(|name| crate::is_valid_js_identifier(name))
        .then_some(names)
}
