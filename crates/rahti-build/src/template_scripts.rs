//! A template's `<script>` as a file a type checker can read.
//!
//! A component script is JavaScript inside a Rust string literal, which no
//! checker opens. This writes each one out as the function the browser
//! runtime runs it as — `(pp, server) => …` — with the script's text exactly
//! as written inside it, so a checker reads the same code the page runs:
//!
//! ```text
//! // @ts-check
//! /** @param {PulsePoint.ComponentRuntime<…>} pp @param {any[]} __s */ export function __script(pp, __s) {
//!     const [rows, setRows] = pp.state((__s[0]));
//!     …
//! }
//! ```
//!
//! `pp` is typed with the contracts of the file the script is written in
//! (see `client_types`), so `pp.rpc("name", …)` is checked against that
//! file's `#[rpc]`s and the result carries its response type wherever the
//! script takes it. Each `@{…}` server value becomes `(__s[i])`, typed where
//! the Rust around the template says plainly what it is (see
//! `server_values`) and `any` where it does not.
//!
//! The block's markup follows the script inside the same function, one line
//! for each `{binding}`, handler and `pp-for` collection (see `markup`), so
//! it is checked against what the script declares.
//!
//! A component that declares its props — a JSDoc `@typedef` named `Props` in
//! its script — has `pp.props` typed with it, and every `{…}` prop a tag of
//! that component is given, anywhere in the project, is checked against it.
//!
//! The text keeps its lines: line *n* of a script is line *n* of the file
//! written for it, and a `@{…}` that spans lines leaves the same number of
//! line breaks behind. Only columns move, and [`Script::source_position`]
//! moves them back, so an error is reported on the `.rs` line and column the
//! author wrote.

use crate::server_values::Context;
use crate::shapes::{Scope, Sources};
use proc_macro2::{TokenStream, TokenTree};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Where the files are written, one per script.
pub const DIR: &str = ".rahti/check";

/// A server value the check could not type: where its `@{…}` is written in
/// the Rust file — line and column, both from 1 — and why it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenValue {
    pub line: usize,
    pub column: usize,
    /// What is written between `@{` and `}`.
    pub expression: String,
    pub why: crate::server_values::Open,
}

/// One `<script>` of one template.
#[derive(Debug)]
pub struct Script {
    /// The Rust file it is written in, from the project root.
    pub file: String,
    /// The file written for it, from the project root.
    pub generated: String,
    /// What that file holds.
    pub text: String,
    /// How many of its `@{…}` server values have a type, and the ones that
    /// are `any` because the source does not say plainly what they are.
    pub typed_values: usize,
    pub open_values: Vec<OpenValue>,
    /// How many bindings and handlers of the block's markup were written
    /// after it.
    pub markup: usize,
    /// How many of those are props checked against the `Props` a component
    /// declares, and whether this script declares its own.
    pub checked_props: usize,
    pub declares_props: bool,
    /// The lines written above the script's own first line.
    lines_above: usize,
    /// For each line written for the markup: that line, from 1, and where
    /// the binding is in `file` — its line from 1 and its column from 0.
    markup_lines: Vec<(usize, usize, usize)>,
    /// The line the script's text starts on in `file`, counted from 1.
    line: usize,
    /// The column of the string literal's own first character, from 0.
    column: usize,
    /// For each line of the script, where the columns of the written file
    /// stop matching the source: `(written column, source column − written
    /// column)`, both from 0, in order.
    shifts: Vec<Vec<(usize, isize)>>,
}

impl Script {
    /// Where a position in the written file is in the Rust file: line and
    /// column, both from 1, as a checker reports them.
    pub fn source_position(&self, line: u64, column: u64) -> (u64, u64) {
        let start = (self.line as u64, self.column as u64 + 1);
        // A binding is one line: an error anywhere in it is at the binding.
        if let Some((_, source_line, source_column)) = self
            .markup_lines
            .iter()
            .find(|(written, _, _)| *written as u64 == line)
        {
            return (*source_line as u64, *source_column as u64 + 1);
        }
        let Some(row) = (line as usize).checked_sub(1 + self.lines_above) else {
            return start;
        };
        let Some(shifts) = self.shifts.get(row) else {
            return start;
        };
        let written = column.saturating_sub(1) as usize;
        let Some((_, shift)) = shifts.iter().rev().find(|(from, _)| *from <= written) else {
            // Before the script's first character: the function's own header.
            return start;
        };
        let source = (written as isize + shift).max(0) as u64;
        ((self.line + row) as u64, source + 1)
    }
}

/// Every template script under `src/`, written to [`DIR`]. Files a previous
/// run wrote and this one did not are removed.
///
/// A file whose text has not changed is left alone, modification time
/// included: an editor's language service watching the directory, and a
/// compiler keeping incremental state, both read a rewrite as a change.
pub fn write(root: &Path) -> Vec<Script> {
    let scripts = collect(root);
    let dir = root.join(DIR);
    let globals = (!scripts.is_empty()).then(|| globals_file(root, &scripts));

    let mut wanted: Vec<(PathBuf, &str)> = scripts
        .iter()
        .map(|script| (root.join(&script.generated), script.text.as_str()))
        .collect();
    if let Some(globals) = &globals {
        wanted.push((root.join(GLOBALS), globals.as_str()));
    }

    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "js")
                && !wanted.iter().any(|(kept, _)| same_file(kept, &path))
            {
                let _ = fs::remove_file(path);
            }
        }
    }
    if wanted.is_empty() {
        return scripts;
    }
    let _ = fs::create_dir_all(&dir);
    for (path, text) in &wanted {
        if fs::read_to_string(path).is_ok_and(|existing| existing == *text) {
            continue;
        }
        let _ = fs::write(path, text);
    }
    scripts
}

/// Whether two paths in the check directory name one file: the directory
/// listing and the generated name may spell the separators differently.
fn same_file(a: &Path, b: &Path) -> bool {
    a.file_name() == b.file_name()
}

/// The names the project's own scripts publish on the window, declared for
/// the checker.
pub const GLOBALS: &str = ".rahti/check/_globals.js";

/// A script file — not a module — whose `var`s are the window's: one for
/// each name a template's script or a `public/js` module publishes with
/// `window.name = …` or `globalThis.name = …`.
///
/// A page reads such a name from any block (`window.toast.add(…)`), and a
/// checker that has only the DOM's own declarations would call every one of
/// those reads a mistake. Each is declared without a type: what a published
/// value is cannot be read across scripts, so the name is known and its
/// members are open. A name one of the project's `.d.ts` files mentions is
/// left to that file, which says what it is.
///
/// The file carries no `// @ts-check`, so it declares and is never itself
/// reported on: a name the browser already has keeps the browser's type.
fn globals_file(root: &Path, scripts: &[Script]) -> String {
    let public = root.join(crate::script_check::public_dir(root));
    let mut modules = Vec::new();
    let mut declarations = String::new();
    public_files(&public, &mut modules);
    let mut published = BTreeSet::new();
    for script in scripts {
        published_names(&script.text, &mut published);
    }
    for path in &modules {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("ts") => declarations.push_str(&text),
            // A bundle is not the project's own code, and reading megabytes
            // of it for an assignment is not worth the time.
            _ if text.len() < 200_000 => published_names(&text, &mut published),
            _ => {}
        }
    }
    if let Ok(contracts) = fs::read_to_string(root.join(crate::script_check::CONTRACTS_PATH)) {
        declarations.push_str(&contracts);
    }
    let mut out = String::from(
        "// Generated by the script check: the names this project's scripts publish on\n\
         // the window. Do not edit; declare a global's type in a .d.ts under public/js.\n",
    );
    for name in published {
        if !mentions(&declarations, &name) {
            out.push_str(&format!("/** @type {{any}} */ var {name};\n"));
        }
    }
    out
}

/// The `.js`, `.mjs` and `.d.ts` files under the public directory.
fn public_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            public_files(&path, out);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| matches!(extension, "js" | "mjs" | "ts"))
        {
            out.push(path);
        }
    }
}

/// Whether `text` uses `name` as a whole word.
fn mentions(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    text.match_indices(name).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(word)
            && !text[at + name.len()..].starts_with(word)
    })
}

/// Every `name` in `window.name = …`, `globalThis.name ??= …` and the like.
fn published_names(text: &str, out: &mut BTreeSet<String>) {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$';
    for owner in ["window.", "globalThis."] {
        for (at, _) in text.match_indices(owner) {
            // `app.window.x` and `mywindow.x` are other things.
            if text[..at]
                .chars()
                .next_back()
                .is_some_and(|c| word(c) || c == '.')
            {
                continue;
            }
            let rest = &text[at + owner.len()..];
            let name: String = rest.chars().take_while(|c| word(*c)).collect();
            if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            let after = rest[name.len()..].trim_start();
            let assigned = ["??=", "||=", "&&="]
                .iter()
                .any(|operator| after.starts_with(operator))
                || (after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>"));
            if assigned {
                out.insert(name);
            }
        }
    }
}

/// Every template script under `src/`, in file order.
pub fn collect(root: &Path) -> Vec<Script> {
    let contracts = fs::read_to_string(root.join(crate::script_check::CONTRACTS_PATH)).ok();
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    files.sort();
    // Every file's scripts first: a tag is checked against the `Props` of a
    // component that may be declared in a file read later.
    let mut read = Vec::new();
    let mut declared: HashMap<(String, String), String> = HashMap::new();
    for path in files {
        let Ok(source) = fs::read_to_string(&path) else {
            continue;
        };
        if !source.contains("<script>") && !source.contains("component]") {
            continue;
        }
        let file = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(tokens) = TokenStream::from_str(source.trim_start_matches('\u{feff}')) else {
            continue;
        };
        let mut found = Vec::new();
        literals(tokens.clone(), &mut found);
        let markup = crate::markup::by_script(tokens);
        let contexts = crate::server_values::contexts(source.trim_start_matches('\u{feff}'));
        // A client component with no script is an empty one: its module
        // exports the `Props` its tags are checked against.
        let mut scriptless: Vec<(usize, usize)> = contexts
            .iter()
            .filter(|(at, context)| {
                context.has_props()
                    && !found
                        .iter()
                        .any(|literal| (literal.line, literal.column) == **at)
            })
            .map(|(at, _)| *at)
            .collect();
        scriptless.sort_unstable();
        found.extend(scriptless.into_iter().map(|(line, column)| Literal {
            text: "r##\"\"##".to_string(),
            line,
            column,
        }));
        for (index, literal) in found.iter().enumerate() {
            let function = contexts.get(&(literal.line, literal.column));
            if let Some(function) = function
                && function.has_props()
            {
                declared.insert(
                    (normal(&path), function.function.clone()),
                    format!("./{}.{index}.js", file_stem(&file)),
                );
            }
        }
        read.push((path, file, found, markup, contexts));
    }

    let mut sources = Sources::default();
    let mut scripts = Vec::new();
    for (path, file, found, markup, contexts) in read {
        let mut values = Values {
            route: route_type(&file),
            markup: &markup,
            contexts: &contexts,
            declared: &declared,
            scope: Scope::new(&mut sources, &path.to_string_lossy()),
        };
        for (index, literal) in found.into_iter().enumerate() {
            let generated = format!("{DIR}/{}.{index}.js", file_stem(&file));
            if let Some(script) = project(
                root,
                &file,
                generated,
                &literal,
                contracts.as_deref(),
                &mut values,
            ) {
                scripts.push(script);
            }
        }
    }
    scripts
}

/// A path as one spelling, so a file found two ways is the same file.
fn normal(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// The text between a raw string literal's quotes; `None` for any other
/// literal, which `html!` refuses as a script body.
pub(crate) fn body_of(literal: &str) -> Option<String> {
    let text = literal.replace("\r\n", "\n");
    let hashes = text
        .strip_prefix('r')?
        .chars()
        .take_while(|c| *c == '#')
        .count();
    let opening = 1 + hashes + 1;
    if !text[1 + hashes..].starts_with('"') {
        return None;
    }
    text.get(opening..text.len().checked_sub(1 + hashes)?)
        .map(str::to_string)
}

/// Rust sources, not the tests beside them: a test writes templates to break.
pub(crate) fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "tests") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

fn file_stem(file: &str) -> String {
    file.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// A script body as it stands in the source: the literal's text, and where
/// the literal starts.
pub(crate) struct Literal {
    pub(crate) text: String,
    pub(crate) line: usize,
    pub(crate) column: usize,
}

/// Every string literal written directly after a bare `<script>`, at any
/// depth — inside `html!`, and inside a macro that expands to one.
pub(crate) fn literals(tokens: TokenStream, out: &mut Vec<Literal>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        match tree {
            TokenTree::Group(group) => literals(group.stream(), out),
            TokenTree::Literal(literal) if at >= 3 => {
                let opens = matches!(&trees[at - 3], TokenTree::Punct(p) if p.as_char() == '<')
                    && matches!(&trees[at - 2], TokenTree::Ident(i) if i == "script")
                    && matches!(&trees[at - 1], TokenTree::Punct(p) if p.as_char() == '>');
                if opens {
                    let start = literal.span().start();
                    out.push(Literal {
                        text: literal.to_string(),
                        line: start.line,
                        column: start.column,
                    });
                }
            }
            _ => {}
        }
    }
}

/// What a file's server values are read with.
struct Values<'a, 'b> {
    route: String,
    /// The file written for each component that declares its `Props`, by
    /// the file it is declared in and its name.
    declared: &'a HashMap<(String, String), String>,
    markup: &'a HashMap<(usize, usize), Vec<crate::markup::Item>>,
    contexts: &'a HashMap<(usize, usize), Context>,
    scope: Scope<'b>,
}

/// The text of each `@{…}` of a script body, in order.
pub(crate) fn server_values(body: &str) -> Vec<String> {
    let characters: Vec<char> = body.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < characters.len() {
        if characters[at..].starts_with(&['@', '@', '{']) {
            at += 3;
        } else if characters[at..].starts_with(&['@', '{']) {
            let end = closing(&characters, at);
            found.push(characters[at + 2..end.saturating_sub(1)].iter().collect());
            at = end;
        } else {
            at += 1;
        }
    }
    found
}

/// The index after the `}` that closes the `@{` at `at`.
fn closing(characters: &[char], at: usize) -> usize {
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
    end
}

/// Pages know their exact parameter names. A shared layout also sees
/// captures belonging to descendants. Reusable components can run anywhere.
fn route_type(file: &str) -> String {
    use crate::route::{Segment, parse_segment};
    let page = file.ends_with("/page.rs");
    if !page && !file.ends_with("/layout.rs") {
        return String::new();
    }
    let mut fields = Vec::new();
    for dir in file.split('/') {
        let (name, ty) = match parse_segment(dir) {
            Segment::Dynamic(name) => (name, ": string"),
            Segment::CatchAll(name) => (name, ": readonly [string, ...string[]]"),
            Segment::OptionalCatchAll(name) => (name, "?: readonly [string, ...string[]]"),
            _ => continue,
        };
        fields.push(format!("{}{ty}", serde_json::Value::String(name)));
    }
    if !page && fields.is_empty() {
        return String::new();
    }
    let extra = if page {
        ""
    } else {
        " & PulsePoint.RouteParams"
    };
    format!(", {{{}}}{extra}", fields.join("; "))
}

/// The relative files a script's JSDoc imports a type from, each named from
/// the file the script is written in, as the edit that names it from the
/// checked copy. A specifier that leads to no file from there is left as it
/// is written.
fn imports(body: &[char], root: &Path, file: &str) -> Vec<(usize, usize, String)> {
    let text: String = body.iter().collect();
    let here = root.join(file);
    let Some(here) = here.parent() else {
        return Vec::new();
    };
    let mut edits = Vec::new();
    for (at, call) in text.match_indices("import(") {
        // The check reads types in comments; an `import()` in code is the
        // browser's, which knows no Rust file.
        let before = &text[..at];
        let in_comment = match (before.rfind("/*"), before.rfind("*/")) {
            (Some(opened), Some(closed)) => opened > closed,
            (opened, _) => opened.is_some(),
        };
        let start = at + call.len();
        let Some(quote) = text[start..].chars().next() else {
            break;
        };
        if !in_comment || !matches!(quote, '"' | '\'') {
            continue;
        }
        let start = start + 1;
        let Some(length) = text[start..].find([quote, '\n']) else {
            continue;
        };
        let specifier = &text[start..start + length];
        if !specifier.starts_with("./") && !specifier.starts_with("../") {
            continue;
        }
        let Some(found) = types_file(here, specifier)
            .as_deref()
            .and_then(|found| from_root(found, root))
        else {
            continue;
        };
        // The copy is written two directories below the project.
        let named = format!("../../{found}");
        if named != specifier {
            let start = text[..start].chars().count();
            edits.push((start, start + specifier.chars().count(), named));
        }
    }
    edits
}

/// The path `specifier` names from `here`, when a file TypeScript would read
/// for it is there: itself, or with `.js`, `.d.ts` or `.ts` after it.
fn types_file(here: &Path, specifier: &str) -> Option<PathBuf> {
    let named = here.join(specifier);
    let there = named.is_file()
        || [".js", ".d.ts", ".ts"].iter().any(|extension| {
            let mut file = named.clone().into_os_string();
            file.push(extension);
            Path::new(&file).is_file()
        })
        || named.with_extension("d.ts").is_file();
    there.then_some(named)
}

/// `path` as the project names it, with its `.` and `..` followed; `None`
/// for one outside `root`.
fn from_root(path: &Path, root: &Path) -> Option<String> {
    use std::path::Component;
    let mut parts: Vec<String> = Vec::new();
    for part in path.strip_prefix(root).ok()?.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop()?;
            }
            _ => {}
        }
    }
    Some(parts.join("/"))
}

/// The file for one script, or `None` for a body that is not a raw string
/// (which `html!` refuses) or that opts out with `// @ts-nocheck`.
fn project(
    root: &Path,
    file: &str,
    generated: String,
    literal: &Literal,
    contracts: Option<&str>,
    values: &mut Values,
) -> Option<Script> {
    let body = &body_of(&literal.text)?;
    let opening = literal.text.find('"')? + 1;
    if body.trim_start().starts_with("// @ts-nocheck") {
        return None;
    }

    // Each server value's type, where the function around the template says
    // plainly what the value is.
    let context = values.contexts.get(&(literal.line, literal.column));
    // A client component's `pp.props` are its parameters, and no others.
    let parameters = context.and_then(|context| context.props_type(&mut values.scope));
    // They are the module's `Props`, so a tag of the component is checked
    // against them: an arrow handed to a `Callback<T>` takes its parameters'
    // types from `T`.
    let exported = contracts
        .is_some()
        .then_some(parameters.as_ref())
        .flatten()
        .filter(|_| {
            !values
                .scope
                .types
                .keys()
                .any(|head| head.split('<').next() == Some("Props"))
        })
        .cloned();
    let route = &values.route;
    let runtime = match contracts {
        None if !route.is_empty() => format!(
            "PulsePoint.ComponentRuntime<Record<string, any>, PulsePoint.RpcContracts, PulsePoint.SocketContracts{route}>"
        ),
        // Before the first build there are no contracts to name.
        None => "PulsePoint.ComponentRuntime".to_string(),
        Some(_) => format!(
            "PulsePoint.ComponentRuntime<{}, Rahti.RpcsOf<{}>, Rahti.Sockets{}>",
            match (&exported, &parameters) {
                (Some(_), _) => "Props".to_string(),
                (None, Some(parameters)) => parameters.clone(),
                (None, None) => "Record<string, any>".to_string(),
            },
            serde_json::Value::String(file.to_string()),
            route
        ),
    };
    let expressions = server_values(body);
    let (types, reasons): (Vec<Option<String>>, Vec<Option<crate::server_values::Open>>) =
        expressions
            .iter()
            .map(|expression| {
                match crate::server_values::slot_type(
                    expression,
                    literal.line,
                    context,
                    &mut values.scope,
                ) {
                    Ok(ty) => (Some(ty), None),
                    Err(why) => (None, Some(why)),
                }
            })
            .unzip();
    let typed_values = types.iter().flatten().count();
    // Where each `@{` is written, in the order the values are.
    let mut written_at = Vec::with_capacity(expressions.len());
    let server = if typed_values == 0 {
        "any[]".to_string()
    } else {
        let types: Vec<&str> = types
            .iter()
            .map(|ty| ty.as_deref().unwrap_or("any"))
            .collect();
        format!("[{}]", types.join(", "))
    };
    // The named types those refer to, and the props' types, one line each
    // above the function.
    let mut out = String::from("// @ts-check\n");
    let mut lines_above = 1;
    if typed_values > 0 || parameters.is_some() {
        for (head, body) in &values.scope.types {
            let body = crate::server_values::open(body);
            match head.split_once('<') {
                Some((name, parameters)) => out.push_str(&format!(
                    "/** @template {} @typedef {{{body}}} {name} */\n",
                    parameters.trim_end_matches('>')
                )),
                None => out.push_str(&format!("/** @typedef {{{body}}} {head} */\n")),
            }
            lines_above += 1;
        }
    }
    if let Some(parameters) = &exported {
        out.push_str(&format!("/** @typedef {{{parameters}}} Props */\n"));
        lines_above += 1;
    }
    let header = format!(
        "/** @param {{{runtime}}} pp @param {{{server}}} __s */ export function __script(pp, __s) {{"
    );
    out.push_str(&header);

    // The source column of the body's first character, and the column the
    // written file puts it at.
    let mut source_column = literal.column + opening;
    let mut written_column = header.chars().count();
    let mut shifts = vec![vec![(
        written_column,
        source_column as isize - written_column as isize,
    )]];
    let mut slot = 0;
    let characters: Vec<char> = body.chars().collect();
    // The types the template already states, written where the script left
    // them out. See `inferred`.
    let mut edits = inferred(
        &characters,
        values
            .markup
            .get(&(literal.line, literal.column))
            .filter(|_| contracts.is_some())
            .map_or(&[][..], Vec::as_slice),
    );
    edits.extend(imports(&characters, root, file));
    edits.sort_by_key(|(start, ..)| *start);
    let mut edit = 0;
    let mut at = 0;
    while at < characters.len() {
        if let Some((start, end, text)) = edits.get(edit)
            && *start == at
        {
            out.push_str(text);
            written_column += text.chars().count();
            source_column += end - start;
            at = *end;
            edit += 1;
            shifts.last_mut()?.push((
                written_column,
                source_column as isize - written_column as isize,
            ));
            continue;
        }
        let c = characters[at];
        let escaped = characters[at..].starts_with(&['@', '@', '{']);
        if c == '\n' {
            out.push('\n');
            at += 1;
            source_column = 0;
            written_column = 0;
            shifts.push(vec![(0, 0)]);
        } else if escaped {
            // `@@{` is a literal `@{`.
            out.push_str("@{");
            at += 3;
            source_column += 3;
            written_column += 2;
            shifts.last_mut()?.push((
                written_column,
                source_column as isize - written_column as isize,
            ));
        } else if characters[at..].starts_with(&['@', '{']) {
            let end = closing(&characters, at);
            written_at.push((literal.line + shifts.len() - 1, source_column + 1));
            let value = format!("(__s[{slot}])");
            slot += 1;
            out.push_str(&value);
            written_column += value.chars().count();
            let inner = &characters[at..end];
            let breaks = inner.iter().filter(|c| **c == '\n').count();
            if breaks == 0 {
                source_column += inner.len();
            } else {
                // Keep the script's lines where they are.
                for _ in 0..breaks {
                    out.push('\n');
                    shifts.push(vec![(0, 0)]);
                }
                let last_break = inner.iter().rposition(|c| *c == '\n').unwrap_or(0);
                source_column = inner.len() - last_break - 1;
                written_column = 0;
            }
            shifts.last_mut()?.push((
                written_column,
                source_column as isize - written_column as isize,
            ));
            at = end;
        } else {
            out.push(c);
            at += 1;
            source_column += 1;
            written_column += 1;
        }
    }
    // The block's markup, which reads what the script declares. Its handlers
    // are typed by declarations the contracts file carries.
    let mut markup_lines = Vec::new();
    let mut checked_props = 0;
    if contracts.is_some()
        && let Some(items) = values.markup.get(&(literal.line, literal.column))
    {
        for item in items {
            // A prop handed to a component that declares what it takes is
            // written once, handed to a function of that prop's type, so an
            // arrow there takes its parameters' types from the component:
            // `on_pick={(value) => …}` reads `value` as what the component
            // calls it with.
            let declared = item.prop.as_ref().and_then(|prop| {
                values
                    .scope
                    .component_file(&prop.component)
                    .and_then(|file| {
                        values
                            .declared
                            .get(&(normal(&file), prop.component.clone()))
                    })
                    .map(|module| (prop, module))
            });
            let Some((prop, module)) = declared else {
                out.push('\n');
                out.push_str(&item.code);
                markup_lines.push((out.matches('\n').count() + 1, item.line, item.column));
                continue;
            };
            out.push('\n');
            // A spread's object is any part of the props, each key of the
            // type the component declares for it.
            let takes = if prop.name == crate::markup::SPREAD {
                format!(
                    "Rahti.Spread<import({}).Props>",
                    serde_json::Value::String(module.clone())
                )
            } else {
                format!(
                    "Rahti.Prop<import({}).Props, {}>",
                    serde_json::Value::String(module.clone()),
                    serde_json::Value::String(prop.name.clone())
                )
            };
            out.push_str(&format!(
                "{}((/** @param {{{takes}}} __prop */ (__prop) => {{}})({}));{}",
                prop.open, prop.expression, prop.close,
            ));
            markup_lines.push((out.matches('\n').count() + 1, item.line, item.column));
            checked_props += 1;
        }
    }
    out.push_str("\n}\n");
    let open_values = reasons
        .into_iter()
        .zip(expressions)
        .zip(written_at)
        .filter_map(|((why, expression), (line, column))| {
            Some(OpenValue {
                line,
                column,
                expression: expression.trim().to_string(),
                why: why?,
            })
        })
        .collect();
    Some(Script {
        file: file.to_string(),
        generated,
        text: out,
        typed_values,
        open_values,
        markup: markup_lines.len() - checked_props,
        checked_props,
        declares_props: parameters.is_some(),
        lines_above,
        markup_lines,
        line: literal.line,
        column: literal.column,
        shifts,
    })
}

/// The name a handler knows its event by.
const EVENT_NAMES: [&str; 1] = ["event"];

/// What the written file says in place of the script's own text, so that a
/// type the template already states is not one the author has to repeat:
/// `(from, to, text)` in characters of the body, in order, each within one
/// line.
///
/// - A parameter of one of the script's functions that has no type, and
///   that every handler calling the function fills with its event, takes
///   that event's type: `<form onsubmit={add(event)}>` makes `add`'s first
///   parameter a `SubmitEvent` whose `currentTarget` is the form.
/// - The name a `catch` gives what a `try` around `pp.rpc` threw is typed as
///   the error `pp.rpc` rejects with.
///
/// What the author typed is left as written.
fn inferred(body: &[char], markup: &[crate::markup::Item]) -> Vec<(usize, usize, String)> {
    // The script as JavaScript of the same length: each server value an
    // expression that takes up exactly the characters `@{…}` did.
    let mut script = String::with_capacity(body.len());
    let mut at = 0;
    while at < body.len() {
        if body[at..].starts_with(&['@', '@', '{']) {
            script.push_str("__{");
            at += 3;
        } else if body[at..].starts_with(&['@', '{']) {
            let end = closing(body, at);
            for (index, c) in body[at..end].iter().enumerate() {
                script.push(match (index, *c) {
                    (0, _) => '(',
                    (1, _) => '0',
                    (index, _) if index + 1 == end - at => ')',
                    (_, '\n') => '\n',
                    _ => ' ',
                });
            }
            at = end;
        } else {
            script.push(body[at]);
            at += 1;
        }
    }
    let shape = rahti_js::script_shape(&script);
    let characters = |bytes: usize| script[..bytes].chars().count();

    // Each function parameter a handler fills with its event, with the
    // event types it is filled with.
    let mut filled: BTreeMap<(String, usize), BTreeSet<String>> = BTreeMap::new();
    for handler in markup.iter().filter_map(|item| item.handler.as_ref()) {
        for call in rahti_js::event_calls(&handler.code, &EVENT_NAMES) {
            filled.entry(call).or_default().insert(format!(
                "Rahti.On<{}, {}>",
                serde_json::Value::String(handler.element.clone()),
                serde_json::Value::String(handler.event.clone())
            ));
        }
    }

    let mut edits = Vec::new();
    for param in &shape.params {
        if let Some(types) = filled.get(&(param.function.clone(), param.index)) {
            let types: Vec<&str> = types.iter().map(String::as_str).collect();
            let at = characters(param.at);
            edits.push((at, at, format!("/** @type {{{}}} */ ", types.join(" | "))));
        }
    }
    for (index, caught) in shape.caught.iter().enumerate() {
        let hidden = format!("__rahti_caught_{index}");
        edits.push((
            characters(caught.param.start),
            characters(caught.param.end),
            hidden.clone(),
        ));
        let body = characters(caught.body);
        edits.push((
            body,
            body,
            format!(
                " const {} = /** @type {{PulsePoint.RuntimeRpcError}} */ ({hidden});",
                caught.name
            ),
        ));
    }
    edits.sort_by_key(|(start, _, _)| *start);
    edits
}

#[cfg(test)]
#[path = "tests/template_scripts.rs"]
mod tests;
