//! Source-preserving formatting of authored `html!` blocks.
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::{
    collections::BTreeSet,
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

#[cfg(test)]
#[path = "tests/fmt.rs"]
mod tests;

pub fn run(args: &[&str]) -> Result<(), String> {
    let mut check = false;
    let mut paths = Vec::new();
    for arg in args {
        match *arg {
            "--check" => check = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option `{flag}`")),
            path => paths.push(PathBuf::from(path)),
        }
    }
    // Every template is read before anything is written: a malformed file
    // must not leave a partially formatted project.
    changes(paths.clone())?;
    if check {
        // Formatted means that neither formatter would write: rustfmt has
        // nothing to change, and the markup of the text as it stands is
        // already laid out.
        let mut differs = rustfmt(&paths, true)?;
        for (path, _) in changes(paths)? {
            if !differs.contains(&shown(&path)) {
                differs.push(shown(&path));
            }
        }
        for file in &differs {
            println!("Would format {file}");
        }
        return if differs.is_empty() {
            Ok(())
        } else {
            Err("formatting differs; run `cargo rahti fmt`".into())
        };
    }
    for file in settle(&paths)? {
        println!("Formatted {file}");
    }
    Ok(())
}

/// How many times Rust and markup are formatted in turn before the two are
/// taken to disagree. A template that reaches its layout does so in two.
const ROUNDS: usize = 6;

/// Format Rust, then markup, until neither changes what the other wrote,
/// returning the files whose markup was written.
///
/// One pass of each is not the end. rustfmt leaves the inside of `html!`
/// alone, and the markup formatter reads the text rustfmt wrote; but a
/// template the markup formatter spreads over several lines is Rust that
/// rustfmt lays out differently (a closure whose body it now wraps in a
/// block, an `if` it now breaks), and that moves the template to an
/// indentation its markup has to follow.
fn settle(paths: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut written = Vec::new();
    for _ in 0..ROUNDS {
        rustfmt(paths, false)?;
        let changes = changes(paths.to_vec())?;
        if changes.is_empty() {
            return Ok(written);
        }
        for (path, source) in &changes {
            fs::write(path, source).map_err(|e| format!("{}: {e}", shown(path)))?;
            if !written.contains(&shown(path)) {
                written.push(shown(path));
            }
        }
    }
    // The last round wrote markup, so what is unsettled is what rustfmt
    // would now change.
    Err(format!(
        "rustfmt and the markup formatter still change each other's output after {ROUNDS} \
         rounds in {}; this is a defect in `cargo rahti fmt`, so report the file",
        rustfmt(paths, true)?.join(", ")
    ))
}

/// Run rustfmt over the project, or over the Rust files under `paths`.
/// Writes them, or with `check` returns the files it would change.
pub(crate) fn rustfmt(paths: &[PathBuf], check: bool) -> Result<Vec<String>, String> {
    let mut command;
    if paths.is_empty() {
        // The component module list is what rustfmt resolves, and it names a
        // deleted component until a build rewrites it.
        if !check && Path::new("rahti.config.json").exists() {
            rahti_build::write_component_modules();
        }
        // The route table names a deleted page the same way, and a project
        // that was never built has none. Only a build writes it, so run the
        // build script; whether the crate then compiles is not this
        // command's question.
        let unbuilt = no_route_table(Path::new("."));
        if unbuilt || !missing_routes(Path::new(".")).is_empty() {
            if unbuilt {
                eprintln!(
                    "[rahti] fmt: this project was never built, so src/routes.rs is not there yet; building it once"
                );
            } else {
                eprintln!(
                    "[rahti] fmt: src/routes.rs names a file that is gone; rebuilding the route table"
                );
            }
            let _ = std::process::Command::new(crate::dev_server::cargo_program())
                .args(["check", "--quiet"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            if no_route_table(Path::new(".")) {
                return Err(
                    "src/routes.rs is written by the build, and the build did not get that far. \
                     Run `cargo check`, fix what it reports, and format again"
                        .into(),
                );
            }
        }
        command = std::process::Command::new(crate::dev_server::cargo_program());
        command.arg("fmt");
        if check {
            command.args(["--", "--check", "--files-with-diff"]);
        }
    } else {
        let mut files = BTreeSet::new();
        for path in paths {
            collect(path, &mut files)?;
        }
        if files.is_empty() {
            return Ok(Vec::new());
        }
        command = std::process::Command::new("rustfmt");
        let manifest = fs::read_to_string("Cargo.toml").unwrap_or_default();
        command.args(["--edition", edition(&manifest)]);
        if check {
            command.args(["--check", "--files-with-diff"]);
        }
        command.args(
            files
                .iter()
                .map(|file| without_verbatim(&file.display().to_string())),
        );
    }
    let output = command.output().map_err(|error| {
        format!("cannot run rustfmt: {error}. Install it with `rustup component add rustfmt`")
    })?;
    if output.status.success() {
        return Ok(Vec::new());
    }
    let root = std::env::current_dir().unwrap_or_default();
    let files = crate::check::rustfmt_files(&String::from_utf8_lossy(&output.stdout), &root);
    if check && !files.is_empty() {
        return Ok(files
            .into_iter()
            .map(|file| file.replace('/', std::path::MAIN_SEPARATOR_STR))
            .collect());
    }
    Err(format!(
        "rustfmt failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// Whether the crate declares the generated route table and no build has
/// written it, as in a project that was just created. rustfmt follows the
/// declaration and stops at the missing file.
pub(crate) fn no_route_table(root: &Path) -> bool {
    let src = root.join("src");
    !src.join("routes.rs").exists()
        && root.join("rahti.config.json").exists()
        && fs::read_to_string(src.join("lib.rs"))
            .is_ok_and(|lib| lib.lines().any(|line| line.trim() == "pub mod routes;"))
}

/// The files the generated route table declares with `#[path = "…"]` that
/// are not on disk: a page or layout deleted since the last build.
pub(crate) fn missing_routes(root: &Path) -> Vec<String> {
    let src = root.join("src");
    let Ok(routes) = fs::read_to_string(src.join("routes.rs")) else {
        return Vec::new();
    };
    routes
        .lines()
        .filter_map(|line| line.trim().strip_prefix("#[path = \"")?.strip_suffix("\"]"))
        .filter(|file| !src.join(file).exists())
        .map(str::to_string)
        .collect()
}

/// The edition a manifest names, which rustfmt needs when it is handed files
/// rather than a package.
fn edition(manifest: &str) -> &str {
    manifest
        .lines()
        .filter_map(|line| line.trim().strip_prefix("edition"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .find_map(|value| value.trim().strip_prefix('"')?.split('"').next())
        .unwrap_or("2021")
}

/// The files whose `html!` markup is not formatted, as they would be typed.
/// What `cargo rahti check` reports; nothing is written.
pub(crate) fn unformatted() -> Result<Vec<String>, String> {
    Ok(changes(Vec::new())?
        .iter()
        .map(|(path, _)| shown(path))
        .collect())
}

/// Each file under `paths` (the project's sources when empty) whose markup
/// would change, with its formatted text.
fn changes(mut paths: Vec<PathBuf>) -> Result<Vec<(PathBuf, String)>, String> {
    if paths.is_empty() {
        paths.push(PathBuf::from("src"));
        if let Ok(config) = fs::read_to_string("rahti.config.json") {
            let config: serde_json::Value =
                serde_json::from_str(&config).map_err(|e| format!("rahti.config.json: {e}"))?;
            if let Some(dir) = config.pointer("/app/dir").and_then(|v| v.as_str()) {
                let path = PathBuf::from(dir);
                if !path.starts_with("src") {
                    paths.push(path);
                }
            }
        }
    }
    let mut files = BTreeSet::new();
    for path in paths {
        collect(&path, &mut files)?;
    }
    // Prepare every change before writing: a malformed file must not produce
    // a partially formatted project.
    let mut changes = Vec::new();
    for path in files {
        let source = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", shown(&path)))?;
        let formatted = format_source(&source).map_err(|e| format!("{}: {e}", shown(&path)))?;
        if formatted != source {
            changes.push((path, formatted));
        }
    }
    Ok(changes)
}

fn generated(path: &Path) -> bool {
    let parts: Vec<_> = path
        .components()
        .map(|p| p.as_os_str().to_string_lossy())
        .collect();
    path.file_name().is_some_and(|n| n == "routes.rs")
        || (path.file_name().is_some_and(|n| n == "mod.rs")
            && parts
                .iter()
                .rev()
                .nth(1)
                .is_some_and(|p| matches!(p.as_ref(), "components" | "models" | "migrations")))
}

/// A collected path the way a person types it: relative to the directory the
/// command ran in when it is beneath it, and never with the `\\?\` prefix
/// Windows puts on a canonical path.
fn shown(path: &Path) -> String {
    let path = std::env::current_dir()
        .ok()
        .and_then(|dir| fs::canonicalize(dir).ok())
        .and_then(|dir| path.strip_prefix(dir).ok().map(Path::to_path_buf))
        .unwrap_or_else(|| path.to_path_buf());
    without_verbatim(&path.display().to_string())
}

/// `C:\app` for `\\?\C:\app`, and `\\server\share` for `\\?\UNC\server\share`.
fn without_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_string()
    }
}

fn collect(path: &Path, files: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        if path.file_name().is_some_and(|n| {
            ["target", ".git", ".rahti", "node_modules", "dist", "native"]
                .iter()
                .any(|s| n == *s)
        }) {
            return Ok(());
        }
        for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
            collect(&entry.map_err(|e| e.to_string())?.path(), files)?;
        }
    } else if path.extension().is_some_and(|e| e == "rs") && !generated(path) {
        files.insert(fs::canonicalize(path).map_err(|e| e.to_string())?);
    }
    Ok(())
}

fn punct(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

pub(crate) fn format_source(source: &str) -> Result<String, String> {
    let stream: TokenStream = source
        .parse()
        .map_err(|e| format!("cannot lex Rust: {e}"))?;
    let mut edits = Vec::new();
    find_blocks(stream, source, &mut edits)?;
    let mut out = source.to_owned();
    edits.sort_by_key(|(range, _)| range.start);
    for (range, replacement) in edits.into_iter().rev() {
        out.replace_range(range, &replacement);
    }
    Ok(out)
}

fn find_blocks(
    stream: TokenStream,
    source: &str,
    edits: &mut Vec<(Range<usize>, String)>,
) -> Result<(), String> {
    let tokens: Vec<_> = stream.into_iter().collect();
    for (i, token) in tokens.iter().enumerate() {
        if let TokenTree::Group(group) = token {
            if i >= 2
                && matches!(&tokens[i-2], TokenTree::Ident(id) if id == "html")
                && punct(tokens.get(i - 1), '!')
            {
                // A `macro_rules!` template writes `$name` where a tag, an
                // attribute or text lands after expansion. The markup is only
                // complete once expanded, so the block is left as authored.
                if group
                    .stream()
                    .into_iter()
                    .any(|token| matches!(&token, TokenTree::Punct(p) if p.as_char() == '$'))
                {
                    continue;
                }
                let range = group.span().byte_range();
                let line = source[..range.start].rsplit('\n').next().unwrap_or("");
                let indent: String = line
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                let mut parser = Markup {
                    tokens: group.stream().into_iter().collect(),
                    pos: 0,
                    source,
                    cursor: range.start + 1,
                };
                match parser.nodes(None) {
                    Ok(nodes) => {
                        // Preserve any trailing comments before the macro delimiter.
                        let mut nodes = nodes;
                        parser.gap(range.end - 1, &mut nodes);
                        let newline = if source.contains("\r\n") {
                            "\r\n"
                        } else {
                            "\n"
                        };
                        let mut body = String::new();
                        for node in nodes {
                            node.write(&mut body, &(indent.clone() + "    "), newline);
                        }
                        let (open, close) = match group.delimiter() {
                            Delimiter::Brace => ('{', '}'),
                            Delimiter::Parenthesis => ('(', ')'),
                            Delimiter::Bracket => ('[', ']'),
                            Delimiter::None => continue,
                        };
                        edits.push((range, format!("{open}{newline}{body}{indent}{close}")));
                    }
                    // Text that is not one quoted string is refused by the
                    // build, or is a `macro_rules!` variable. Either way the
                    // block is left as authored.
                    Err(ParseError::BareText) => {}
                    Err(ParseError::Invalid(message)) => return Err(message),
                }
            } else {
                find_blocks(group.stream(), source, edits)?;
            }
        }
    }
    Ok(())
}

enum Node {
    Leaf(String),
    Element {
        open: String,
        attrs: Vec<String>,
        close: String,
        children: Vec<Node>,
        opaque: bool,
    },
}

impl Node {
    fn write(&self, out: &mut String, indent: &str, nl: &str) {
        match self {
            Self::Leaf(text) => {
                out.push_str(indent);
                out.push_str(text);
                out.push_str(nl);
            }
            Self::Element {
                open,
                attrs,
                close,
                children,
                opaque,
            } => {
                let opening = if attrs.is_empty() {
                    open.clone()
                } else {
                    format!("{} {}", open, attrs.join(" "))
                };
                let ending = if close.is_empty() { " />" } else { ">" };
                let leaves: Option<Vec<&str>> = children
                    .iter()
                    .map(|n| match n {
                        Self::Leaf(s)
                            if !s.contains('\n')
                                && !s.starts_with("//")
                                && !s.starts_with("/*") =>
                        {
                            Some(s.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                let inline = leaves.map(|v| v.join(""));
                out.push_str(indent);
                if !opaque && !attrs.is_empty() && indent.len() + opening.len() + ending.len() > 100
                {
                    out.push_str(open);
                    out.push_str(nl);
                    for attr in attrs {
                        out.push_str(indent);
                        out.push_str("    ");
                        out.push_str(attr);
                        out.push_str(nl);
                    }
                    out.push_str(indent);
                    out.push_str(ending.trim_start());
                } else {
                    out.push_str(&opening);
                    out.push_str(ending);
                }
                if close.is_empty() {
                    out.push_str(nl);
                    return;
                }
                if *opaque {
                    for child in children {
                        if let Self::Leaf(s) = child {
                            out.push_str(s);
                        }
                    }
                    out.push_str(close);
                    out.push_str(nl);
                } else if let Some(text) = inline.filter(|s| {
                    indent.len() + opening.len() + ending.len() + s.len() + close.len() <= 100
                }) {
                    out.push_str(&text);
                    out.push_str(close);
                    out.push_str(nl);
                } else {
                    out.push_str(nl);
                    for child in children {
                        child.write(out, &(indent.to_owned() + "    "), nl);
                    }
                    out.push_str(indent);
                    out.push_str(close);
                    out.push_str(nl);
                }
            }
        }
    }
}

enum ParseError {
    BareText,
    Invalid(String),
}
type Parsed<T> = Result<T, ParseError>;
struct Markup<'a> {
    tokens: Vec<TokenTree>,
    pos: usize,
    source: &'a str,
    cursor: usize,
}
impl Markup<'_> {
    fn at(&self, c: char) -> bool {
        punct(self.tokens.get(self.pos), c)
    }
    fn range(&self, index: usize) -> Range<usize> {
        self.tokens[index].span().byte_range()
    }
    fn gap(&mut self, end: usize, nodes: &mut Vec<Node>) {
        let gap = self.source[self.cursor..end].trim();
        if !gap.is_empty() {
            nodes.push(Node::Leaf(gap.to_owned()));
        }
        self.cursor = end;
    }
    fn invalid<T>(&self) -> Parsed<T> {
        Err(ParseError::Invalid(
            "cannot format malformed html! markup".into(),
        ))
    }
    fn nodes(&mut self, closing: Option<&str>) -> Parsed<Vec<Node>> {
        let mut nodes = Vec::new();
        while self.pos < self.tokens.len() {
            let start = self.range(self.pos).start;
            self.gap(start, &mut nodes);
            if self.at('<') && punct(self.tokens.get(self.pos + 1), '/') {
                if closing.is_none() {
                    return self.invalid();
                }
                return Ok(nodes);
            }
            if self.at('<') {
                nodes.push(self.element()?);
            } else {
                let first = self.pos;
                if self.at('@') {
                    self.pos += 1;
                }
                match self.tokens.get(self.pos) {
                    Some(TokenTree::Literal(literal))
                        if literal.to_string().starts_with('"')
                            || literal.to_string().starts_with("r\"")
                            || literal.to_string().starts_with("r#") =>
                    {
                        self.pos += 1;
                        if matches!(self.tokens.get(self.pos), Some(TokenTree::Literal(_))) {
                            // Strings side by side are not one string.
                            return Err(ParseError::BareText);
                        }
                    }
                    Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => self.pos += 1,
                    _ => return Err(ParseError::BareText),
                }
                let end = self.range(self.pos - 1).end;
                nodes.push(Node::Leaf(
                    self.source[self.range(first).start..end].to_owned(),
                ));
                self.cursor = end;
            }
        }
        if closing.is_some() {
            self.invalid()
        } else {
            Ok(nodes)
        }
    }
    fn name(&mut self) -> Parsed<String> {
        let first = self.pos;
        if !matches!(self.tokens.get(self.pos), Some(TokenTree::Ident(_))) {
            return self.invalid();
        }
        self.pos += 1;
        while self.at('-') || self.at(':') || self.at('.') {
            self.pos += 1;
            if !matches!(
                self.tokens.get(self.pos),
                Some(TokenTree::Ident(_)) | Some(TokenTree::Literal(_))
            ) {
                return self.invalid();
            }
            self.pos += 1;
        }
        Ok(self.source[self.range(first).start..self.range(self.pos - 1).end].to_owned())
    }
    fn element(&mut self) -> Parsed<Node> {
        let first = self.pos;
        self.pos += 1;
        if self.at('!') {
            // Preserve doctypes exactly.
            while self.pos < self.tokens.len() && !self.at('>') {
                self.pos += 1;
            }
            if self.pos == self.tokens.len() {
                return self.invalid();
            }
            self.pos += 1;
            self.cursor = self.range(self.pos - 1).end;
            return Ok(Node::Leaf(
                self.source[self.range(first).start..self.cursor].to_owned(),
            ));
        }
        let name = if self.at('>') {
            String::new()
        } else {
            self.name()?
        };
        let open = format!("<{name}");
        let mut attrs = Vec::new();
        while self.pos < self.tokens.len() && !self.at('>') && !self.at('/') {
            let start = self.pos;
            if self.at('@') {
                self.pos += 1;
                if !matches!(self.tokens.get(self.pos), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace)
                {
                    return self.invalid();
                }
                self.pos += 1;
            } else if matches!(self.tokens.get(self.pos), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace)
            {
                // `{...object}`, the client spread.
                self.pos += 1;
            } else {
                self.name()?;
                if self.at('=') {
                    self.pos += 1;
                    if self.at('@') || self.at('-') {
                        self.pos += 1;
                    }
                    match self.tokens.get(self.pos) {
                        Some(TokenTree::Literal(_))
                        | Some(TokenTree::Group(_))
                        | Some(TokenTree::Ident(_)) => self.pos += 1,
                        _ => return self.invalid(),
                    }
                }
            }
            attrs.push(
                self.source[self.range(start).start..self.range(self.pos - 1).end].to_owned(),
            );
        }
        let self_closing = self.at('/');
        if self_closing {
            self.pos += 1;
        }
        if !self.at('>') {
            return self.invalid();
        }
        self.pos += 1;
        let opening_end = self.range(self.pos - 1).end;
        // Comments in an opening tag are retained by keeping its entire source.
        let opening_source = &self.source[self.range(first).start..opening_end];
        let tag_comment = (first..self.pos - 1).any(|i| {
            !self.source[self.range(i).end..self.range(i + 1).start]
                .trim()
                .is_empty()
        });
        self.cursor = opening_end;
        if self_closing {
            if tag_comment {
                return Ok(Node::Leaf(opening_source.to_owned()));
            }
            return Ok(Node::Element {
                open,
                attrs,
                close: String::new(),
                children: vec![],
                opaque: false,
            });
        }
        let raw = name == "script" || name == "style";
        let children = self.nodes(Some(&name))?;
        let close_start = self.range(self.pos).start;
        self.pos += 2;
        let actual = if self.at('>') {
            String::new()
        } else {
            self.name()?
        };
        if actual != name || !self.at('>') {
            return self.invalid();
        }
        self.pos += 1;
        self.cursor = self.range(self.pos - 1).end;
        if tag_comment {
            return Ok(Node::Leaf(
                self.source[self.range(first).start..self.cursor].to_owned(),
            ));
        }
        Ok(Node::Element {
            open,
            attrs,
            close: self.source[close_start..self.cursor].to_owned(),
            children: if raw {
                vec![Node::Leaf(self.source[opening_end..close_start].to_owned())]
            } else {
                children
            },
            opaque: raw,
        })
    }
}
