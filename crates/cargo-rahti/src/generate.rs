//! `cargo rahti generate` — add framework-shaped code to a project.
//!
//! Generators exist so the conventions are not something to remember: a job
//! comes out in the file the build reads, in the shape `#[job]` accepts, with
//! the module declared and the workers started. Each one is additive and
//! refuses rather than overwrites.

use crate::templates;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const JOBS_FILE: &str = "src/jobs.rs";
const JOBS_DIR: &str = "src/jobs";
const LIB_FILE: &str = "src/lib.rs";
const STORE_FILE: &str = "src/job_store.rs";
const SESSION_STORE_FILE: &str = "src/session_store.rs";
const AUTH_FILE: &str = "src/auth.rs";
/// The line that turns recorded sessions on, as it is written into an
/// `AuthSettings { … }` literal.
const SESSIONS_FIELD: &str =
    "sessions: Some(std::sync::Arc::new(crate::session_store::SeaSessionStore)),";
const JOBS_HEADER: &str = r#"//! Background jobs: work that runs after the response, with retries.
//!
//! A `#[job]` here is reached from anywhere as
//! `crate::jobs::name::enqueue(arguments).await`. Every retryable job runs more
//! than once, so write it to be idempotent. See
//! docs/conventions/background-jobs.md.

use rahti::job;
use rahti::jobs::JobError;
"#;

/// What `generate` can write, printed by `--help` and by a call it cannot read.
pub(crate) const USAGE: &str = "\
cargo rahti generate <what>

    job <name> [--params name:Type,...]
                       Add a #[job] to src/jobs.rs.
    job-store          Keep jobs and schedule marks in the application's database.
    session-store      Record each session as a row, so sessions can be revoked.
    native-routes      Start a route tree, with its own root layout, for each
                       native package (src/app/android/, src/app/desktop/).

    -h, --help         Print this message.
";

pub fn run(args: &[&str]) -> Result<(), String> {
    if matches!(args, [] | ["help" | "--help" | "-h", ..]) {
        print!("{USAGE}");
        return Ok(());
    }
    let root = std::env::current_dir().map_err(|error| error.to_string())?;
    if !root.join("rahti.config.json").is_file() {
        return Err("this is not a Rahti project: rahti.config.json is missing".to_string());
    }
    match args {
        ["job", name, rest @ ..] => job(&root, name, rest),
        ["job-store"] => job_store(&root),
        ["session-store"] => session_store(&root),
        ["native-routes"] => native_routes(&root),
        _ => Err(format!(
            "`cargo rahti generate {}` is not something generate writes.\n\n{USAGE}",
            args.join(" ")
        )),
    }
}

fn job(root: &Path, name: &str, args: &[&str]) -> Result<(), String> {
    check_identifier(name)?;
    let params = match args {
        [] => Vec::new(),
        ["--params", list] => parse_params(list)?,
        [other, ..] => return Err(format!("unknown option `{other}`")),
    };

    if root.join(JOBS_DIR).is_dir() && !root.join(JOBS_FILE).is_file() {
        return Err(format!(
            "this project keeps its jobs under {JOBS_DIR}/. Add `{name}` to the file it \
             belongs in."
        ));
    }

    let path = root.join(JOBS_FILE);
    let existing = fs::read_to_string(&path).unwrap_or_default();
    if defines(&existing, name) {
        return Err(format!("{JOBS_FILE} already defines `{name}`"));
    }

    let mut source = if existing.is_empty() {
        JOBS_HEADER.to_string()
    } else {
        existing
    };
    source.push_str(&job_source(name, &params));
    fs::write(&path, source).map_err(|error| error.to_string())?;
    println!("wrote {JOBS_FILE}: `{name}`");

    amend_lib(root, |lib| with_module(lib, "jobs", "Background jobs."))?;
    amend_lib(root, with_install)?;

    let arguments = params
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    println!("Enqueue it with `crate::jobs::{name}::enqueue({arguments}).await?`.");
    println!("Run `cargo check`, then read its entry under `jobs` in .rahti/manifest.json.");
    Ok(())
}

/// `rahti.config.json`, of a project that has a database to keep a store in.
fn database_config(root: &Path) -> Result<Value, String> {
    let config: Value = fs::read_to_string(root.join("rahti.config.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .ok_or("cannot read rahti.config.json")?;
    if !config.get("db").is_some_and(Value::is_object) {
        return Err(
            "this project has no database. Add one with `cargo rahti upgrade --db`, then \
             run this again."
                .to_string(),
        );
    }
    Ok(config)
}

fn session_store(root: &Path) -> Result<(), String> {
    let config = database_config(root)?;
    let models = db_dir(&config, "models", "src/models");
    let migrations = db_dir(&config, "migrations", "src/migrations");
    let model = format!("{models}/session.rs");
    let (year, month, day) = civil_date(now_seconds());
    let migration = format!("{migrations}/m{year:04}{month:02}{day:02}_000003_create_session.rs");
    for dir in [&migrations, &models] {
        fs::create_dir_all(root.join(dir)).map_err(|error| error.to_string())?;
    }

    let files = [
        (SESSION_STORE_FILE, templates::SESSION_STORE_RS),
        (model.as_str(), templates::MODEL_SESSION_RS),
        (migration.as_str(), templates::MIGRATION_SESSION),
    ];
    if let Some((path, _)) = files.iter().find(|(path, _)| root.join(path).exists()) {
        return Err(format!("{path} already exists"));
    }
    for (path, contents) in files {
        fs::write(root.join(path), contents).map_err(|error| error.to_string())?;
        println!("wrote {path}");
    }

    amend_lib(root, |lib| {
        with_module(
            lib,
            "session_store",
            "Recorded sessions, which is what makes them revocable.",
        )
    })?;

    let auth = root.join(AUTH_FILE);
    let installed = match fs::read_to_string(&auth).ok().as_deref().map(with_sessions) {
        Some(Some(amended)) => {
            fs::write(&auth, amended).map_err(|error| error.to_string())?;
            println!("changed {AUTH_FILE}: the auth settings now record sessions");
            true
        }
        _ => false,
    };
    if !installed {
        println!("Turn it on in the `AuthSettings` your application installs:");
        println!("    {SESSIONS_FIELD}");
    }
    println!(
        "Apply the new migration with `db::migrate()`, and add a test that calls \
         `rahti::auth::conformance(&crate::session_store::SeaSessionStore).await`."
    );
    println!(
        "Sign in with `rahti::auth::sign_in_as(account.id, &account)` so that \
         `rahti::auth::revoke_sessions(account.id.to_string())` can sign that account out \
         everywhere. Sessions signed before this change are refused: everyone signs in again."
    );
    Ok(())
}

/// Add the session store to the first `AuthSettings` literal that takes its
/// remaining fields from the environment, unless one names `sessions`
/// already. `None` when there is nothing this can safely change.
pub(crate) fn with_sessions(auth: &str) -> Option<String> {
    if auth
        .lines()
        .any(|line| line.trim_start().starts_with("sessions:"))
    {
        return None;
    }
    let line = auth
        .lines()
        .find(|line| line.trim() == "..AuthSettings::from_env()")?;
    let indent = &line[..line.len() - line.trim_start().len()];
    Some(auth.replacen(
        line,
        &format!(
            "{indent}// Recorded in the database, so a session can be revoked.\n\
             {indent}{SESSIONS_FIELD}\n{line}"
        ),
        1,
    ))
}

fn job_store(root: &Path) -> Result<(), String> {
    let config = database_config(root)?;

    if root.join(STORE_FILE).exists() {
        return Err(format!("{STORE_FILE} already exists"));
    }
    // The directories the build wires up, which `db.models` and
    // `db.migrations` may have moved.
    let models = db_dir(&config, "models", "src/models");
    let migrations = db_dir(&config, "migrations", "src/migrations");
    let model = format!("{models}/job.rs");
    let schedule_model = format!("{models}/job_schedule.rs");

    let (year, month, day) = civil_date(now_seconds());
    let dated = format!("{migrations}/m{year:04}{month:02}{day:02}");
    let migration = format!("{dated}_000001_create_job.rs");
    let schedule_migration = format!("{dated}_000002_create_job_schedule.rs");
    // A project with a database and no table yet has neither directory until
    // its first build; the job table may be the first one.
    for dir in [&migrations, &models] {
        fs::create_dir_all(root.join(dir)).map_err(|error| error.to_string())?;
    }
    let files = [
        (STORE_FILE, templates::JOB_STORE_RS),
        (model.as_str(), templates::MODEL_JOB_RS),
        (schedule_model.as_str(), templates::MODEL_JOB_SCHEDULE_RS),
        (migration.as_str(), templates::MIGRATION_JOB),
        (
            schedule_migration.as_str(),
            templates::MIGRATION_JOB_SCHEDULE,
        ),
    ];
    // Nothing is written unless everything can be: a half-written store
    // would compile against a table it has no migration for.
    if let Some((path, _)) = files.iter().find(|(path, _)| root.join(path).exists()) {
        return Err(format!("{path} already exists"));
    }

    for (path, contents) in files {
        fs::write(root.join(path), contents).map_err(|error| error.to_string())?;
        println!("wrote {path}");
    }

    amend_lib(root, |lib| {
        with_module(lib, "job_store", "Durable storage for background jobs.")
    })?;
    amend_lib(root, with_install)?;
    amend_lib(root, with_store)?;

    println!("Accepted jobs and schedule marks now live in the application's database.");
    println!(
        "Apply the new migrations with `db::migrate()` before you deploy code that uses the \
         store. Until they are applied the queue runs in memory, logs one warning, and \
         `/ready` reports `job-store` as failed; add `.require_store()` to refuse to start \
         instead."
    );
    println!(
        "Add a test that calls \
         `rahti::jobs::conformance(&crate::job_store::SeaJobStore).await`."
    );
    println!(
        "To enqueue inside a transaction, call \
         `crate::job_store::enqueue_in(&txn, crate::jobs::name::request(arguments)?)`."
    );
    Ok(())
}

/// `db.models` or `db.migrations`, read the way the build reads it: the
/// configured directory without a trailing slash, or the default.
pub(crate) fn db_dir(config: &Value, key: &str, default: &str) -> String {
    config["db"][key]
        .as_str()
        .unwrap_or(default)
        .trim_end_matches('/')
        .to_string()
}

fn amend_lib(root: &Path, amend: impl Fn(&str) -> Option<String>) -> Result<(), String> {
    let path = root.join(LIB_FILE);
    let lib =
        fs::read_to_string(&path).map_err(|error| format!("cannot read {LIB_FILE}: {error}"))?;
    if let Some(amended) = amend(&lib) {
        fs::write(&path, amended).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Declare `module` after `pub mod routes;`, unless it is declared already.
pub(crate) fn with_module(lib: &str, module: &str, doc: &str) -> Option<String> {
    let declared = lib.lines().any(|line| {
        let line = line.trim();
        line == format!("mod {module};") || line == format!("pub mod {module};")
    });
    if declared {
        return None;
    }
    let anchor = "pub mod routes;\n";
    let declaration = format!("{anchor}\n/// {doc}\npub mod {module};\n");
    if lib.contains(anchor) {
        return Some(lib.replacen(anchor, &declaration, 1));
    }
    Some(format!("{lib}\n/// {doc}\npub mod {module};\n"))
}

/// Start the queue before the router, unless the project already does.
pub(crate) fn with_install(lib: &str) -> Option<String> {
    if lib.contains("Jobs::new()") {
        return None;
    }
    let anchor = "    Ok(ApplicationRuntime {";
    lib.contains(anchor)
        .then(|| lib.replacen(anchor, &format!("{}\n{anchor}", templates::INSTALL_JOBS), 1))
}

/// Point the queue at the database, unless it has a store already, and
/// install it checked: a store whose tables are not migrated yet runs the
/// queue in memory with one warning instead of failing every poll.
pub(crate) fn with_store(lib: &str) -> Option<String> {
    if lib.contains(".store(") {
        return None;
    }
    let (before, after) = lib.split_at(lib.find("Jobs::new()")?);
    let after = after.replacen(
        "Jobs::new()",
        "Jobs::new()\n        .store(job_store::SeaJobStore)",
        1,
    );
    let after = after.replacen(".install()", CHECKED_INSTALL, 1);
    Some(format!("{before}{after}"))
}

/// `initialize_application` is async and returns a `StartupError`, so the
/// checked install fits there; it errs only after `.require_store()`.
const CHECKED_INSTALL: &str = "\n        .install_checked()\n        .await\n        \
     .map_err(|error| StartupError::new(\"jobs\", error.to_string()))?";

pub(crate) fn defines(source: &str, name: &str) -> bool {
    source.lines().any(|line| {
        line.trim_start()
            .strip_prefix("pub ")
            .unwrap_or(line.trim_start())
            .strip_prefix("async fn ")
            .and_then(|rest| rest.strip_prefix(name))
            .is_some_and(|rest| rest.starts_with('('))
    })
}

pub(crate) fn job_source(name: &str, params: &[(String, String)]) -> String {
    let signature = params
        .iter()
        .map(|(name, ty)| format!("{name}: {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let unused = params
        .iter()
        .map(|(name, _)| format!("{name},"))
        .collect::<String>();
    let body = if params.is_empty() {
        String::new()
    } else {
        format!("    let _ = ({unused});\n")
    };
    format!(
        "\n#[job]\npub async fn {name}({signature}) -> Result<(), JobError> {{\n{body}    \
         Ok(())\n}}\n"
    )
}

/// `order_id:i64,note:Option<String>`. A parameter with no type is a `String`,
/// and a comma inside a type's brackets does not end it.
pub(crate) fn parse_params(list: &str) -> Result<Vec<(String, String)>, String> {
    let mut params = Vec::new();
    for item in split_top_level(list) {
        let (name, ty) = item
            .split_once(':')
            .map_or((item.trim(), "String"), |(name, ty)| {
                (name.trim(), ty.trim())
            });
        check_identifier(name)?;
        if ty.is_empty() {
            return Err(format!("parameter `{name}` has an empty type"));
        }
        if ty.starts_with('&') {
            return Err(format!(
                "parameter `{name}` is borrowed, and a job argument is rebuilt from a \
                 stored payload: take it by value"
            ));
        }
        params.push((name.to_string(), ty.to_string()));
    }
    Ok(params)
}

fn split_top_level(list: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let (mut depth, mut start) = (0, 0);
    for (at, character) in list.char_indices() {
        match character {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                items.push(&list[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    items.push(&list[start..]);
    items
        .into_iter()
        .filter(|item| !item.trim().is_empty())
        .collect()
}

pub(crate) fn check_identifier(name: &str) -> Result<(), String> {
    const KEYWORDS: [&str; 40] = [
        "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
        "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
        "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
        "true", "type", "unsafe", "use", "where", "while", "abstract", "yield",
    ];
    let mut characters = name.chars();
    let starts_well = characters
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first == '_');
    let valid = starts_well
        && characters.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && name != "_"
        && !KEYWORDS.contains(&name);
    if valid {
        Ok(())
    } else {
        Err(format!(
            "`{name}` is not a usable name: use snake_case, and not a Rust keyword"
        ))
    }
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// The UTC calendar date of a Unix time, which names a migration. Days from
/// civil, inverted: a dependency for one filename would be a poor trade.
pub(crate) fn civil_date(seconds: i64) -> (i64, u32, u32) {
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

// ---------------------------------------------------------- native routes

/// One platform's route tree: the folder, what it is called, what its pages
/// are for, and the stylesheet that makes them look and feel like the
/// platform rather than like a web page.
struct NativeTree {
    folder: &'static str,
    package: &'static str,
    title: &'static str,
    brief: &'static str,
    stylesheet: &'static str,
}

/// The trees a native package opens on, by the names `cargo rahti native`
/// looks for: `start.android` is `/android` and `start.windows` is
/// `/desktop`.
const NATIVE_TREES: [NativeTree; 2] = [
    NativeTree {
        folder: "android",
        package: "Android",
        title: "Android",
        brief: "/// Everything under this folder is an Android application, not a web page:\n\
                /// it looks, feels and behaves like one. One job per screen, bottom navigation,\n\
                /// sheets rather than dialogs, large touch targets, press feedback rather than\n\
                /// hover, the system Back button, pull to refresh on lists. Its native defaults\n\
                /// are in /css/android.css, linked below.",
        stylesheet: ANDROID_CSS,
    },
    NativeTree {
        folder: "desktop",
        package: "Windows",
        title: "Desktop",
        brief: "/// Everything under this folder is a Windows application, not a web page: it\n\
                /// looks, feels and behaves like one. Dense tables, several panes, a sidebar or\n\
                /// a menu bar, context menus of its own, keyboard shortcuts, the pointer rather\n\
                /// than the hand over controls. Its native defaults are in /css/desktop.css,\n\
                /// linked below.",
        stylesheet: DESKTOP_CSS,
    },
];

/// What a root layout's `<head>` holds when the project's own cannot be read.
const DEFAULT_HEAD: &str = r#"<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0" />
<link rel="icon" href="/favicon.ico" type="image/x-icon" />
<link href=@{rahti::asset("/css/styles.css")} rel="stylesheet" />
<script type="module" src=@{rahti::asset("/js/main.js")}></script>"#;

/// The Android tree's look and feel, written once to `public/css/android.css`.
const ANDROID_CSS: &str = r#"/* The Android package's native look and feel, for every page under /android.
 * Its root layout links this after the project's own stylesheet. It is yours:
 * `cargo rahti generate native-routes` writes it once and never again.
 * See "Make it feel native" in docs/conventions/native-packaging.md.
 */

:root {
  /* The system's light or dark, for the page and for the WebView's own
     controls: form fields, scrollbars, pickers. */
  color-scheme: light dark;
  /* The platform's typeface, not the website's. */
  font-family: system-ui, sans-serif;
  /* No grey flash on every tap. A pressed control answers with :active. */
  -webkit-tap-highlight-color: transparent;
}

body {
  /* Labels, buttons, bars and lists are not text to select: a long press on
     them selects nothing. Content a reader may copy opts back in with
     `user-select: text` (Tailwind: `select-text`). */
  -webkit-user-select: none;
  user-select: none;
  /* A tap is a tap, with no wait for a double tap. */
  touch-action: manipulation;
}

input,
textarea,
select,
[contenteditable] {
  -webkit-user-select: text;
  user-select: text;
}

/* A long press does not pick up a link or an image. */
a,
img {
  -webkit-user-drag: none;
}

/* A finger has no hover. Tailwind's `hover:` already applies only where a
   pointer can hover; a hover rule written here goes inside
   `@media (hover: hover) { … }`, and a tap answers with `:active`. */
"#;

/// The desktop tree's look and feel, written once to `public/css/desktop.css`.
const DESKTOP_CSS: &str = r#"/* The Windows package's native look and feel, for every page under /desktop.
 * Its root layout links this after the project's own stylesheet. It is yours:
 * `cargo rahti generate native-routes` writes it once and never again.
 * See "Make it feel native" in docs/conventions/native-packaging.md.
 */

:root {
  /* The system's light or dark, for the page and for the WebView's own
     controls: form fields, scrollbars, pickers. */
  color-scheme: light dark;
  /* The platform's typeface (Segoe UI on Windows), not the website's. */
  font-family: system-ui, sans-serif;
}

body {
  /* Labels, buttons, toolbars and lists are not text to select, and the
     pointer over them is the arrow, not the text cursor. Content a reader
     may copy opts back in with `user-select: text` (Tailwind:
     `select-text`). */
  -webkit-user-select: none;
  user-select: none;
  cursor: default;
}

input,
textarea,
select,
[contenteditable] {
  -webkit-user-select: text;
  user-select: text;
}

/* A drag does not pick up a link or an image. */
a,
img {
  -webkit-user-drag: none;
}
"#;

const NATIVE_LAYOUT: &str = r#"use crate::rahti::{Html, html};

/// The root layout of the __PACKAGE__ package's own pages.
///
/// The package opens on `/__FOLDER__` — `start` in rahti.native.json, set by
/// `cargo rahti native init` once this tree has a page.
__BRIEF__
/// The website is the rest of the app directory, and is not this.
///
/// The marker ends layout inheritance here, so the website's root layout, with
/// its header and footer, is not wrapped around these pages. Navigating between
/// this tree and another is a full page load; inside it, it is not.
///
/// Pages and layouts live here. Logic does not: RPCs, queries and validation
/// are written once, where every tree can import them. See
/// docs/conventions/native-packaging.md.
pub const ROOT_LAYOUT: bool = true;

pub fn layout(children: Html) -> Html {
    html! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
__HEAD__
            </head>
            <body>
                @{children}
            </body>
        </html>
    }
}
"#;

const NATIVE_PAGE: &str = r#"use crate::rahti::{Html, html};

/// The first screen of the __PACKAGE__ package: `/__FOLDER__`.
///
/// A screen for this platform goes in this folder and nowhere else, and links
/// stay under `/__FOLDER__`. The same router answers a browser here too, so
/// what somebody may see is decided by the session, not by the path.
pub async fn page() -> Html {
    html! {
        <section class="__SECTION__">
            <h1 class="__HEADING__">"__TITLE__"</h1>
            <p class="__LEDE__">"Edit __PATH__ and reload."</p>
        </section>
    }
}
"#;

/// `cargo rahti generate native-routes`: a route tree for each native
/// package, beside the website's.
///
/// A phone and a desktop are different products of one application, and one
/// page tree that reshapes itself for both serves neither. So each gets a
/// folder with a root layout of its own. Only a tree that is not there is
/// written: one with a page or a layout already is somebody's.
fn native_routes(root: &Path) -> Result<(), String> {
    let config: Value = fs::read_to_string(root.join("rahti.config.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    let app = config
        .pointer("/app/dir")
        .and_then(Value::as_str)
        .unwrap_or("src/app")
        .trim_end_matches('/');
    let tailwind = config.pointer("/css/engine").and_then(Value::as_str) == Some("tailwind");
    let public = config
        .pointer("/app/public")
        .and_then(Value::as_str)
        .unwrap_or("public")
        .trim_end_matches('/');

    // The stylesheet and the runtime entry are the project's, so they are
    // taken from the layout that already loads them.
    let head = fs::read_to_string(root.join(app).join("layout.rs"))
        .ok()
        .and_then(|layout| document_head(&layout))
        .unwrap_or_else(|| DEFAULT_HEAD.to_string());
    let head = head
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                String::new()
            } else {
                format!("                {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    let (section, heading, lede) = if tailwind {
        (
            "mx-auto w-full max-w-2xl px-6 py-16",
            "text-3xl font-bold tracking-tight text-gray-900 dark:text-gray-50",
            "mt-3 text-sm text-gray-600 dark:text-gray-400",
        )
    } else {
        ("page", "title", "lede")
    };

    let mut wrote = 0;
    for tree in &NATIVE_TREES {
        let folder = format!("{app}/{}", tree.folder);
        let dir = root.join(&folder);
        if dir.join("page.rs").is_file() || dir.join("layout.rs").is_file() {
            println!("kept {folder}/: it already has a page or a layout");
            continue;
        }
        fs::create_dir_all(&dir).map_err(|error| error.to_string())?;

        // The tree's own stylesheet comes last, so its platform defaults
        // stand over the website's.
        let stylesheet = format!("/css/{}.css", tree.folder);
        let head = format!(
            "{head}\n                <link href=@{{rahti::asset(\"{stylesheet}\")}} rel=\"stylesheet\" />"
        );
        let fill = |template: &str| {
            template
                .replace("__HEAD__", &head)
                .replace("__BRIEF__", tree.brief)
                .replace("__PACKAGE__", tree.package)
                .replace("__FOLDER__", tree.folder)
                .replace("__TITLE__", tree.title)
                .replace("__SECTION__", section)
                .replace("__HEADING__", heading)
                .replace("__LEDE__", lede)
                .replace("__PATH__", &format!("{folder}/page.rs"))
        };
        for (file, template) in [("layout.rs", NATIVE_LAYOUT), ("page.rs", NATIVE_PAGE)] {
            fs::write(dir.join(file), fill(template)).map_err(|error| error.to_string())?;
            println!("wrote {folder}/{file}");
        }
        let css = root.join(public).join(stylesheet.trim_start_matches('/'));
        let css_path = format!("{public}{stylesheet}");
        if css.is_file() {
            println!("kept {css_path}: it is there already");
        } else {
            fs::create_dir_all(css.parent().expect("a css directory"))
                .map_err(|error| error.to_string())?;
            fs::write(&css, tree.stylesheet).map_err(|error| error.to_string())?;
            println!("wrote {css_path}");
        }
        wrote += 1;
    }

    if wrote == 0 {
        return Err(format!(
            "{app}/android/ and {app}/desktop/ are both there already, and a generator \
             does not overwrite"
        ));
    }

    println!("Run `cargo check`, then `cargo rahti native init`, which points each package");
    println!("at its tree. See docs/conventions/native-packaging.md.");
    Ok(())
}

/// The lines between `<head>` and `</head>` of a root layout, without their
/// indentation.
fn document_head(layout: &str) -> Option<String> {
    let lines: Vec<&str> = layout.lines().collect();
    let open = lines.iter().position(|line| line.trim() == "<head>")?;
    let close = open
        + lines[open..]
            .iter()
            .position(|line| line.trim() == "</head>")?;
    let inner = &lines[open + 1..close];
    let indent = inner
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()?;
    Some(
        inner
            .iter()
            .map(|line| line.get(indent..).unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[cfg(test)]
#[path = "tests/generate.rs"]
mod tests;
