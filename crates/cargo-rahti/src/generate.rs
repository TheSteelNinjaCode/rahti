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

    page <route> [--rpc <name>]
                       Add a page at a route, with an #[rpc] its form calls
                       and a test of both.
    component <Name> [--field]
                       Add a #[component] under src/components/. With
                       --field, one that wraps a native input: a label, the
                       input, an error, and the caller's value and change.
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
    let written = args.split_first().and_then(|(what, rest)| {
        let (_, write) = WRITES.iter().find(|(name, _)| name == what)?;
        write(&root, rest)
    });
    written.unwrap_or_else(|| {
        Err(format!(
            "`cargo rahti generate {}` is not something generate writes.\n\n{USAGE}",
            args.join(" ")
        ))
    })
}

/// One thing `generate` writes: the project and the arguments after its
/// name in, and `None` when those arguments are not ones it reads.
type Write = fn(&Path, &[&str]) -> Option<Result<(), String>>;

/// Everything `generate` writes, by the name it is asked for. `run` writes
/// from this table and from nowhere else, and a test holds both usage texts
/// to it.
pub(crate) const WRITES: &[(&str, Write)] = &[
    ("page", |root, args| match args {
        [route, rest @ ..] => Some(page(root, route, rest)),
        [] => None,
    }),
    ("component", |root, args| match args {
        [name, rest @ ..] => Some(component(root, name, rest)),
        [] => None,
    }),
    ("job", |root, args| match args {
        [name, rest @ ..] => Some(job(root, name, rest)),
        [] => None,
    }),
    ("job-store", |root, args| {
        args.is_empty().then(|| job_store(root))
    }),
    ("session-store", |root, args| {
        args.is_empty().then(|| session_store(root))
    }),
    ("native-routes", |root, args| {
        args.is_empty().then(|| native_routes(root))
    }),
];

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
<link href={pp.props.styles} rel="stylesheet" />
<script type="module" src={pp.props.mainJs}></script>"#;

/// The `let`s [`DEFAULT_HEAD`] reads.
const DEFAULT_HEAD_LETS: &str = r#"let styles = rahti::asset("/css/styles.css");
let main_js = rahti::asset("/js/main.js");"#;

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
__LETS__
    html! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
__HEAD__
            </head>
            <body>
                {pp.props.children}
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
    // taken from the layout that already loads them, with the `let`s its
    // head reads.
    let (head, lets) = fs::read_to_string(root.join(app).join("layout.rs"))
        .ok()
        .and_then(|layout| {
            let head = document_head(&layout)?;
            let lets = head_lets(&layout, &head)?;
            Some((head, lets))
        })
        .unwrap_or_else(|| (DEFAULT_HEAD.to_string(), DEFAULT_HEAD_LETS.to_string()));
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
            "{head}\n                <link href={{pp.props.platformStyles}} rel=\"stylesheet\" />"
        );
        let lets = format!("{lets}\nlet platform_styles = rahti::asset(\"{stylesheet}\");")
            .lines()
            .map(|line| format!("    {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        let fill = |template: &str| {
            template
                .replace("__LETS__", &lets)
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

/// The `let`s of `layout` that bind each `pp.props` value `head` reads, one
/// statement a line, in the order written; `None` when one is not found
/// that way.
fn head_lets(layout: &str, head: &str) -> Option<String> {
    let mut wanted = Vec::new();
    for (at, _) in head.match_indices("pp.props.") {
        let name: String = head[at + "pp.props.".len()..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        // `mainJs` is the Rust `main_js`.
        let rust: String = name
            .chars()
            .flat_map(|c| {
                let lower = c.to_ascii_lowercase();
                (c.is_ascii_uppercase())
                    .then_some('_')
                    .into_iter()
                    .chain(std::iter::once(lower))
            })
            .collect();
        if !wanted.contains(&rust) {
            wanted.push(rust);
        }
    }
    let mut lets = Vec::new();
    for line in layout.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("let ") else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if wanted.contains(&name) && line.ends_with(';') {
            lets.push(line.to_string());
        }
    }
    (lets.len() == wanted.len()).then(|| lets.join("\n"))
}

// ---------------------------------------------------------------- page

/// One segment of a route as `generate page` reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Segment {
    /// `notes`: part of the URL.
    Static(String),
    /// `(admin)`: a directory that groups routes and adds nothing to the URL.
    Group(String),
    /// `[id]`: one path parameter.
    Dynamic(String),
}

/// A route as written, `/team/members` or `team/members`, as segments.
pub(crate) fn parse_route(route: &str) -> Result<Vec<Segment>, String> {
    let trimmed = route.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Err(
            "a route names where the page goes: `cargo rahti generate page /notes`. The \
             home page is the `page.rs` the project already has."
                .to_string(),
        );
    }
    let plain = |name: &str| {
        !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    };
    let mut segments = Vec::new();
    for part in trimmed.split('/') {
        let segment = if let Some(name) = part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
            plain(name).then(|| Segment::Group(name.to_string()))
        } else if let Some(name) = part.strip_prefix('[').and_then(|p| p.strip_suffix(']')) {
            if name.starts_with('.') || name.starts_with('[') {
                return Err(format!(
                    "`{part}` is a catch-all segment, which `generate page` does not write. \
                     Write that `page.rs` by hand: see \"Dynamic Routes\" in \
                     docs/conventions/routing.md."
                ));
            }
            (plain(name) && check_identifier(name).is_ok())
                .then(|| Segment::Dynamic(name.to_string()))
        } else if part.starts_with('_') {
            return Err(format!(
                "`{part}` starts with `_`, and the router ignores such a directory"
            ));
        } else {
            plain(part).then(|| Segment::Static(part.to_string()))
        };
        segments.push(segment.ok_or_else(|| {
            format!(
                "`{part}` is not a route segment: use lowercase letters, digits, `-` and `_`, \
                 `(group)` for a route group, or `[name]` for a path parameter"
            )
        })?);
    }
    if segments
        .iter()
        .filter(|segment| matches!(segment, Segment::Dynamic(_)))
        .count()
        > 1
    {
        return Err(
            "`generate page` writes a page with one path parameter. Write a page with several \
             by hand: see \"Dynamic Routes\" in docs/conventions/routing.md."
                .to_string(),
        );
    }
    if !segments
        .iter()
        .any(|segment| matches!(segment, Segment::Static(_)))
    {
        return Err(format!(
            "`{route}` has no plain segment to name the page after: write one, as in \
             `/notes/[id]`"
        ));
    }
    Ok(segments)
}

/// What a generated page is called in its files and its tests.
pub(crate) struct PageNames {
    /// The directory under the app directory: `team/members`.
    pub directory: String,
    /// The URL a test loads: `/team/members`, with `1` for a parameter.
    pub url: String,
    /// The URL as the router matches it: `/notes/{id}`.
    pub pattern: String,
    /// The heading: `Team members`.
    pub title: String,
    /// The test module: `team_members`.
    pub module: String,
    /// The path parameter, when the route has one.
    pub parameter: Option<String>,
}

pub(crate) fn page_names(segments: &[Segment]) -> PageNames {
    let mut directory = Vec::new();
    let mut url = String::new();
    let mut pattern = String::new();
    let mut words = Vec::new();
    let mut parameter = None;
    for segment in segments {
        match segment {
            Segment::Static(name) => {
                directory.push(name.clone());
                url.push_str(&format!("/{name}"));
                pattern.push_str(&format!("/{name}"));
                words.push(name.replace('-', "_"));
            }
            Segment::Group(name) => directory.push(format!("({name})")),
            Segment::Dynamic(name) => {
                directory.push(format!("[{name}]"));
                url.push_str("/1");
                pattern.push_str(&format!("/{{{name}}}"));
                parameter = Some(name.clone());
            }
        }
    }
    let module = words.join("_");
    let spoken = module.replace('_', " ");
    let mut title = String::new();
    let mut chars = spoken.chars();
    if let Some(first) = chars.next() {
        title.push(first.to_ascii_uppercase());
        title.push_str(chars.as_str());
    }
    PageNames {
        directory: directory.join("/"),
        url,
        pattern,
        title,
        module,
        parameter,
    }
}

/// `save_note` as a type's name: `SaveNote`.
fn pascal(name: &str) -> String {
    name.split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(chars).collect::<String>()
        })
        .collect()
}

/// The `page.rs` for a route, with the rpc its form calls when one is asked
/// for. Markup, script, and rpc are one file, the script needs no cast, and
/// both formatters leave it as written.
pub(crate) fn page_source(names: &PageNames, rpc: Option<&str>, tailwind: bool) -> String {
    let (section, heading, lede, button) = templates::starter_classes(tailwind);
    let field = if tailwind {
        "mt-6 block w-full rounded-lg border border-gray-300 px-3 py-2 text-sm"
    } else {
        "field"
    };
    let title = &names.title;
    let file = format!("{}/page.rs", names.directory);
    let pattern = &names.pattern;
    let (extract, signature, shown) = match &names.parameter {
        Some(name) => {
            // `user_id` is read as `pp.props.userId`.
            let mut browser = String::new();
            let mut upper = false;
            for c in name.chars() {
                match c {
                    '_' => upper = true,
                    c if upper => {
                        browser.push(c.to_ascii_uppercase());
                        upper = false;
                    }
                    c => browser.push(c),
                }
            }
            (
                "use axum::extract::Path;\n\n",
                format!("Path({name}): Path<String>"),
                format!("\n            <p class=\"{lede}\">{{pp.props.{browser}}}</p>"),
            )
        }
        None => ("", String::new(), String::new()),
    };

    let Some(rpc) = rpc else {
        return format!(
            r###"{extract}use crate::rahti::{{Html, html}};

/// `{file}` is the URL `{pattern}`.
pub async fn page({signature}) -> Html {{
    html! {{
        <section class="{section}">
            <h1 class="{heading}">"{title}"</h1>{shown}
        </section>
    }}
}}
"###
        );
    };

    let reply = format!("{}Reply", pascal(rpc));
    format!(
        r###"{extract}use crate::rahti::{{self, Html, Validator, html, rpc}};

/// What `{rpc}` answers. The script reads these fields off the result, and
/// `html!` refuses a field this struct does not have.
#[derive(serde::Serialize)]
pub struct {reply} {{
    pub message: String,
}}

/// `{file}` is the URL `{pattern}`.
pub async fn page({signature}) -> Html {{
    html! {{
        <section class="{section}">
            <h1 class="{heading}">"{title}"</h1>{shown}
            <form onsubmit={{send(event)}}>
                <input class="{field}" name="text" required />
                <button class="{button}" disabled={{sending}}>"Send"</button>
            </form>
            <p id="reply" class="{lede}">{{reply}}</p>
            <p class="{lede}" hidden={{!error}}>{{error}}</p>
            <script>r##"
                const [reply, setReply] = pp.state("");
                const [error, setError] = pp.state("");
                const [sending, setSending] = pp.state(false);

                async function send(event) {{
                    event.preventDefault();
                    const form = event.currentTarget;
                    setSending(true);
                    try {{
                        const answer = await pp.rpc("{rpc}", Object.fromEntries(new FormData(form)));
                        setReply(answer.message);
                        setError("");
                        form.reset();
                    }} catch (failure) {{
                        setError(failure.message);
                    }} finally {{
                        setSending(false);
                    }}
                }}
            "##</script>
        </section>
    }}
}}

/// Called by `pp.rpc("{rpc}", {{ text }})` above: it runs on the server, and
/// the call's keys are checked against these parameters at compile time.
/// Replace the body with the work.
#[rpc]
pub async fn {rpc}(text: String) -> rahti::Result<{reply}> {{
    let mut validator = Validator::new();
    validator.required("text", &text);
    validator.finish()?;

    Ok({reply} {{
        message: format!("Received: {{text}}"),
    }})
}}
"###
    )
}

/// The tests a generated page starts with: it renders, and its rpc answers
/// and refuses what it cannot read.
pub(crate) fn page_tests_source(names: &PageNames, rpc: Option<&str>) -> String {
    let (url, title, module) = (&names.url, &names.title, &names.module);
    let mut out = format!(
        r###"use super::*;

/// `{url}` renders inside the root layout.
#[tokio::test]
async fn the_{module}_page_renders() {{
    let (status, body) = get("{url}").await;

    assert_eq!(status, StatusCode::OK, "{{body}}");
    assert!(body.contains("{title}"), "{{body}}");
}}
"###
    );
    if let Some(rpc) = rpc {
        out.push_str(&format!(
            r###"
/// `pp.rpc("{rpc}", {{ text }})` from that page, end to end.
#[tokio::test]
async fn the_{rpc}_rpc_answers() {{
    let (status, body) = rpc("{url}", "{rpc}", r#"{{"text":"hello"}}"#).await;

    assert_eq!(status, StatusCode::OK, "{{body}}");
    assert!(body.contains("Received: hello"), "{{body}}");
}}

/// A blank field fails validation with its name; a payload without the
/// field is malformed.
#[tokio::test]
async fn the_{rpc}_rpc_refuses_what_it_cannot_use() {{
    let (status, body) = rpc("{url}", "{rpc}", r#"{{"text":""}}"#).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{{body}}");
    assert!(body.contains("text"), "{{body}}");

    let (status, _) = rpc("{url}", "{rpc}", "{{}}").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}}
"###
        ));
    }
    out
}

/// `mod name;` added after the last module a test `mod.rs` declares.
pub(crate) fn with_test_module(tests: &str, module: &str) -> Option<String> {
    let line = format!("mod {module};");
    if tests.lines().any(|existing| existing.trim() == line) {
        return None;
    }
    let ending = if tests.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = tests.lines().collect();
    let declares = |existing: &str| {
        let existing = existing.trim();
        existing.starts_with("mod ") && existing.ends_with(';')
    };
    match lines.iter().rposition(|existing| declares(existing)) {
        // Into the last run of declarations, in the order rustfmt keeps a
        // run in, so the file is still formatted.
        Some(last) => {
            let mut at = last + 1;
            while at > 0 && declares(lines[at - 1]) && lines[at - 1].trim() > line.as_str() {
                at -= 1;
            }
            lines.insert(at, &line);
        }
        None => {
            lines.push("");
            lines.push(&line);
        }
    }
    let mut out = lines.join(ending);
    out.push_str(ending);
    Some(out)
}

const COMPONENTS_DIR: &str = "src/components";

/// `DateField` as the file and module it lives in: `date_field`.
pub(crate) fn snake(name: &str) -> String {
    let mut out = String::new();
    for (at, character) in name.chars().enumerate() {
        if character.is_ascii_uppercase() && at > 0 {
            out.push('_');
        }
        out.push(character.to_ascii_lowercase());
    }
    out
}

/// A component is called as a tag, and a tag that starts with a capital is
/// what `html!` reads as a component.
fn check_component_name(name: &str) -> Result<(), String> {
    let mut characters = name.chars();
    let valid = characters.next().is_some_and(|c| c.is_ascii_uppercase())
        && characters.all(|c| c.is_ascii_alphanumeric())
        && check_identifier(&snake(name)).is_ok();
    if valid {
        Ok(())
    } else {
        Err(format!(
            "`{name}` is not a component name: use PascalCase, as in `DateField`"
        ))
    }
}

/// A component file: typed props and children, or with `field` a native
/// input wrapped with its label and error. Both formatters leave it as
/// written, and its script type-checks.
pub(crate) fn component_source(name: &str, field: bool, tailwind: bool) -> String {
    if !field {
        let (section, heading) = if tailwind {
            (
                "rounded-lg border border-gray-200 p-4 dark:border-gray-800",
                "text-sm font-semibold text-gray-900 dark:text-gray-50",
            )
        } else {
            ("card", "card-title")
        };
        let source = format!(
            r###"use crate::rahti::{{Html, component, html}};

/// `<{name} title="…">…</{name}>`: a title above whatever is written between
/// the tags. A value from the server is a parameter here and `title={{pp.props.value}}`
/// on the tag.
#[component]
pub fn {name}(title: &str, children: Html) -> Html {{
    html! {{
        <section class="{section}">
            <h2 class="{heading}">{{pp.props.title}}</h2>
            {{pp.props.children}}
        </section>
    }}
}}
"###
        );
        return crate::fmt::format_source(&source).unwrap_or(source);
    }
    let (label, input, error) = if tailwind {
        (
            "flex flex-col gap-1 text-sm font-medium text-gray-900 dark:text-gray-50",
            "rounded-lg border border-gray-300 px-3 py-2 text-sm font-normal",
            "text-xs font-normal text-red-600",
        )
    } else {
        ("field", "field-input", "field-error")
    };
    let source = format!(
        r###"use crate::rahti::client::{{Callback, Prop}};
use crate::rahti::{{Html, component, html}};

/// A native input with its label and its error.
///
/// `<{name} label="Email" name="email" value={{email}} error={{errors.email?.[0]}}
/// on_change={{setEmail}} />`. `label` and `name` are values the server knows,
/// read in its markup as `{{pp.props.label}}`; `value` and `error` are the caller's
/// `{{…}}` values, `Prop<String>`, which a tag may leave out; and `on_change`
/// the callback it calls with the input's text, `Callback<String>`.
#[component]
pub fn {name}(
    label: &str,
    name: &str,
    value: Option<Prop<String>>,
    error: Option<Prop<String>>,
    on_change: Callback<String>,
) -> Html {{
    html! {{
        <label class="{label}">
            {{pp.props.label}}
            <input
                class="{input}"
                name={{pp.props.name}}
                value={{pp.props.value ?? ""}}
                aria-invalid={{pp.props.error ? "true" : "false"}}
                oninput={{pp.props.onChange(event.currentTarget.value)}}
            />
            <small class="{error}" hidden={{!pp.props.error}}>{{pp.props.error}}</small>
        </label>
    }}
}}
"###
    );
    crate::fmt::format_source(&source).unwrap_or(source)
}

fn component(root: &Path, name: &str, args: &[&str]) -> Result<(), String> {
    let field = match args {
        [] => false,
        ["--field"] => true,
        [other, ..] => return Err(format!("unknown option `{other}`")),
    };
    check_component_name(name)?;
    let module = snake(name);
    let file = format!("{COMPONENTS_DIR}/{module}.rs");
    if root.join(&file).exists() {
        return Err(format!("{file} already exists. Nothing was written."));
    }
    let config = fs::read_to_string(root.join("rahti.config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    let tailwind = config.pointer("/css/engine").and_then(Value::as_str) == Some("tailwind");

    fs::create_dir_all(root.join(COMPONENTS_DIR)).map_err(|error| error.to_string())?;
    fs::write(root.join(&file), component_source(name, field, tailwind))
        .map_err(|error| error.to_string())?;
    println!("wrote {file}: `{name}`");
    println!("Import it with `use crate::components::{module}::{name};` and render it:");
    if field {
        println!(
            "    <{name} label=\"Email\" name=\"email\" value={{email}} error={{errors.email?.[0]}} on_change={{setEmail}} />"
        );
    } else {
        println!("    <{name} title=\"Title\">\"…\"</{name}>");
    }
    if field {
        println!(
            "One field serves every input written this way. A second one left as generated is \
             a copy `cargo rahti check` reports: give it what makes it its own, such as its \
             input `type`."
        );
    }
    println!(
        "The build reports a component no template renders as never used, so render it, \
         then run `cargo rahti check`."
    );
    Ok(())
}

const TESTS_DIR: &str = "src/tests";

fn page(root: &Path, route: &str, args: &[&str]) -> Result<(), String> {
    let rpc = match args {
        [] => None,
        ["--rpc", name] => {
            check_identifier(name)?;
            if matches!(
                *name,
                "page" | "layout" | "metadata" | "cache" | "static_paths"
            ) {
                return Err(format!(
                    "`{name}` is a name a `page.rs` already gives a meaning; name the rpc for \
                     what it does, as in `save_note`"
                ));
            }
            Some(*name)
        }
        ["--rpc"] => return Err("`--rpc` takes the rpc function's name".to_string()),
        [other, ..] => return Err(format!("unknown option `{other}`")),
    };
    let segments = parse_route(route)?;
    let names = page_names(&segments);

    let config = fs::read_to_string(root.join("rahti.config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    let app_dir = config
        .pointer("/app/dir")
        .and_then(Value::as_str)
        .unwrap_or("src/app")
        .trim_end_matches('/')
        .to_string();
    let tailwind = config.pointer("/css/engine").and_then(Value::as_str) == Some("tailwind");

    let directory = format!("{app_dir}/{}", names.directory);
    let page_file = format!("{directory}/page.rs");
    for taken in ["page.rs", "route.rs"] {
        if root.join(&directory).join(taken).exists() {
            return Err(format!(
                "{directory}/{taken} already exists, and a segment holds one page or one API \
                 route. Nothing was written."
            ));
        }
    }
    let tests_mod = root.join(TESTS_DIR).join("mod.rs");
    let test_file = format!("{TESTS_DIR}/{}.rs", names.module);
    let with_tests = tests_mod.is_file();
    if with_tests && root.join(&test_file).exists() {
        return Err(format!(
            "{test_file} already exists, and this page's tests would go there. Nothing was \
             written."
        ));
    }

    let source = page_source(&names, rpc, tailwind);
    let source = crate::fmt::format_source(&source).unwrap_or(source);
    fs::create_dir_all(root.join(&directory)).map_err(|error| error.to_string())?;
    fs::write(root.join(&page_file), source).map_err(|error| error.to_string())?;
    println!("wrote {page_file}: the page at {}", names.pattern);

    if with_tests {
        fs::write(root.join(&test_file), page_tests_source(&names, rpc))
            .map_err(|error| error.to_string())?;
        let tests = fs::read_to_string(&tests_mod).map_err(|error| error.to_string())?;
        if let Some(amended) = with_test_module(&tests, &names.module) {
            fs::write(&tests_mod, amended).map_err(|error| error.to_string())?;
        }
        println!("wrote {test_file}: its tests, declared in {TESTS_DIR}/mod.rs");
    } else {
        println!(
            "{TESTS_DIR}/mod.rs is missing, so no tests were written. See \
             docs/conventions/testing.md."
        );
    }

    if let Some(rpc) = rpc {
        println!(
            "The page's form calls `pp.rpc(\"{rpc}\", {{ text }})`; replace the rpc's body with the work."
        );
    }
    println!(
        "Run `cargo rahti check`, then `cargo rahti restart` and open {}.",
        names.url
    );
    Ok(())
}

#[cfg(test)]
#[path = "tests/generate.rs"]
mod tests;
