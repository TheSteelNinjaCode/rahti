//! Bindings that read a scope their template does not write, followed to
//! the block that renders them.
//!
//! A template with no `<script>` renders in the scope of whichever block
//! places it, and `html!` sees one template at a time:
//!
//! ```ignore
//! let shaped = html! { <p>"tick "{tick}</p> };             // whose `tick`?
//! html! { <Frame>@{shaped}</Frame> … <script>…</script> }  // `Frame`'s
//! ```
//!
//! Fragment-rooted children between a component's tags are the same case
//! written in one place: they read the component that places them, which
//! `html!` cannot see into from the tag.
//!
//! ```ignore
//! <Frame><><i>{tick}</i></></Frame>                        // `Frame`'s
//! ```
//!
//! Which block that is, is known when the page renders. In a build with
//! debug assertions the `Html` such a template makes carries each name it
//! reads with the `file.rs:line` that wrote it, every block that writes the
//! value into markup of its own passes them on, and the block whose scope
//! the markup lands in — one with a `<script>` — answers for them: a name
//! its script does not declare is a `ReferenceError` on the page, and is
//! reported as a development diagnostic. Names still carried when the page
//! becomes a response were placed by no block with a script at all, and are
//! reported the same way. A release build keeps none of
//! this: [`Carried`] and [`Seen`] hold nothing there and every function
//! here is empty.

use crate::Render;

#[cfg(test)]
#[path = "tests/unscoped.rs"]
mod tests;

/// One name a script-less template reads, and where it is written.
#[doc(hidden)]
#[derive(Debug)]
pub struct Binding {
    pub name: &'static str,
    pub file: &'static str,
    pub line: u32,
    /// Written in fragment-rooted children between a component's tags,
    /// which read the component that places them; `false` for a template
    /// built on its own.
    pub children: bool,
}

/// A block with a scope of its own, which answers for what it places.
#[doc(hidden)]
#[derive(Debug)]
pub struct Placer {
    /// The block's `pp-component` name, when it has one.
    pub block: Option<&'static str>,
    pub file: &'static str,
    pub line: u32,
    /// What a binding rendered in the block can read: the names its script
    /// declares and the rows of its loops.
    pub names: &'static [&'static str],
}

/// The bindings an `Html` value carries until a block with a scope places
/// it. Not part of the value: two values with the same markup are equal.
#[doc(hidden)]
#[derive(Clone, Default)]
pub struct Carried {
    #[cfg(debug_assertions)]
    bindings: Vec<&'static Binding>,
}

impl Carried {
    #[inline(always)]
    pub(crate) const fn none() -> Self {
        Carried {
            #[cfg(debug_assertions)]
            bindings: Vec::new(),
        }
    }

    /// Take on what `other` carries.
    #[inline(always)]
    pub(crate) fn join(&mut self, other: &Carried) {
        #[cfg(debug_assertions)]
        add(&mut self.bindings, &other.bindings);
        #[cfg(not(debug_assertions))]
        let _ = other;
    }
}

#[cfg(debug_assertions)]
fn add(into: &mut Vec<&'static Binding>, bindings: &[&'static Binding]) {
    for binding in bindings {
        if !into.iter().any(|known| std::ptr::eq(*known, *binding)) {
            into.push(binding);
        }
    }
}

/// What the values a block has written carry between them.
#[doc(hidden)]
pub struct Seen {
    #[cfg(debug_assertions)]
    bindings: Vec<&'static Binding>,
}

impl Seen {
    #[inline(always)]
    pub const fn new() -> Self {
        Seen {
            #[cfg(debug_assertions)]
            bindings: Vec::new(),
        }
    }
}

impl Default for Seen {
    fn default() -> Self {
        Self::new()
    }
}

/// A value on its way into a block's markup: what it carries is noted in
/// `seen`, and the value goes on to be written.
#[doc(hidden)]
#[inline(always)]
pub fn see<'a, T: Render + ?Sized>(value: &'a T, seen: &mut Seen) -> &'a T {
    #[cfg(debug_assertions)]
    if let Some(carried) = value.carried() {
        add(&mut seen.bindings, &carried.bindings);
    }
    #[cfg(not(debug_assertions))]
    let _ = seen;
    value
}

/// The markup of a block with no scope of its own: what the values written
/// into it carry goes on with it, to the block that places it.
#[doc(hidden)]
#[inline(always)]
pub fn carry(html: crate::Html, seen: Seen) -> crate::Html {
    #[cfg(debug_assertions)]
    let html = html.carrying(Carried {
        bindings: seen.bindings,
    });
    #[cfg(not(debug_assertions))]
    let _ = seen;
    html
}

/// The markup of a script-less template that reads `bindings` itself.
#[doc(hidden)]
#[inline(always)]
pub fn bind(html: crate::Html, bindings: &'static [Binding]) -> crate::Html {
    #[cfg(debug_assertions)]
    let html = {
        html.carrying(Carried {
            bindings: bindings.iter().collect(),
        })
    };
    #[cfg(not(debug_assertions))]
    let _ = bindings;
    html
}

/// The values a block with a scope wrote into its markup land in that
/// scope: each name one of them reads and the block does not declare is
/// reported.
#[doc(hidden)]
#[inline(always)]
pub fn settle(seen: Seen, placer: &'static Placer) {
    #[cfg(debug_assertions)]
    if !seen.bindings.is_empty() {
        note_handed(&seen.bindings, placer);
    }
    #[cfg(debug_assertions)]
    for binding in seen.bindings {
        if !placer.names.contains(&binding.name) {
            crate::dev::record_unscoped(binding, Some(placer));
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = (seen, placer);
}

/// A page whose markup still carries bindings when it becomes a response:
/// every block between them and the page's root is script-less, so none
/// declares what they read. Each is reported.
#[inline(always)]
pub(crate) fn unplaced(carried: &Carried) {
    #[cfg(debug_assertions)]
    for binding in &carried.bindings {
        crate::dev::record_unscoped(binding, None);
    }
    #[cfg(not(debug_assertions))]
    let _ = carried;
}

/// A binding one block wrote and another block placed: it runs in the
/// placing block's scope, so the runtime names that block when it fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Handed {
    /// The placing block's `pp-component` name.
    pub(crate) block: &'static str,
    pub(crate) file: &'static str,
    pub(crate) line: u32,
}

/// Every binding a block placed since this process started, once each.
#[cfg(debug_assertions)]
static HANDED: std::sync::Mutex<Vec<Handed>> = std::sync::Mutex::new(Vec::new());

/// The most handed bindings a process keeps.
#[cfg(debug_assertions)]
const MAX_HANDED: usize = 4096;

#[cfg(debug_assertions)]
fn note_handed(bindings: &[&'static Binding], placer: &'static Placer) {
    let Some(block) = placer.block else {
        return;
    };
    let Ok(mut handed) = HANDED.lock() else {
        return;
    };
    for binding in bindings {
        let one = Handed {
            block,
            file: binding.file,
            line: binding.line,
        };
        if handed.len() < MAX_HANDED && !handed.contains(&one) {
            handed.push(one);
        }
    }
}

/// Every binding a block placed that another wrote, in this process.
pub(crate) fn handed() -> Vec<Handed> {
    #[cfg(debug_assertions)]
    let handed = HANDED
        .lock()
        .map(|handed| handed.clone())
        .unwrap_or_default();
    #[cfg(not(debug_assertions))]
    let handed = Vec::new();
    handed
}

/// What a report says: the name, the place that wrote it, the block that
/// renders it, and the forms that give the name a scope.
#[cfg(debug_assertions)]
pub(crate) fn message(binding: &Binding, placer: Option<&Placer>) -> String {
    let Binding {
        name,
        file,
        line,
        children,
    } = binding;
    let block = match placer {
        Some(Placer {
            block: Some(block),
            file,
            line,
            ..
        }) => format!("`{block}`, written at {file}:{line}"),
        Some(Placer { file, line, .. }) => format!("the block written at {file}:{line}"),
        None => "no block: every block that places it, up to the page's root, has no \
                 `<script>`"
            .to_string(),
    };
    let why = if *children {
        format!(
            "Fragment-rooted (`<>…</>`) children between a component's tags read the scope \
             of the component that places them, not the block that writes them. That \
             component's `<script>` declares no `{name}`, so the binding throws a \
             ReferenceError on the page.\n  Root the children in an element, \
             `<Card><p>{{{name}}}</p></Card>`, which reads the writer's state; or pass the \
             value as a prop, `<Card {name}={{{name}}} />`, and read `pp.props.{name}` in \
             the component."
        )
    } else {
        let placed = match placer {
            Some(_) => format!(
                "placed in a block whose `<script>` declares no `{name}`, so the binding \
                 throws a ReferenceError on the page"
            ),
            None => format!(
                "placed by no block with a `<script>`, so nothing declares `{name}` and \
                 the binding reads `undefined` or throws on the page"
            ),
        };
        format!(
            "A template with no `<script>` reads the scope of whichever block places it. \
             This one was built on its own — bound to a `let`, or returned by a function — \
             and {placed}.\n  Write the markup where its scope is \
             written. For a component, between its tags, `<Card><p>{{{name}}}</p></Card>`, \
             which reads the writer's state; or pass the value as a prop, \
             `<Card {name}={{{name}}} />`, and read `pp.props.{name}` in the component."
        )
    };
    format!(
        "rahti[RAHTI_UNSCOPED_BINDING]: `{name}`, read at {file}:{line}, is not declared by \
         the block that renders it: {block}.\n  {why}\n  run: cargo rahti explain \
         RAHTI_UNSCOPED_BINDING"
    )
}
