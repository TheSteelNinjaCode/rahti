//! The names a block's client code reads that nothing can supply.
//!
//! A binding reads the block's scope: what its script declares, the rows of
//! the loops it is written in, and `pp`. A script reads what it declares
//! itself. Either may read the window. A name that is none of those is
//! `undefined` on the page, or a `ReferenceError` when the code runs:
//!
//! ```ignore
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
//! A script's names are certain whatever the block is: it runs as a function
//! handed `pp`, and reads nothing else it does not declare. A binding's are
//! certain only in a block that has one script of its own. Fragment-rooted
//! children read the component they are passed to, so their names are not
//! looked at.
//!
//! A template with no script renders in the scope of whichever block places
//! it, and `html!` sees one template at a time. Written inline in another
//! template's markup, `@{if admin { html! { … } } else { Html::empty() }}`,
//! it is part of that template's block, and its code is checked there with
//! the rest. Built anywhere else — bound to a `let`, returned by a function —
//! its block is known only when the page renders: it can be handed to a
//! component, which then reads the name in its own scope. So the names it
//! reads ([`unscoped`]) go with its markup in a build with debug assertions,
//! and the block that renders them ([`placing_scope`]) answers for each as
//! the page is rendered; see `rahti::unscoped`.
//!
//! ```ignore
//! let shaped = html! { <p>"tick "{tick}</p> };             // whose `tick`?
//! html! { <Frame>@{shaped}</Frame> … <script>…</script> }  // `Frame`'s
//! ```

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use rahti_js::Code;

use crate::parse::{ClientKind, ClientSource, Error};

/// What a handler may call its event, and the element it fired on.
const EVENT_NAMES: [&str; 6] = ["event", "e", "$event", "target", "currentTarget", "el"];

/// What the Tailwind scaffold's `main.js` publishes on the window before
/// mounting.
const PUBLISHED: [&str; 1] = ["twMerge"];

/// Set by `rahti-build` via `cargo:rustc-env` to the project's `css.engine`.
const CSS_ENGINE_ENV: &str = "RAHTI_CSS_ENGINE";

/// The names `main.js` publishes under this `css.engine`.
///
/// Only the Tailwind scaffold imports the merge helper, so under `plain` or
/// `none` a bare `twMerge` is a name nothing supplies and a `ReferenceError`
/// in the browser. A crate with no Rahti build script — a component library —
/// has no engine to consult, and its code runs in whichever application
/// mounts it, so the name is admitted there.
fn published(engine: Option<&str>) -> &'static [&'static str] {
    match engine {
        None | Some("tailwind") => &PUBLISHED,
        Some(_) => &[],
    }
}

/// A name some piece of the block's code reads and nothing supplies.
#[derive(Debug, PartialEq)]
pub struct Unknown {
    /// Which of the block's sources reads it.
    pub source: usize,
    /// `script`, `binding` or `handler`.
    pub place: &'static str,
    pub name: String,
    /// Where in that source the name is first written.
    pub span: Range<usize>,
    /// The names that code could have read instead, sorted.
    pub known: Vec<String>,
}

/// Refuses the first name the block's code reads that nothing supplies.
///
/// `sources` is the template's own code followed by the code of the
/// script-less templates written inline in its markup
/// (`Parsed::nested_code`), which reads this block's scope as the
/// template's own does.
pub fn check(sources: &[ClientSource]) -> Result<(), Error> {
    let Some(unknown) = unknown(sources).into_iter().next() else {
        return Ok(());
    };
    let locator = crate::rpc_calls::Locator::new(&sources[unknown.source]);
    Err(Error {
        span: locator.span(&unknown.span),
        msg: crate::authoring::unknown_name(
            unknown.place,
            &unknown.name,
            &unknown.known,
            &locator.line_at(unknown.span.start),
        ),
    })
}

/// Every name the block's code reads that nothing supplies, in source order.
pub fn unknown(sources: &[ClientSource]) -> Vec<Unknown> {
    unknown_under(sources, std::env::var(CSS_ENGINE_ENV).ok().as_deref())
}

/// [`unknown`], for a project on the named `css.engine`.
pub fn unknown_under(sources: &[ClientSource], engine: Option<&str>) -> Vec<Unknown> {
    let published = published(engine);
    // Most blocks have no client code at all.
    if sources.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let scopes = scopes(sources);

    for (index, source) in sources.iter().enumerate() {
        if source.foreign {
            continue;
        }
        // What a script declares, to say which name was meant.
        let own = match source.kind {
            ClientKind::Script => rahti_js::component_script(&source.source)
                .map(|script| script.bindings)
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let (code, place, mut known): (Code, &'static str, HashSet<&str>) = match source.kind {
            ClientKind::Script => (
                Code::Script,
                "script",
                own.iter().map(String::as_str).collect(),
            ),
            ClientKind::Expression | ClientKind::Handler => {
                let Some(Some(scope)) = scopes.get(&source.block) else {
                    continue;
                };
                // A root attribute is the caller's to evaluate. In a block
                // with a script that is refused elsewhere or is the page's
                // own; in one that declares nothing it is simply not this
                // block's name.
                if scope.is_empty() && source.on_root && source.kind == ClientKind::Expression {
                    continue;
                }
                let known: HashSet<&str> = scope.iter().map(String::as_str).collect();
                let Some(read) = markup_code(source, known) else {
                    continue;
                };
                read
            }
        };
        known.extend(published);
        for (name, span) in rahti_js::free_names(code, &source.source) {
            if known.contains(name.as_str()) || rahti_js::is_global(&name) {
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

/// What each block of the template declares, by block. `None` is a block
/// whose scope is not written in the template.
///
/// A binding reads the scope of the block it is written in: that block's one
/// script. A block with a scope and no script source — an empty `<script>`,
/// or a script-less component `html!` gave one — declares nothing. A block
/// with no scope of its own reads the block that places this template.
fn scopes(sources: &[ClientSource]) -> HashMap<usize, Option<Vec<String>>> {
    let mut scopes = HashMap::new();
    for source in sources.iter().filter(|source| !source.foreign) {
        scopes.entry(source.block).or_insert_with(|| {
            let mut scripts = sources.iter().filter(|other| {
                other.block == source.block && other.kind == ClientKind::Script && !other.foreign
            });
            match (scripts.next(), scripts.next()) {
                (Some(script), None) => rahti_js::component_script(&script.source)
                    .ok()
                    .map(|script| script.bindings),
                (None, _) if source.own_scope => Some(Vec::new()),
                _ => None,
            }
        });
    }
    scopes
}

/// How a binding or handler is read, and the names it can read: `scope`,
/// `pp`, the rows of the loops it is written in, and a handler's event.
/// `None` inside a `pp-for` written some other way than the two forms whose
/// rows are known.
fn markup_code<'a>(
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

/// Every name a binding or handler reads from a scope the template does not
/// write, in source order: the code of a block with no `<script>` and no
/// scope `html!` gave it, which renders in the scope of whichever block
/// places the template.
///
/// `pp`, loop rows, a handler's event, the window and what `main.js`
/// publishes are the same in every scope, so they are not among them.
/// Neither is code written between a component's tags: it ships to the
/// block that wrote it, or is the component's to read.
pub fn unscoped(sources: &[ClientSource]) -> Vec<Unknown> {
    let published = published(std::env::var(CSS_ENGINE_ENV).ok().as_deref());
    let scopes = scopes(sources);
    let mut found = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        if source.foreign || source.in_children || source.kind == ClientKind::Script {
            continue;
        }
        if let Some(Some(_)) = scopes.get(&source.block) {
            continue;
        }
        let Some((code, place, known)) = markup_code(source, HashSet::new()) else {
            continue;
        };
        for (name, span) in rahti_js::free_names(code, &source.source) {
            if known.contains(name.as_str())
                || published.contains(&name.as_str())
                || rahti_js::is_global(&name)
            {
                continue;
            }
            found.push(Unknown {
                source: index,
                place,
                name,
                span,
                known: Vec::new(),
            });
        }
    }
    found
}

/// Every name the bindings and handlers of fragment-rooted children read
/// from the scope of the component that places them, in source order:
/// `sources` is [`ChildBlock::reads`](crate::parse::ChildBlock).
///
/// As in [`unscoped`], what is the same in every scope is not among them.
pub fn handed(sources: &[ClientSource]) -> Vec<Unknown> {
    let published = published(std::env::var(CSS_ENGINE_ENV).ok().as_deref());
    let mut found = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let Some((code, place, known)) = markup_code(source, HashSet::new()) else {
            continue;
        };
        for (name, span) in rahti_js::free_names(code, &source.source) {
            if known.contains(name.as_str())
                || published.contains(&name.as_str())
                || rahti_js::is_global(&name)
            {
                continue;
            }
            found.push(Unknown {
                source: index,
                place,
                name,
                span,
                known: Vec::new(),
            });
        }
    }
    found
}

/// What a value placed in the template's own block can read there: the
/// names its script declares and the rows of its loops. `own_scope` is
/// [`Parsed::own_scope`](crate::parse::Parsed) and `loops` its `pp-for`s.
///
/// `None` when the block has no scope of its own, so the value reads the
/// block that places this template, and when its names are not certain: a
/// script that does not compile, or a `pp-for` whose rows are not known.
pub fn placing_scope(
    sources: &[ClientSource],
    loops: &[String],
    own_scope: bool,
) -> Option<Vec<String>> {
    if !own_scope {
        return None;
    }
    let mut scripts = sources
        .iter()
        .filter(|source| source.block == 0 && source.kind == ClientKind::Script && !source.foreign);
    let mut names = match (scripts.next(), scripts.next()) {
        (Some(script), None) => rahti_js::component_script(&script.source).ok()?.bindings,
        (None, _) => Vec::new(),
        _ => return None,
    };
    for directive in loops {
        names.extend(loop_names(directive)?.into_iter().map(str::to_string));
    }
    names.sort();
    names.dedup();
    Some(names)
}

/// The names a `pp-for="item in items"` or `pp-for="(item, index) in items"`
/// gives its rows; `None` when the directive is written some other way.
fn loop_names(directive: &str) -> Option<Vec<&str>> {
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
        .all(|name| crate::component::is_valid_js_identifier(name))
        .then_some(names)
}

#[cfg(test)]
#[path = "tests/names.rs"]
mod tests;
