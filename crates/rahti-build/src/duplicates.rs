//! Client code written in more than one place: a script function, or a
//! block of markup with its handlers.
//!
//! An application's client code is written once: markup with its handlers in
//! a `#[component]`, a function that renders nothing in a module under the
//! public directory. A function pasted from one page's `<script>` into
//! another's compiles, type-checks and passes its tests, so nothing else
//! says it happened. This reads every template script under `src/`, compares
//! the functions they declare, and names the ones that are the same.
//!
//! Two functions are the same when their parameters and bodies match once
//! comments and spacing are set aside; their names may differ. A short
//! function is expected to recur — every page that closes a panel has a
//! `close` that calls `setOpen(false)` — so what counts is:
//!
//! - a body of [`LONG`] characters or more, without comments or whitespace,
//!   written in two scripts;
//! - a shorter body of two statements or more, written in three.
//!
//! A body that only passes values on, each statement one call with names and
//! literals for arguments (`setSelected(next); announce(next);`), is wiring
//! between a block's own state and functions. It is never long, whatever its
//! length: two components arrive at it independently, and it has nothing to
//! move. Written in three scripts with two statements, it counts as any
//! short body does.
//!
//! Markup is compared the same way. An element counts once it holds a
//! handler and [`BLOCK`] client expressions in all, its own and those of the
//! elements inside it: a lone "Close" button is expected to recur, an input
//! with its value, its handler and the button that submits it is a component
//! nobody wrote. Two blocks are the same when their tokens are, whatever
//! their spacing, and the outermost repeated element is the one named. A
//! component tag is not a copy of anything: using one twice is the point.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use crate::markup::find_templates;
use crate::template_scripts::{body_of, literals, rust_files};

/// The code a duplicate is reported with.
pub const CODE: &str = rahti_js::explain::check::DUPLICATE_CLIENT_CODE;

/// A body this long, without comments or whitespace, is a duplicate the
/// second time it is written.
pub const LONG: usize = 32;

/// The client expressions, one of them a handler, that make an element a
/// block worth writing once.
pub const BLOCK: usize = 3;

/// One place a function is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    /// The Rust file, from the project root.
    pub file: String,
    /// Where the declaration starts: the line from 1, the column from 1.
    pub line: usize,
    pub column: usize,
    /// What the function is called there.
    pub name: String,
}

/// One function or block of markup and every place it is written, in file
/// order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duplicate {
    pub copies: Vec<Copy>,
    /// For markup, how many handlers the block holds; `None` for a function.
    pub handlers: Option<usize>,
}

impl Duplicate {
    /// `pageOf`, or `pageOf` / `slicePage` when the copies are named apart.
    pub fn names(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for copy in &self.copies {
            if !names.contains(&copy.name.as_str()) {
                names.push(&copy.name);
            }
        }
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(" / ")
    }

    /// One sentence naming every copy.
    pub fn message(&self) -> String {
        let places: Vec<String> = self
            .copies
            .iter()
            .map(|copy| format!("{}:{}", copy.file, copy.line))
            .collect();
        if let Some(handlers) = self.handlers {
            return format!(
                "the {} block and its {handlers} handler{} are written the same in {} places: {}",
                self.names(),
                if handlers == 1 { "" } else { "s" },
                self.copies.len(),
                places.join(", ")
            );
        }
        format!(
            "the function {} is written the same in {} scripts: {}",
            self.names(),
            self.copies.len(),
            places.join(", ")
        )
    }
}

/// How many template scripts were read, and the functions and blocks of
/// markup written in more than one place.
pub fn find(root: &Path) -> (usize, Vec<Duplicate>) {
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    files.sort();
    let mut scripts = 0;
    // By shape: the copies, and what decides whether they count.
    let mut seen: BTreeMap<String, (bool, usize, Vec<Copy>)> = BTreeMap::new();
    let mut markup: Vec<(String, Vec<Element>)> = Vec::new();
    for path in files {
        let Ok(source) = fs::read_to_string(&path) else {
            continue;
        };
        if !source.contains("html!") {
            continue;
        }
        let Ok(tokens) = TokenStream::from_str(source.trim_start_matches('\u{feff}')) else {
            continue;
        };
        let file = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let mut templates = Vec::new();
        find_templates(tokens.clone(), &mut templates);
        for template in templates {
            let trees: Vec<TokenTree> = template.into_iter().collect();
            let mut roots = Vec::new();
            elements(&trees, &mut 0, &mut roots);
            markup.push((file.clone(), roots));
        }
        let mut found = Vec::new();
        literals(tokens, &mut found);
        for literal in found {
            let Some(body) = body_of(&literal.text) else {
                continue;
            };
            scripts += 1;
            // What the literal writes before the body: `r##"`.
            let opening = literal.text.find('"').map_or(0, |quote| quote + 1);
            let script = without_server_values(&body);
            for function in rahti_js::declared_functions(&script) {
                let before = &script[..function.offset];
                let row = before.matches('\n').count();
                let column = before.rsplit('\n').next().unwrap_or("").chars().count();
                let entry = seen.entry(function.shape).or_insert((
                    function.size >= LONG && !function.relay,
                    function.statements,
                    Vec::new(),
                ));
                entry.2.push(Copy {
                    file: file.clone(),
                    line: literal.line + row,
                    column: if row == 0 {
                        literal.column + opening + column + 1
                    } else {
                        column + 1
                    },
                    name: function.name,
                });
            }
        }
    }
    let mut duplicates: Vec<Duplicate> = seen
        .into_values()
        .filter(|(long, statements, copies)| {
            (*long && copies.len() >= 2) || (*statements >= 2 && copies.len() >= 3)
        })
        .map(|(_, _, copies)| Duplicate {
            copies,
            handlers: None,
        })
        .collect();
    duplicates.extend(repeated_blocks(&markup));
    duplicates.sort_by(|a, b| {
        let key = |d: &Duplicate| (d.copies[0].file.clone(), d.copies[0].line);
        key(a).cmp(&key(b))
    });
    (scripts, duplicates)
}

/// One element of a template, with what the elements inside it add up to.
#[derive(Debug)]
struct Element {
    /// The name as written: `div`, `Card`, or nothing for `<>`.
    tag: String,
    /// Its tokens, open tag to close tag, a space between each.
    shape: String,
    /// Where its `<` is: the line from 1, the column from 1.
    line: usize,
    column: usize,
    /// Native handlers, `on…={…}`, on it and inside it.
    handlers: usize,
    /// Client `{…}` expressions on it and inside it, handlers included.
    client: usize,
    children: Vec<Element>,
}

impl Element {
    /// Whether a second copy of this element is a duplicate.
    fn is_block(&self) -> bool {
        let native = self
            .tag
            .chars()
            .next()
            .is_some_and(|first| first.is_ascii_lowercase());
        native && self.handlers >= 1 && self.client >= BLOCK
    }
}

fn is_punct(tree: Option<&TokenTree>, wanted: char) -> bool {
    matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == wanted)
}

/// A client `{…}`: a brace group no `@` leads.
fn is_client(trees: &[TokenTree], at: usize) -> bool {
    matches!(&trees[at], TokenTree::Group(group) if group.delimiter() == Delimiter::Brace)
        && !(at > 0 && is_punct(trees.get(at - 1), '@'))
}

/// The elements written from `at` up to the close tag of the element around
/// them, which is consumed. Returns the client expressions written directly
/// among them, as text.
fn elements(trees: &[TokenTree], at: &mut usize, out: &mut Vec<Element>) -> usize {
    let mut client = 0;
    while *at < trees.len() {
        if !is_punct(trees.get(*at), '<') {
            if is_client(trees, *at) {
                client += 1;
            }
            *at += 1;
            continue;
        }
        let start = *at;
        *at += 1;
        if is_punct(trees.get(*at), '/') {
            // `</name>`, or `</>`: the element around these is closed.
            while *at < trees.len() && !is_punct(trees.get(*at), '>') {
                *at += 1;
            }
            *at += 1;
            return client;
        }
        // `div`, or `my-element`: a name, and each `-name` after it.
        let mut tag = String::new();
        if let Some(TokenTree::Ident(ident)) = trees.get(*at) {
            tag.push_str(&ident.to_string());
            *at += 1;
            while is_punct(trees.get(*at), '-')
                && let Some(TokenTree::Ident(part)) = trees.get(*at + 1)
            {
                tag.push('-');
                tag.push_str(&part.to_string());
                *at += 2;
            }
        }
        let mut element = Element {
            tag,
            shape: String::new(),
            line: trees[start].span().start().line,
            column: trees[start].span().start().column + 1,
            handlers: 0,
            client: 0,
            children: Vec::new(),
        };
        // Its attributes, up to `>` or `/>`.
        let mut closed = false;
        while *at < trees.len() && !is_punct(trees.get(*at), '>') {
            if is_punct(trees.get(*at), '/') && is_punct(trees.get(*at + 1), '>') {
                closed = true;
                *at += 1;
                break;
            }
            if is_client(trees, *at) {
                element.client += 1;
                let named = *at >= 2 && is_punct(trees.get(*at - 1), '=');
                let hyphenated = *at >= 3 && is_punct(trees.get(*at - 3), '-');
                if named
                    && !hyphenated
                    && matches!(&trees[*at - 2], TokenTree::Ident(name)
                        if rahti_js::template::is_native_event_name(&name.to_string()))
                {
                    element.handlers += 1;
                }
            }
            *at += 1;
        }
        *at += 1;
        if !closed && !rahti_js::template::VOID.contains(&element.tag.as_str()) {
            element.client += elements(trees, at, &mut element.children);
            for child in &element.children {
                element.handlers += child.handlers;
                element.client += child.client;
            }
        }
        let end = (*at).min(trees.len());
        element.shape = trees[start..end]
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        out.push(element);
    }
    client
}

/// The blocks written in more than one place, outermost first: a repeated
/// block's own elements are part of it and are not named again.
fn repeated_blocks(markup: &[(String, Vec<Element>)]) -> Vec<Duplicate> {
    // Every place each block is written, and how many handlers it holds.
    let mut places: BTreeMap<&str, (usize, Vec<Copy>)> = BTreeMap::new();
    fn count<'a>(
        file: &str,
        element: &'a Element,
        places: &mut BTreeMap<&'a str, (usize, Vec<Copy>)>,
    ) {
        if element.is_block() {
            let entry = places
                .entry(&element.shape)
                .or_insert((element.handlers, Vec::new()));
            entry.1.push(Copy {
                file: file.to_string(),
                line: element.line,
                column: element.column,
                name: format!("<{}>", element.tag),
            });
        }
        for child in &element.children {
            count(file, child, places);
        }
    }
    for (file, roots) in markup {
        for root in roots {
            count(file, root, &mut places);
        }
    }

    let mut named: Vec<&str> = Vec::new();
    fn name<'a>(
        element: &'a Element,
        places: &BTreeMap<&'a str, (usize, Vec<Copy>)>,
        named: &mut Vec<&'a str>,
    ) {
        let repeated = element.is_block()
            && places
                .get(element.shape.as_str())
                .is_some_and(|(_, copies)| copies.len() >= 2);
        if repeated {
            if !named.contains(&element.shape.as_str()) {
                named.push(&element.shape);
            }
            return;
        }
        for child in &element.children {
            name(child, places, named);
        }
    }
    for (_, roots) in markup {
        for root in roots {
            name(root, &places, &mut named);
        }
    }
    named
        .into_iter()
        .filter_map(|shape| places.get(shape))
        .map(|(handlers, copies)| Duplicate {
            copies: copies.clone(),
            handlers: Some(*handlers),
        })
        .collect()
}

/// The body with each `@{…}` server value replaced by a name of the same
/// length, so the text is JavaScript and every position in it stays where it
/// was. `@@{` is a literal `@{` and is left alone.
fn without_server_values(body: &str) -> String {
    let characters: Vec<char> = body.chars().collect();
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    while at < characters.len() {
        if characters[at..].starts_with(&['@', '@', '{']) {
            out.push_str("@@{");
            at += 3;
        } else if characters[at..].starts_with(&['@', '{']) {
            let mut depth = 1;
            let mut end = at + 2;
            while end < characters.len() && depth > 0 {
                match characters[end] {
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                end += 1;
            }
            // A newline inside the value stays one, so lines still count.
            for character in &characters[at..end] {
                out.push(if *character == '\n' { '\n' } else { '_' });
            }
            // A name cannot run across lines; the first one is enough.
            at = end;
        } else {
            out.push(characters[at]);
            at += 1;
        }
    }
    out
}

#[cfg(test)]
#[path = "tests/duplicates.rs"]
mod tests;
