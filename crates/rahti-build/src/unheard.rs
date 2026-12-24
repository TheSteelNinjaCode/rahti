//! Fields that lose what the user typed.
//!
//! `<input value={name} />` shows `name` on every render. With no handler to
//! put an edit into `name`, what the user types stays only until the page
//! next renders, for whatever reason: a list that arrives, a button that goes
//! busy. It compiles, type-checks and works in a quick try, so this reads
//! every template under `src/` and names each such field.
//!
//! The template parser says which fields have no handler in their own
//! template (`rahti_js::template::Unheard`). What it cannot see is left out
//! here: a template a helper builds, whose surroundings are its caller's, and
//! one whose script adds its own listener. A template written in another's
//! `@{…}` is read with what that one hears.

use std::fs;
use std::path::Path;
use std::str::FromStr;

use proc_macro2::{TokenStream, TokenTree};
use rahti_js::template::{ClientKind, Unheard};

use crate::template_scripts::rust_files;

/// The code the note is reported with.
pub const CODE: &str = rahti_js::explain::check::UNHANDLED_FIELD;

/// One field, and where its binding is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The Rust file, from the project root.
    pub file: String,
    /// The line and the column, both from 1.
    pub line: usize,
    pub column: usize,
    /// `input`, `textarea` or `select`.
    pub element: String,
    /// `value` or `checked`.
    pub attribute: String,
    /// What it is bound to.
    pub source: String,
}

impl Field {
    /// What happens to the field, in one sentence.
    pub fn message(&self) -> String {
        let (what, edit) = match (self.attribute.as_str(), self.element.as_str()) {
            ("checked", _) => ("a click", "onchange"),
            (_, "select") => ("the user's choice", "onchange"),
            _ => ("what the user types", "oninput"),
        };
        format!(
            "`<{} {}={{{}}}>` has no `{edit}`, so {what} is undone by the next render, \
             whatever causes it",
            self.element, self.attribute, self.source
        )
    }
}

/// Every such field of the project at `root`, in file order.
pub fn find(root: &Path) -> Vec<Field> {
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    files.sort();
    let tests = root.join("src").join("tests");
    let mut found = Vec::new();
    for path in files.iter().filter(|path| !path.starts_with(&tests)) {
        let Ok(source) = fs::read_to_string(path) else {
            continue;
        };
        if !source.contains("html!") {
            continue;
        }
        let file = path
            .strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string()
            .replace('\\', "/");
        found.extend(in_source(&file, &source));
    }
    found
}

/// The fields of one file, whose text is `source`.
fn in_source(file: &str, source: &str) -> Vec<Field> {
    let Ok(tokens) = TokenStream::from_str(source.trim_start_matches('\u{feff}')) else {
        return Vec::new();
    };
    let mut fields = Vec::new();
    templates(tokens, Around::default(), &mut fields);
    fields.sort_by_key(|field| (field.span.start().line, field.span.start().column));
    fields
        .into_iter()
        .map(|field| Field {
            file: file.to_string(),
            line: field.span.start().line,
            column: field.span.start().column + 1,
            element: field.element,
            attribute: field.attribute,
            source: field
                .source
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        })
        .collect()
}

/// What the templates around one say of it.
#[derive(Clone, Copy, Default)]
struct Around {
    /// One of them has a script or reads props, so this one's bindings are
    /// a component's or a page's, and its surroundings are known.
    client: bool,
    /// One of them may hear an edit made in this one.
    hears: bool,
}

/// Whether a script listens for an edit itself:
/// `field.current.addEventListener("input", …)`.
fn adds_edit_listener(script: &str) -> bool {
    script.split("addEventListener(").skip(1).any(|call| {
        let call = call.trim_start();
        ["input", "change", "beforeinput", "keydown", "keyup", "blur"]
            .iter()
            .any(|event| {
                call.strip_prefix(['"', '\'', '`'])
                    .and_then(|rest| rest.strip_prefix(event))
                    .is_some_and(|rest| rest.starts_with(['"', '\'', '`']))
            })
    })
}

/// Collect the fields of every `html! { … }` in `tokens`, at any depth.
fn templates(tokens: TokenStream, around: Around, out: &mut Vec<Unheard>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        let TokenTree::Group(group) = tree else {
            continue;
        };
        let invoked = at >= 2
            && matches!(&trees[at - 1], TokenTree::Punct(p) if p.as_char() == '!')
            && matches!(&trees[at - 2], TokenTree::Ident(i) if i == "html");
        let mut inside = around;
        if invoked {
            let body = group.stream();
            // A template `html!` refuses is the compiler's to report.
            if let Ok(Ok(parsed)) = std::panic::catch_unwind(|| rahti_js::template::parse(body)) {
                inside.client |= parsed.has_script || parsed.reads_props;
                let listens = parsed.client_code.iter().any(|code| {
                    code.kind == ClientKind::Script && adds_edit_listener(&code.source)
                });
                if inside.client && !inside.hears && !listens {
                    out.extend(parsed.unheard);
                }
                inside.hears |= listens
                    || parsed.client_code.iter().any(|code| {
                        matches!(code.attribute.as_deref(), Some("oninput" | "onchange"))
                            && !matches!(
                                code.element.as_deref(),
                                Some("input" | "textarea" | "select")
                            )
                    });
            }
        }
        templates(group.stream(), inside, out);
    }
}

#[cfg(test)]
#[path = "tests/unheard.rs"]
mod tests;
