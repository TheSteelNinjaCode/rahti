//! Module preloads: the entry script's imports, named in the document head.
//!
//! A page loads `public/js/main.js` as a module, and that file imports the
//! runtime bundle, the client registry and whatever else the application
//! added. The browser learns of those imports only once `main.js` has
//! arrived, so they start one round trip late. A `<link rel="modulepreload">`
//! per import lets it fetch them alongside the entry instead.
//!
//! [`install`] is called once, as the generated `router()` installs the
//! application's assets: it reads the entry from the public directory and
//! holds the links. The root layout writes them into every document that
//! loads the entry.
//!
//! A document may load the entry by its plain path or by its versioned one
//! (see `assets`). An import the entry writes relative to itself follows the
//! entry, so it is preloaded under the same version; one written from the URL
//! root is preloaded where it is.

use std::path::Path;
use std::sync::OnceLock;

use crate::document::contains;

#[cfg(test)]
#[path = "tests/preload.rs"]
mod tests;

/// The URL a document loads the application entry by.
const ENTRY_URL: &str = "/js/main.js";

/// The entry, inside the public directory.
const ENTRY_FILE: &str = "js/main.js";

/// The module the entry imports for the application's own modules, as the
/// URL it loads and as the file inside the public directory. Its imports
/// are the application's shared helpers, and are preloaded with the entry's.
const APPLICATION_URL: &str = "/js/app.js";
const APPLICATION_FILE: &str = "js/app.js";

/// What marks a document that already names its own preloads.
const AUTHORED: &str = "rel=\"modulepreload\"";

/// An entry importing more than this is preloading its whole application,
/// and the hints stop being worth their bytes in every document.
const MAX_LINKS: usize = 16;

/// The links for both ways a document can load the entry.
struct Links {
    /// For a document that loads `/js/main.js`.
    plain: String,
    /// The versioned entry URL, and the links for a document that loads it.
    versioned: Option<(String, String)>,
}

/// Built once, from the generated router, and read on every root document.
static LINKS: OnceLock<Links> = OnceLock::new();

/// Read the application entry and hold a preload link for each module it
/// statically imports from this origin.
///
/// `prefix` is the versioned URL prefix, when the application serves
/// versioned assets. An application without the entry, or whose entry imports
/// nothing, installs nothing and its documents are written as before.
pub(crate) fn install(public_dir: &Path, prefix: Option<&str>) {
    let Ok(source) = std::fs::read_to_string(public_dir.join(ENTRY_FILE)) else {
        return;
    };
    let mut imports = static_imports(&source);
    // One level further for the application's module: what it imports is
    // what the entry would have imported itself.
    if imports.iter().any(|import| import.path == APPLICATION_URL)
        && let Ok(application) = std::fs::read_to_string(public_dir.join(APPLICATION_FILE))
    {
        join(&mut imports, static_imports(&application));
    }
    if imports.is_empty() {
        return;
    }
    // A second call is the same router being built twice; the first one
    // standing is correct.
    let _ = LINKS.set(Links {
        plain: links(&imports, None),
        versioned: prefix.map(|prefix| {
            (
                format!("{prefix}{ENTRY_URL}"),
                links(&imports, Some(prefix)),
            )
        }),
    });
}

/// Add `more` to `imports`, without repeats and within the link budget.
fn join(imports: &mut Vec<Import>, more: Vec<Import>) {
    for import in more {
        if imports.len() < MAX_LINKS && !imports.iter().any(|seen| seen.path == import.path) {
            imports.push(import);
        }
    }
}

/// The links to write into `html`, if it is a document they belong in.
pub(crate) fn links_for(html: &str) -> Option<&'static str> {
    let links = LINKS.get()?;
    if !wanted(html) {
        return None;
    }
    match &links.versioned {
        Some((entry, versioned)) if contains(html, entry) => Some(versioned),
        _ => Some(&links.plain),
    }
}

/// A document gets the links when it loads the entry and has not written
/// preloads of its own.
fn wanted(html: &str) -> bool {
    contains(html, ENTRY_URL) && !contains(html, AUTHORED)
}

/// One import of the entry, as the URL path it loads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Import {
    /// From the URL root.
    path: String,
    /// Written relative to the entry, so it follows a versioned entry.
    relative: bool,
}

fn links(imports: &[Import], prefix: Option<&str>) -> String {
    let mut out = String::new();
    for import in imports {
        out.push_str("<link rel=\"modulepreload\" href=\"");
        if import.relative
            && let Some(prefix) = prefix
        {
            crate::html::escape_attr_into(prefix, &mut out);
        }
        crate::html::escape_attr_into(&import.path, &mut out);
        out.push_str("\" />");
    }
    out
}

/// A specifier as a path from the URL root: itself when it is one, and
/// resolved against the entry's directory when it starts with `./` or `../`.
///
/// `None` for a bare or cross-origin specifier, and for a relative one that
/// climbs above the root.
fn resolve(specifier: &str) -> Option<Import> {
    if specifier.starts_with('/') {
        return (!specifier.starts_with("//")).then(|| Import {
            path: specifier.to_string(),
            relative: false,
        });
    }
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return None;
    }

    let directory = &ENTRY_URL[..ENTRY_URL.rfind('/')?];
    let mut segments: Vec<&str> = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    for part in specifier.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                segments.pop()?;
            }
            part => segments.push(part),
        }
    }
    Some(Import {
        path: format!("/{}", segments.join("/")),
        relative: true,
    })
}

/// A module's static `import` declarations that load from this origin, in
/// source order and without repeats.
///
/// A dynamic `import(…)` is left out — it is fetched when the code reaches
/// it, which may be never — and so are bare and cross-origin specifiers,
/// which this module cannot resolve to a URL the page may load.
fn static_imports(source: &str) -> Vec<Import> {
    let code = without_comments(source);
    let mut found: Vec<Import> = Vec::new();
    let mut rest = code.as_str();
    let mut statement_start = true;

    while !rest.is_empty() {
        if statement_start && let Some(after) = rest.strip_prefix("import") {
            let declaration = after.trim_start();
            let keyword_ends =
                after.len() != declaration.len() || declaration.starts_with(['"', '\'', '{', '*']);
            if keyword_ends
                && !declaration.starts_with(['(', '.'])
                && let Some(import) = first_string(declaration).and_then(resolve)
                && !found.iter().any(|seen| seen.path == import.path)
                && found.len() < MAX_LINKS
            {
                found.push(import);
            }
        }

        let mut chars = rest.chars();
        let Some(c) = chars.next() else { break };
        match c {
            // A string is skipped whole, so an `import` inside one is text.
            '"' | '\'' | '`' => {
                rest = after_string(chars.as_str(), c);
                statement_start = false;
            }
            ';' | '}' | '\n' => {
                rest = chars.as_str();
                statement_start = true;
            }
            c if c.is_whitespace() => rest = chars.as_str(),
            _ => {
                rest = chars.as_str();
                statement_start = false;
            }
        }
    }
    found
}

/// The first string literal of an import declaration, which is its specifier:
/// the bindings before `from` are names, not strings.
fn first_string(declaration: &str) -> Option<&str> {
    let end = declaration.find(';').unwrap_or(declaration.len());
    let declaration = &declaration[..end];
    let open = declaration.find(['"', '\''])?;
    let quote = declaration[open..].chars().next()?;
    let body = &declaration[open + 1..];
    body.find(quote).map(|close| &body[..close])
}

/// What follows the string whose opening `quote` was just read.
fn after_string(mut rest: &str, quote: char) -> &str {
    loop {
        let Some(at) = rest.find([quote, '\\']) else {
            return "";
        };
        let mut tail = rest[at..].chars();
        if tail.next() == Some(quote) {
            return tail.as_str();
        }
        // An escape: skip the character it covers.
        tail.next();
        rest = tail.as_str();
    }
}

/// `source` with its comments blanked, strings left as written.
fn without_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(at) = rest.find(['"', '\'', '`', '/']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(comment) = tail.strip_prefix("//") {
            let end = comment.find('\n').unwrap_or(comment.len());
            rest = &comment[end..];
        } else if let Some(comment) = tail.strip_prefix("/*") {
            rest = comment.find("*/").map_or("", |end| &comment[end + 2..]);
            out.push(' ');
        } else if let Some(after) = tail.strip_prefix('/') {
            out.push('/');
            rest = after;
        } else {
            let quote = tail.chars().next().unwrap_or('"');
            let after = after_string(&tail[1..], quote);
            out.push_str(&tail[..tail.len() - after.len()]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}
