//! In-process static HTML export through the application's real router.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt;

const OUTPUT_ENV: &str = "RAHTI_STATIC_OUTPUT";
const OUTPUT_MARKER: &str = ".rahti-static-output";
const MAX_PAGE_BYTES: usize = 32 * 1024 * 1024;

/// One generated page route considered by a static export.
#[derive(Debug, Clone)]
pub struct StaticRoute {
    patterns: Vec<&'static str>,
    paths: Option<Vec<String>>,
}

impl StaticRoute {
    /// A route whose URL contains no dynamic segment.
    pub fn fixed(path: &'static str) -> Self {
        Self {
            patterns: vec![path],
            paths: Some(vec![path.to_string()]),
        }
    }

    /// A dynamic route and the concrete paths its page declared.
    pub fn dynamic<I, S>(patterns: &'static [&'static str], paths: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            patterns: patterns.to_vec(),
            paths: Some(paths.into_iter().map(Into::into).collect()),
        }
    }

    /// A dynamic route with no `static_paths()` declaration: only a URL of
    /// it that has no parameter is written.
    pub fn undeclared(patterns: &'static [&'static str]) -> Self {
        Self {
            patterns: patterns.to_vec(),
            paths: None,
        }
    }

    fn label(&self) -> String {
        self.patterns.join(" | ")
    }
}

/// A route the exporter deliberately did not write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticExportSkip {
    pub path: String,
    pub reason: String,
}

/// A page that answered with a redirect to a page the export wrote, and is
/// written as a document that sends the browser there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticExportRedirect {
    pub path: String,
    /// The HTTP status the application answered with.
    pub status: u16,
    /// The `Location` it named, as the application wrote it.
    pub target: String,
}

/// What a completed static export produced.
#[derive(Debug, Default)]
pub struct StaticExportReport {
    pub output: PathBuf,
    pub exported: Vec<String>,
    /// Pages written as a redirect document rather than as their own HTML.
    pub redirects: Vec<StaticExportRedirect>,
    pub skipped: Vec<StaticExportSkip>,
    /// Pages that render, but whose HTML appears to call a backend-only API.
    pub runtime_dependencies: Vec<String>,
    pub assets: usize,
}

/// The most paths the summary prints of the pages it wrote: a site of a
/// thousand pages says how many, and shows that the first of them are right.
const LISTED_PATHS: usize = 20;

impl StaticExportReport {
    /// Print the build result under the command that requested it.
    pub fn print(&self) {
        print!("{}", self.describe());
    }

    /// The summary [`print`](Self::print) writes: every redirect and every
    /// skipped route with its reason, and the first pages of each list that
    /// only says what was written, with how many more there are.
    pub fn describe(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let mut line = |text: std::fmt::Arguments<'_>| {
            let _ = writeln!(out, "{text}");
        };
        let paths = |line: &mut dyn FnMut(std::fmt::Arguments<'_>), paths: &[String]| {
            for path in paths.iter().take(LISTED_PATHS) {
                line(format_args!("    {path}"));
            }
            if paths.len() > LISTED_PATHS {
                line(format_args!(
                    "    … and {} more",
                    paths.len() - LISTED_PATHS
                ));
            }
        };
        line(format_args!(
            "Rahti static export -> {}",
            self.output.display()
        ));
        line(format_args!("  exported {} page(s)", self.exported.len()));
        paths(&mut line, &self.exported);
        if !self.redirects.is_empty() {
            line(format_args!(
                "  wrote {} redirect page(s):",
                self.redirects.len()
            ));
            for redirect in &self.redirects {
                line(format_args!(
                    "    {} -> {} (HTTP {})",
                    redirect.path, redirect.target, redirect.status
                ));
            }
        }
        line(format_args!("  copied {} public asset(s)", self.assets));
        if !self.runtime_dependencies.is_empty() {
            line(format_args!(
                "  warning: {} page(s) reference RPCs or WebSockets that need the server:",
                self.runtime_dependencies.len()
            ));
            paths(&mut line, &self.runtime_dependencies);
        }
        if !self.skipped.is_empty() {
            line(format_args!("  skipped {} route(s):", self.skipped.len()));
            for skip in &self.skipped {
                line(format_args!("    {} — {}", skip.path, skip.reason));
            }
        }
        out
    }
}

/// A build-wide failure. Per-route failures are skips in the report.
#[derive(Debug)]
pub struct StaticExportError(String);

impl fmt::Display for StaticExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StaticExportError {}

/// Output requested by `cargo rahti build --static`, if this process is one.
pub fn static_output() -> Option<PathBuf> {
    std::env::var(OUTPUT_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Render every declared page through `router` and copy its public assets.
pub async fn export_static(
    router: Router,
    routes: Vec<StaticRoute>,
    public_dir: impl AsRef<Path>,
    output_dir: impl AsRef<Path>,
) -> Result<StaticExportReport, StaticExportError> {
    export(
        router,
        routes,
        public_dir.as_ref(),
        output_dir.as_ref(),
        &crate::auth::settings(),
    )
    .await
}

/// The export under one auth policy: a redirect the session guard answers is
/// a private page, not a page that moved.
async fn export(
    router: Router,
    routes: Vec<StaticRoute>,
    public_dir: &Path,
    output_dir: &Path,
    auth: &crate::auth::AuthSettings,
) -> Result<StaticExportReport, StaticExportError> {
    let public_dir = absolute(public_dir)?;
    let output_dir = absolute(output_dir)?;
    guard_output(&public_dir, &output_dir)?;
    // A file host answers no versioned prefix: pages name assets plainly.
    let _plain_assets = PlainAssets::hold();
    prepare_output(&output_dir)?;

    let mut report = StaticExportReport {
        output: output_dir.clone(),
        ..StaticExportReport::default()
    };
    if public_dir.is_dir() {
        report.assets = copy_public(&public_dir, &output_dir)?;
    }
    report.assets += write_client_registry(&output_dir)?;

    let mut written = HashSet::new();
    // The output files that hold a page, and the redirects waiting to learn
    // whether the page they name is one of them.
    let mut pages: HashSet<PathBuf> = HashSet::new();
    let mut redirects: Vec<(PathBuf, StaticExportRedirect)> = Vec::new();
    for route in routes {
        let label = route.label();
        let paths = match route.paths {
            Some(paths) => paths,
            // An optional catch-all is served at a URL with no parameter
            // too, which needs no declaration.
            None => {
                let (dynamic, fixed): (Vec<&str>, Vec<&str>) = route
                    .patterns
                    .iter()
                    .partition(|pattern| pattern.contains('{'));
                report.skipped.push(StaticExportSkip {
                    path: dynamic.join(" | "),
                    reason: "dynamic route has no `static_paths()` declaration".to_string(),
                });
                fixed.into_iter().map(str::to_string).collect()
            }
        };

        for path in paths {
            if !route
                .patterns
                .iter()
                .any(|pattern| matches_route(pattern, &path))
            {
                report.skipped.push(StaticExportSkip {
                    path,
                    reason: format!("does not match route {label}"),
                });
                continue;
            }
            let relative = match output_path(&path) {
                Ok(relative) => relative,
                Err(reason) => {
                    report.skipped.push(StaticExportSkip { path, reason });
                    continue;
                }
            };
            if !written.insert(relative.clone()) {
                report.skipped.push(StaticExportSkip {
                    path,
                    reason: "another route already writes the same output file".to_string(),
                });
                continue;
            }

            let request = match Request::builder()
                .uri(&path)
                .header(header::HOST, "rahti-static.local")
                .body(Body::empty())
            {
                Ok(request) => request,
                Err(error) => {
                    report.skipped.push(StaticExportSkip {
                        path,
                        reason: format!("is not a valid request URI: {error}"),
                    });
                    continue;
                }
            };
            let response = router.clone().oneshot(request).await.map_err(|never| {
                StaticExportError(format!("the application router failed: {never}"))
            })?;

            if response.status().is_redirection() {
                let status = response.status().as_u16();
                let Some(target) = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_string)
                else {
                    report.skipped.push(StaticExportSkip {
                        path,
                        reason: format!("returned HTTP {status} with no readable Location header"),
                    });
                    continue;
                };
                // The session guard's answer, not the page's: the page was
                // never rendered, and a file host has no session to give it.
                if auth.is_private_route(&path) {
                    report.skipped.push(StaticExportSkip {
                        path,
                        reason: format!(
                            "is a private route: without a session it redirects (HTTP {status}) \
                             to {target}, and a static export has no session"
                        ),
                    });
                    continue;
                }
                redirects.push((
                    relative,
                    StaticExportRedirect {
                        path,
                        status,
                        target,
                    },
                ));
                continue;
            }
            if response.status() != StatusCode::OK {
                report.skipped.push(StaticExportSkip {
                    path,
                    reason: format!("returned HTTP {}", response.status()),
                });
                continue;
            }
            let html_response = response
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.starts_with("text/html"));
            if !html_response {
                report.skipped.push(StaticExportSkip {
                    path,
                    reason: "returned a non-HTML response".to_string(),
                });
                continue;
            }

            let bytes = match to_bytes(response.into_body(), MAX_PAGE_BYTES).await {
                Ok(bytes) => bytes,
                Err(error) => {
                    report.skipped.push(StaticExportSkip {
                        path,
                        reason: format!("response exceeded the static page limit: {error}"),
                    });
                    continue;
                }
            };
            let html = match String::from_utf8(bytes.into()) {
                Ok(html) => html,
                Err(error) => {
                    report.skipped.push(StaticExportSkip {
                        path,
                        reason: format!("response was not UTF-8: {error}"),
                    });
                    continue;
                }
            };
            if uses_runtime_backend(&html) {
                report.runtime_dependencies.push(path.clone());
            }

            write_page(&output_dir.join(&relative), &html)?;
            pages.insert(relative);
            report.exported.push(path);
        }
    }

    // A redirect to a redirect is written once the one it names is: each
    // pass settles the redirects whose target the last pass wrote.
    loop {
        let (ready, waiting): (Vec<_>, Vec<_>) =
            redirects.into_iter().partition(|(_, redirect)| {
                redirect_file(&redirect.target).is_ok_and(|file| pages.contains(&file))
            });
        redirects = waiting;
        if ready.is_empty() {
            break;
        }
        for (relative, redirect) in ready {
            write_page(
                &output_dir.join(&relative),
                &redirect_document(&redirect.target),
            )?;
            pages.insert(relative);
            report.redirects.push(redirect);
        }
    }
    for (_, redirect) in redirects {
        let StaticExportRedirect {
            path,
            status,
            target,
        } = redirect;
        let why = match redirect_file(&target) {
            Ok(_) => "a page this export does not write".to_string(),
            Err(why) => why,
        };
        report.skipped.push(StaticExportSkip {
            path,
            reason: format!("redirects (HTTP {status}) to {target}, {why}"),
        });
    }

    Ok(report)
}

fn write_page(target: &Path, html: &str) -> Result<(), StaticExportError> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            StaticExportError(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    fs::write(target, html)
        .map_err(|error| StaticExportError(format!("cannot write {}: {error}", target.display())))
}

/// The output file of the page a `Location` names, or why it names none: only
/// a path on this site — `/en`, with or without a query or fragment — is a
/// page an export can have written.
fn redirect_file(target: &str) -> Result<PathBuf, String> {
    if !target.starts_with('/') || target.starts_with("//") || target.starts_with("/\\") {
        return Err("which is not a path on this site".to_string());
    }
    let path = target.split(['?', '#']).next().unwrap_or(target);
    output_path(path).map_err(|_| "a path this export cannot write".to_string())
}

/// The page written where a redirect was answered: a file host sends no
/// `Location`, so the document itself sends the browser on, names the target
/// as the canonical URL, and links it for a reader whose browser does not
/// follow.
fn redirect_document(target: &str) -> String {
    let mut url = String::new();
    crate::html::escape_attr_into(target, &mut url);
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <title>Redirecting to {url}</title>\n\
         <meta http-equiv=\"refresh\" content=\"0; url={url}\">\n\
         <link rel=\"canonical\" href=\"{url}\">\n</head>\n<body>\n\
         <p><a href=\"{url}\">{url}</a></p>\n</body>\n</html>\n"
    )
}

fn absolute(path: &Path) -> Result<PathBuf, StaticExportError> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| {
                StaticExportError(format!("cannot read the working directory: {error}"))
            })?
            .join(path)
    };
    Ok(normalize(path))
}

fn normalize(path: PathBuf) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn guard_output(public: &Path, output: &Path) -> Result<(), StaticExportError> {
    let cwd = absolute(Path::new("."))?;
    if output == cwd || output.parent().is_none() {
        return Err(StaticExportError(
            "the static output must be a dedicated directory, not the project or filesystem root"
                .to_string(),
        ));
    }
    if output.starts_with(public) || public.starts_with(output) {
        return Err(StaticExportError(format!(
            "the static output `{}` and public directory `{}` cannot contain one another",
            output.display(),
            public.display()
        )));
    }
    Ok(())
}

fn prepare_output(output: &Path) -> Result<(), StaticExportError> {
    if !output.exists() {
        fs::create_dir_all(output).map_err(|error| {
            StaticExportError(format!("cannot create {}: {error}", output.display()))
        })?;
    }
    if !output.is_dir() {
        return Err(StaticExportError(format!(
            "static output {} is not a directory",
            output.display()
        )));
    }

    let marker = output.join(OUTPUT_MARKER);
    let entries: Vec<_> = fs::read_dir(output)
        .map_err(|error| StaticExportError(format!("cannot read {}: {error}", output.display())))?
        .collect::<Result<_, _>>()
        .map_err(|error| StaticExportError(format!("cannot read {}: {error}", output.display())))?;
    if !entries.is_empty() && !marker.is_file() {
        return Err(StaticExportError(format!(
            "refusing to clear non-empty {} because it was not created by Rahti",
            output.display()
        )));
    }
    for entry in entries {
        let path = entry.path();
        if path == marker {
            continue;
        }
        let result = if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        result.map_err(|error| {
            StaticExportError(format!("cannot clear {}: {error}", path.display()))
        })?;
    }
    fs::write(marker, "Owned by `cargo rahti build --static`.\n")
        .map_err(|error| StaticExportError(format!("cannot mark {}: {error}", output.display())))
}

/// The client registry every page's `main.js` imports — each binding, handler
/// and component script, compiled ahead of time — at the path the router
/// serves it from.
fn write_client_registry(output: &Path) -> Result<usize, StaticExportError> {
    let path = output.join(crate::client::PATH.trim_start_matches('/'));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            StaticExportError(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    fs::write(&path, &crate::client::module().source)
        .map_err(|error| StaticExportError(format!("cannot write {}: {error}", path.display())))?;
    Ok(1)
}

fn copy_public(source: &Path, target: &Path) -> Result<usize, StaticExportError> {
    let mut count = 0;
    for entry in fs::read_dir(source)
        .map_err(|error| StaticExportError(format!("cannot read {}: {error}", source.display())))?
    {
        let entry = entry.map_err(|error| {
            StaticExportError(format!("cannot read {}: {error}", source.display()))
        })?;
        let kind = entry.file_type().map_err(|error| {
            StaticExportError(format!(
                "cannot inspect {}: {error}",
                entry.path().display()
            ))
        })?;
        if kind.is_symlink() {
            return Err(StaticExportError(format!(
                "public asset {} is a symlink; static export does not follow links",
                entry.path().display()
            )));
        }
        let destination = target.join(entry.file_name());
        if kind.is_dir() {
            fs::create_dir_all(&destination).map_err(|error| {
                StaticExportError(format!("cannot create {}: {error}", destination.display()))
            })?;
            count += copy_public(&entry.path(), &destination)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &destination).map_err(|error| {
                StaticExportError(format!("cannot copy {}: {error}", entry.path().display()))
            })?;
            count += 1;
        }
    }
    Ok(count)
}

fn output_path(url: &str) -> Result<PathBuf, String> {
    if !url.starts_with('/') || url.contains('?') || url.contains('#') {
        return Err(
            "static paths must start with `/` and contain no query or fragment".to_string(),
        );
    }
    let mut relative = PathBuf::new();
    for segment in url.split('/').filter(|segment| !segment.is_empty()) {
        if matches!(segment, "." | "..")
            || segment.chars().any(|ch| {
                ch == '\0' || ch == '\\' || matches!(ch, ':' | '*' | '"' | '<' | '>' | '|')
            })
        {
            return Err(format!("path segment `{segment}` cannot be written safely"));
        }
        relative.push(segment);
    }
    relative.push("index.html");
    Ok(relative)
}

fn matches_route(pattern: &str, path: &str) -> bool {
    let patterns: Vec<_> = pattern.split('/').filter(|part| !part.is_empty()).collect();
    let paths: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    let mut at = 0;
    for pattern in patterns {
        if pattern.starts_with("{*") && pattern.ends_with('}') {
            return at < paths.len();
        }
        let Some(path) = paths.get(at) else {
            return false;
        };
        if !(pattern.starts_with('{') && pattern.ends_with('}')) && pattern != *path {
            return false;
        }
        at += 1;
    }
    at == paths.len()
}

/// Whether a page calls the server from the browser: in a template its
/// description holds (a handler), or in a script one of them names, whose
/// code is in the client registry rather than the page. A template is a JSON
/// string there, so a `pp-script` key is written between escaped quotes.
fn uses_runtime_backend(html: &str) -> bool {
    let calls_server = |code: &str| {
        ["pp.rpc(", "pp.socket(", "/__pulsepoint/ws"]
            .iter()
            .any(|needle| code.contains(needle))
    };
    calls_server(html)
        || script_keys(html)
            .filter_map(crate::client::script)
            .any(calls_server)
}

/// Each `pp-script` key a document names, in markup or in a template its
/// description holds as a JSON string.
fn script_keys(html: &str) -> impl Iterator<Item = &str> {
    html.split("pp-script=").skip(1).filter_map(|rest| {
        let rest = rest.strip_prefix('\\').unwrap_or(rest);
        rest.strip_prefix('"')?.split(['"', '\\']).next()
    })
}

#[cfg(test)]
#[path = "tests/static_export.rs"]
mod tests;

/// Plain asset paths for as long as an export renders, restored on every way
/// out of it.
struct PlainAssets;

impl PlainAssets {
    fn hold() -> Self {
        crate::assets::exporting(true);
        Self
    }
}

impl Drop for PlainAssets {
    fn drop(&mut self) {
        crate::assets::exporting(false);
    }
}
