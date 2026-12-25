//! Route model: how a path on disk becomes a URL.

#[cfg(test)]
#[path = "tests/route.rs"]
mod tests;

/// What a file in `app/` contributes to the router.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `page.rs` — a GET route.
    Page,
    /// `route.rs` — one or more method handlers.
    Route,
    /// `not-found.rs` — the fallback.
    NotFound,
    /// `layout.rs` — wraps every page in its subtree.
    Layout,
    /// `error.rs` — the error boundary for its subtree.
    Error,
    /// `loading.rs` — the markup shown while the next page is fetched.
    Loading,
}

impl Kind {
    pub fn from_file_name(name: &str) -> Option<Self> {
        match name {
            "page.rs" => Some(Kind::Page),
            "route.rs" => Some(Kind::Route),
            "not-found.rs" => Some(Kind::NotFound),
            "layout.rs" => Some(Kind::Layout),
            "error.rs" => Some(Kind::Error),
            "loading.rs" => Some(Kind::Loading),
            _ => None,
        }
    }

    /// Does this file produce URLs?
    pub fn is_routable(self) -> bool {
        matches!(self, Kind::Page | Kind::Route)
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Route => "route",
            Kind::NotFound => "not-found",
            Kind::Layout => "layout",
            Kind::Error => "error",
            Kind::Loading => "loading",
        }
    }
}

/// One directory name, interpreted.
pub enum Segment {
    /// `(marketing)` — contributes no URL segment.
    Group,
    /// `users`
    Literal(String),
    /// `[id]` -> `{id}`
    Dynamic(String),
    /// `[...id]` -> `{*id}`, one or more segments.
    CatchAll(String),
    /// `[[...slug]]` -> zero or more, so it yields two routes.
    OptionalCatchAll(String),
}

pub fn parse_segment(raw: &str) -> Segment {
    // Order matters: `[[...x]]` also matches the `[x]` test.
    if raw.starts_with('(') && raw.ends_with(')') {
        Segment::Group
    } else if raw.starts_with("[[...") && raw.ends_with("]]") {
        Segment::OptionalCatchAll(raw[5..raw.len() - 2].to_string())
    } else if raw.starts_with("[...") && raw.ends_with(']') {
        Segment::CatchAll(raw[4..raw.len() - 1].to_string())
    } else if raw.starts_with('[') && raw.ends_with(']') {
        Segment::Dynamic(raw[1..raw.len() - 1].to_string())
    } else {
        Segment::Literal(raw.to_string())
    }
}

/// Does `dirs` sit at or below `ancestor`?
///
/// Compared as raw directory names, so a layout inside `(marketing)` covers
/// its subtree even though the group contributes no URL segment.
pub fn covers(ancestor: &[String], dirs: &[String]) -> bool {
    ancestor.len() <= dirs.len() && ancestor.iter().zip(dirs).all(|(a, b)| a == b)
}

/// Matching specificity, used only to order the generated file readably.
/// Axum's matcher ranks internally, so this is cosmetic.
pub fn rank(url: &str) -> u8 {
    if url.contains("{*") {
        2
    } else if url.contains('{') {
        1
    } else {
        0
    }
}

/// The folder a `loading.rs` sits in, as the runtime matches it against the
/// path being opened: `/customers/[id]`, `/posts/[...id]`, `/docs/[[...slug]]`.
/// A route group adds nothing.
pub fn folder_path(dirs: &[String]) -> String {
    let mut path = String::new();
    for dir in dirs {
        if !matches!(parse_segment(dir), Segment::Group) {
            path.push('/');
            path.push_str(dir);
        }
    }
    if path.is_empty() {
        path.push('/');
    }
    path
}

/// Turn the directory chain into one or more URLs.
///
/// Returns more than one only for an optional catch-all, which answers both
/// its parent path and everything below it.
pub fn to_urls(dirs: &[String]) -> Vec<String> {
    let mut urls = vec![String::new()];
    let mut saw_catch_all: Option<&str> = None;
    let mut captures = std::collections::HashSet::new();

    for dir in dirs {
        let segment = parse_segment(dir);
        if let Segment::Dynamic(name) | Segment::CatchAll(name) | Segment::OptionalCatchAll(name) =
            &segment
            && !captures.insert(name.clone())
        {
            panic!(
                "rahti: duplicate route parameter `{name}` in `{}`. Give each dynamic segment a distinct name.",
                dirs.join("/")
            );
        }
        if let Some(catch_all) = saw_catch_all
            && !matches!(segment, Segment::Group)
        {
            panic!(
                "rahti: `{dir}` sits inside catch-all `{catch_all}`, which is not allowed.\n  \
                 A `[...param]` or `[[...param]]` folder must be the last route segment."
            );
        }
        match segment {
            Segment::Group => {}
            Segment::Literal(name) => {
                for url in &mut urls {
                    url.push('/');
                    url.push_str(&name);
                }
            }
            Segment::Dynamic(name) => {
                if name.is_empty() {
                    panic!(
                        "rahti: `{dir}` has an empty parameter name.\n  \
                         Name the dynamic folder — `[id]` or `[slug]`."
                    );
                }
                for url in &mut urls {
                    url.push_str(&format!("/{{{name}}}"));
                }
            }
            Segment::CatchAll(name) => {
                if name.is_empty() {
                    panic!(
                        "rahti: `{dir}` has an empty catch-all parameter name.\n  \
                         Name the catch-all folder — `[...slug]`."
                    );
                }
                saw_catch_all = Some(dir.as_str());
                for url in &mut urls {
                    url.push_str(&format!("/{{*{name}}}"));
                }
            }
            Segment::OptionalCatchAll(name) => {
                if name.is_empty() {
                    panic!(
                        "rahti: `{dir}` has an empty optional catch-all parameter name.\n  \
                         Name the folder — `[[...slug]]`."
                    );
                }
                saw_catch_all = Some(dir.as_str());
                // The bare parent path, plus the wildcard form.
                let mut expanded = Vec::with_capacity(urls.len() * 2);
                for url in &urls {
                    expanded.push(url.clone());
                    expanded.push(format!("{url}/{{*{name}}}"));
                }
                urls = expanded;
            }
        }
    }

    for url in &mut urls {
        if url.is_empty() {
            url.push('/');
        }
    }
    urls
}

/// A unique, valid Rust identifier for the module that will point at `dirs`.
///
/// It is snake case as rustc's lint reads it, with no capital and no doubled
/// underscore, whatever the directories are called (`_native`, `[userId]`):
/// the application cannot rename a module of a file it does not write.
pub fn module_name(kind: Kind, dirs: &[String], used: &mut Vec<String>) -> String {
    let prefix = match kind {
        Kind::Page => "p",
        Kind::Route => "r",
        Kind::NotFound => "nf",
        Kind::Layout => "l",
        Kind::Error => "e",
        Kind::Loading => "ld",
    };

    let mut parts: Vec<String> = Vec::new();
    for dir in dirs {
        let cleaned: String = dir
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        parts.extend(
            cleaned
                .to_lowercase()
                .split('_')
                .filter(|word| !word.is_empty())
                .map(str::to_string),
        );
    }
    if parts.is_empty() {
        parts.push("root".to_string());
    }

    let base = format!("{prefix}_{}", parts.join("_"));

    // Distinct paths can still sanitize to the same identifier (`[id]` and `id`).
    let mut name = base.clone();
    let mut n = 2;
    while used.contains(&name) {
        name = format!("{base}_{n}");
        n += 1;
    }
    used.push(name.clone());
    name
}
