//! `cargo rahti upgrade` — bring a project's scaffolded files up to date.
//!
//! The framework's own files drift: a bug is fixed in the root layout, the
//! client runtime gains a version, `build.rs` learns a new call. A project
//! scaffolded last year has the old ones and no way to tell which of its
//! files are still the scaffold's and which it has made its own.
//!
//! That is what the ledger in `rahti.config.json` answers. Every file is
//! classified by comparing the bytes on disk with the hash recorded when the
//! scaffold wrote it:
//!
//! - the hashes agree — nobody has touched it, so it is ours to replace. A
//!   checkout that turned LF into CRLF agrees too: line endings are not an
//!   edit, and a file read as the author's never receives another fix;
//! - they disagree — the author edited it, so it is theirs and is left alone;
//! - the file is gone — the author deleted it, which is also an answer.
//!
//! Only the first is written to. An upgrade that cannot tell these apart has
//! to choose between never fixing anything and overwriting work, and both are
//! the wrong answer.
//!
//! The PulsePoint bundle and its declarations are the exception: they are
//! the framework's wherever they sit, never the author's to edit, and a copy
//! whose hash matches nothing is an old runtime under a new compiler. See
//! [`framework_owned`].
//!
//! The run ends the way `cargo rahti check` begins — the build, the
//! formatting, the script types and client code written twice — so it never
//! reports an upgrade on a project that does not compile; see [`verify`].
//!
//! The scaffold's questions do not end at `new`: a project that started
//! without a database, WebSockets or MCP can gain them here. A flag — `--db`,
//! `--ws`, `--mcp`, the same spellings `new` takes — says yes outright; an interactive
//! run is asked about whatever the project does not have, defaulting to no; a
//! dry run changes nothing and so asks nothing. The feature's files are
//! written, the choice is recorded in `rahti.config.json`, and the two files
//! that are never regenerated — `Cargo.toml` and `.env` — are amended in
//! place by the smallest edit that makes the new files compile and run: see
//! `wiring.rs`, which is also where the reason a printed instruction is not
//! good enough is written down. The CSS engine is deliberately not offered:
//! switching it rewrites an authored stylesheet, which is a migration, not an
//! addition.

use std::fs;
use std::path::{Path, PathBuf};

use rahti_build::{Backend, sha256};

use crate::VERSION;
use crate::new::{Ledger, backend_of, project_files};
use crate::prompt::{choose, confirm};
use crate::templates as t;
use crate::wiring;

/// Dependency versions are cargo's business, not the scaffold's.
///
/// Regenerating this from the template would undo whatever the author added,
/// and — for a project created with `--local` — would replace a working path
/// dependency with a version that may not be published. It stays in the
/// ledger, because knowing whether it is pristine is still worth something,
/// but the template's copy is never written over it.
///
/// Not the same thing as never being touched: a feature this run added needs
/// a dependency, and `wiring` appends that one line without disturbing the
/// rest of the file.
const NEVER_REWRITTEN: [&str; 1] = ["Cargo.toml"];

/// Whether a bulk `--force` leaves `path` alone as the author's.
///
/// The rule is the project's own shape. Everything under `src/` is the
/// application — pages, layouts, entities, migrations, the connection — and
/// the two startup files are the exception: `src/lib.rs` and `src/main.rs` are
/// the startup the framework prescribes, and the files a stale copy actually
/// breaks. So a bulk force sweeps the framework's own files and stops at the
/// door of `src/`.
///
/// `src/lib.rs` is on the list because it is what a native package calls into:
/// a project whose `initialize_application` is missing or old cannot be
/// packaged, and `cargo rahti native doctor` sends people here to fix it.
///
/// The README and `.vscode/settings.json` hold the author's project
/// documentation and editor preferences.
///
/// Taking an application file back is still possible, but it has to be asked
/// for by name: `--force src/app/page.rs` is a sentence somebody meant to
/// write, and a bare `--force` that quietly deleted a homepage is not.
fn authored(path: &str) -> bool {
    matches!(path, "README.md" | ".vscode/settings.json")
        || (path.starts_with("src/") && !matches!(path, "src/main.rs" | "src/lib.rs"))
}

/// Whether `path` is the framework's own asset in every project: the
/// PulsePoint bundle and the declarations generated from the same build.
///
/// Nobody edits a minified runtime, so bytes the ledger does not recognise
/// are not an edit: they are a copy another tool version wrote, or one put
/// there by hand, and `html!` now compiles for a runtime that is not the one
/// the page loads. Left as "yours", that mismatch is silent — the project
/// builds, and its pages run the old runtime. So these are always written,
/// whatever the ledger says, and reported as updated. A deleted one stays
/// deleted, like any other file.
fn framework_owned(path: &str) -> bool {
    matches!(
        path,
        "public/js/pp-reactive-v2.min.js" | "public/js/pp.d.ts"
    )
}

/// What is left to do by hand when a database was added to a project whose
/// `src/lib.rs` is the author's.
///
/// The template's `src/lib.rs` declares the three modules and connects from
/// `initialize_application`. An edited one is left alone, and without these
/// lines the database files written beside it are not even compiled.
pub(crate) fn database_advice(yours: &[String]) -> Option<String> {
    yours.iter().any(|path| path == "src/lib.rs").then(|| {
        "  src/lib.rs is yours, so wire the database in yourself: declare\n  \
         `pub mod db;`, `pub mod migrations;` and `pub mod models;`, and call\n  \
         `db::connect_if_configured().await` in `initialize_application`,\n  \
         before the router is built — see docs/conventions/database.md.\n"
            .to_string()
    })
}

pub fn run(args: &[&str]) -> Result<(), String> {
    let options = Options::parse(args)?;

    let root = PathBuf::from(".");
    let mut config = Config::read(&root)?;

    // Features are added the way `new` adds them: a flag says yes and skips
    // the question, an interactive run is asked about whatever the project
    // does not have, and anywhere with nobody to answer takes the default —
    // no. A dry run never asks: it changes nothing, so it has no question to
    // put; flags still count, so `--dry-run --ws` previews the addition.
    let added_db = match (config.db, options.db) {
        (Some(_), _) => None,
        (None, Some(backend)) => Some(backend),
        (None, None) if !options.dry_run && confirm("Add a database?") => Some(backend_of(
            &choose("Which one?", &["sqlite", "postgres", "mysql"]),
        )?),
        (None, None) => None,
    };
    if added_db.is_some() {
        config.db = added_db;
    }

    let added_ws = !config.ws && (options.ws || (!options.dry_run && confirm("Add WebSockets?")));
    if added_ws {
        config.ws = true;
    }
    let added_mcp =
        !config.mcp && (options.mcp || (!options.dry_run && confirm("Add MCP tooling?")));
    if added_mcp {
        config.mcp = true;
    }

    let added_a2a =
        !config.a2a && (options.a2a || (!options.dry_run && confirm("Add A2A (Agent2Agent)?")));
    if added_a2a {
        config.a2a = true;
    }

    let dry_run = options.dry_run;

    let files = project_files(
        &config.name,
        config.tailwind,
        config.db,
        config.ws,
        config.mcp,
        config.a2a,
        config.local.as_deref(),
    );
    // A named path is checked against the scaffold before anything is
    // written. A typo that silently forced nothing would report a clean
    // upgrade and leave the file exactly as it was, which is the one outcome
    // somebody typing `--force` cannot afford to misread.
    options.check_forced(&files)?;

    let (plan, mut ledger) = plan(&root, &files, &config.ledger, &options);

    if dry_run {
        let wiring = wire(&root, &config, &plan, true)?;
        report(
            &plan,
            &config,
            &wiring,
            true,
            Added {
                db: added_db,
                ws: added_ws,
                mcp: added_mcp,
                a2a: added_a2a,
            },
            options.force.as_deref(),
        );
        print!("{}", crate::changes::report(&root, &config.from, VERSION));
        return Ok(());
    }

    // Check that Cargo wiring can be amended before writing the A2A starter.
    if added_a2a {
        wire(&root, &config, &plan, true)?;
    }

    for (path, contents) in &files {
        if plan.writes(path) {
            let full = root.join(path);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            write_changed(&full, contents).map_err(|e| format!("cannot write {path}: {e}"))?;
        }
    }

    // After the files, because this is what makes them compile: `src/db.rs`
    // was just written and it opens with `use sea_orm::…`.
    let wiring = wire(&root, &config, &plan, false)?;

    // A manifest that was the scaffold's before this run is still the
    // scaffold's after it: the dependency added above was added by this
    // command, and leaving the old hash in the ledger would have the next run
    // read its own work as an edit of the author's and say so.
    //
    // A manifest the author had already changed keeps its recorded hash and
    // stays theirs, which is the answer it was before.
    let pristine = plan.current.contains(&"Cargo.toml".to_string())
        || plan.skipped.contains(&"Cargo.toml".to_string());
    if let Some(bytes) = &wiring.manifest
        && pristine
    {
        // Recorded as LF, the form every other entry has, so a clone with
        // other line endings reads the same manifest as the same file.
        ledger.insert("Cargo.toml".to_string(), sha256::hex(&unix(bytes.as_ref())));
    }

    // Read even when nothing else was written, because `upgradedWith` moves
    // with the tool that last touched the project; the file is written only
    // when that, a feature or the ledger changed it.
    rewrite_config(
        &root,
        &ledger,
        &config.from,
        added_db,
        added_ws,
        added_mcp,
        added_a2a,
    )?;

    report(
        &plan,
        &config,
        &wiring,
        false,
        Added {
            db: added_db,
            ws: added_ws,
            mcp: added_mcp,
            a2a: added_a2a,
        },
        options.force.as_deref(),
    );
    print!("{}", crate::changes::report(&root, &config.from, VERSION));
    // The lock file moves at the next build, and the sweep that follows it
    // takes what the old versions left in the build directory.
    if !wiring.bumps.is_empty() {
        println!(
            "  The versions this replaced leave their build output in target/. The next\n  \
             `cargo rahti restart` removes it; `cargo rahti clean --dry-run` measures it.\n"
        );
    }
    verify(&root)
}

/// Write `contents` to `path` unless the file already holds exactly that.
///
/// A file written with the bytes it had is a file whose modification time
/// moved for nothing: a running development server reads that as source
/// newer than itself, `cargo rahti status` reports it stale, and the restart
/// that follows forgets every page loaded under the old boot. An upgrade
/// that changes nothing therefore touches nothing.
pub(crate) fn write_changed(path: &Path, contents: impl AsRef<[u8]>) -> std::io::Result<()> {
    if fs::read(path).is_ok_and(|current| current == contents.as_ref()) {
        return Ok(());
    }
    fs::write(path, contents)
}

/// Hold the upgraded project to `cargo rahti check`'s standard before saying
/// it is upgraded.
///
/// The files are written and the manifest is amended; whether the project
/// still compiles is the only thing left that matters, and it is the one
/// thing a list of writes cannot say. So the run ends with the checks that
/// need no server and run no test — the build with every target, the
/// formatting, the script types, client code written twice — printed as
/// `check` prints them: a place, a code, and the next step. A release that
/// refuses a form, types what was loose or reformats markup shows up here at
/// its exact `file:line`, whether or not "Changes to act on" has an entry
/// that found it.
///
/// A failure is this command's failure: the upgrade is applied, and the exit
/// code says the project is not yet in a state to build on.
fn verify(root: &Path) -> Result<(), String> {
    println!("  Checking the upgraded project (the build, formatting, script types, reuse):\n");
    // The full path, so that every place is printed relative to the project.
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let report = crate::check::static_report(&root)?;
    for line in report.describe_problems().lines() {
        println!("  {line}");
    }
    let failing = report.failing();
    if failing == 0 {
        println!(
            "  The project builds and its static checks pass. Run `cargo rahti check` for\n  \
             the tests, then `cargo rahti restart`.\n"
        );
        return Ok(());
    }
    Err(format!(
        "the upgrade is applied, and the project has {failing} problem(s) to fix before it \
         builds cleanly.\n       \
         Each one above names its place and its next step; \"Changes to act on\" explains\n       \
         the ones a release caused. Fix them, then run `cargo rahti check`."
    ))
}

/// Every scaffold file sorted into what this run does with it, and the ledger
/// as it will stand afterwards.
///
/// Reads the project and writes nothing: the caller writes what the plan says
/// and records the ledger, so a dry run and a real one cannot disagree.
fn plan(
    root: &Path,
    files: &[(String, Vec<u8>)],
    recorded: &Ledger,
    options: &Options,
) -> (Plan, Ledger) {
    let mut plan = Plan::default();
    let mut ledger = recorded.clone();

    for (path, wanted) in files {
        let actual = fs::read(root.join(path)).ok();

        match (recorded.get(path), actual) {
            // Known to the ledger and still on disk: whose is it?
            (Some(hash), Some(bytes)) => {
                let theirs = !framework_owned(path) && !written_as(&bytes, hash);
                if theirs && !options.forces(path) {
                    plan.yours.push(path.clone());
                } else if same_text(&bytes, wanted) {
                    // Already the template's text. A forced file lands here
                    // once it has been taken, so a second `--force` re-adopts
                    // it into the ledger and says nothing.
                    plan.current.push(path.clone());
                    ledger.insert(path.clone(), sha256::hex(wanted));
                } else if NEVER_REWRITTEN.contains(&path.as_str()) {
                    plan.skipped.push(path.clone());
                } else {
                    // Same write either way; reported apart, because one of
                    // them destroys work and the other does not.
                    if theirs {
                        plan.forced.push(path.clone());
                    } else {
                        plan.updated.push(path.clone());
                    }
                    ledger.insert(path.clone(), sha256::hex(wanted));
                }
            }
            // Recorded, but gone. Deleting a file is a decision, and putting
            // it back is not this command's to make.
            (Some(_), None) => plan.deleted.push(path.clone()),
            // Not recorded, but something is there under the template's name.
            // Nothing says whose it is, so it is the author's — unless they
            // named it: `--force docs/conventions/routing.md` is how a file
            // the ledger lost is taken back, and the only way it can be.
            (None, Some(bytes)) => {
                if framework_owned(path) {
                    if same_text(&bytes, wanted) {
                        plan.current.push(path.clone());
                    } else {
                        plan.updated.push(path.clone());
                    }
                    ledger.insert(path.clone(), sha256::hex(wanted));
                } else if !options.names(path) {
                    plan.yours.push(path.clone());
                } else if same_text(&bytes, wanted) {
                    plan.current.push(path.clone());
                    ledger.insert(path.clone(), sha256::hex(wanted));
                } else {
                    plan.forced.push(path.clone());
                    ledger.insert(path.clone(), sha256::hex(wanted));
                }
            }
            // Not recorded and not there: a file a newer Rahti adds.
            (None, None) => {
                if NEVER_REWRITTEN.contains(&path.as_str()) {
                    plan.skipped.push(path.clone());
                } else {
                    plan.added.push(path.clone());
                    ledger.insert(path.clone(), sha256::hex(wanted));
                }
            }
        }
    }

    (plan, ledger)
}

/// `bytes` with every CRLF read as LF.
///
/// The scaffold writes LF, and a checkout may not hand it back: git on
/// Windows converts a text file to CRLF on the way out. That is the same file
/// and nobody's edit, so every comparison against what the scaffold wrote is
/// made on this form as well as on the bytes themselves.
fn unix(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(at) = rest.windows(2).position(|pair| pair == b"\r\n") {
        out.extend_from_slice(&rest[..at]);
        out.push(b'\n');
        rest = &rest[at + 2..];
    }
    out.extend_from_slice(rest);
    out
}

/// Whether the file on disk is still what the scaffold recorded as `hash`,
/// whatever line endings it was checked out with.
fn written_as(bytes: &[u8], hash: &str) -> bool {
    sha256::hex(bytes) == hash || sha256::hex(&unix(bytes)) == hash
}

/// Whether the file on disk is already the template's text.
fn same_text(bytes: &[u8], wanted: &[u8]) -> bool {
    bytes == wanted || unix(bytes) == unix(wanted)
}

// ------------------------------------------------------------------- wiring

/// What the manifest and `.env` needed to match the config, and what could
/// not be done.
#[derive(Default)]
struct Wiring {
    /// Dependency lines added to `[dependencies]` or `[dev-dependencies]`,
    /// as written.
    dependencies: Vec<String>,
    /// The `ws` feature folded into the `rahti` dependency.
    ws_feature: bool,
    /// The `mcp` feature folded into the `rahti` dependency.
    mcp_feature: bool,
    a2a_feature: bool,
    /// The development profile appended to a manifest that had no profile.
    dev_profile: bool,
    /// The files `DATABASE_URL` was added to.
    env: Vec<String>,
    /// Whether the A2A token was added to .env.
    a2a_env: bool,
    /// The amended manifest, when there was one to amend. Handed back so the
    /// ledger can record it: the edit was the scaffold's, and a hash left
    /// describing the file as it was would have the next run report this
    /// command's own work as the author's.
    manifest: Option<Vec<u8>>,
    /// Framework pins moved up to this tool's version, as `name was -> now`.
    bumps: Vec<String>,
    /// The `browser-test` feature on the `rahti` dev-dependency.
    browser_feature: bool,
    /// The author's test files amended so that `src/tests/browser.rs` is
    /// compiled, as the path and the one thing added to it.
    tests: Vec<(String, String)>,
    /// What the author has to do by hand, and why.
    manual: Vec<Manual>,
}

/// One thing this could not do, with the line that does it.
struct Manual {
    reason: String,
    line: String,
}

impl Wiring {
    fn is_empty(&self) -> bool {
        self.dependencies.is_empty()
            && !self.ws_feature
            && !self.mcp_feature
            && !self.a2a_feature
            && !self.dev_profile
            && self.env.is_empty()
            && !self.a2a_env
            && self.bumps.is_empty()
            && !self.browser_feature
            && self.tests.is_empty()
    }
}

/// Whether a directory above `root` holds a workspace manifest, which is then
/// the one cargo reads profiles from.
fn in_a_parent_workspace(root: &Path) -> bool {
    let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    root.ancestors().skip(1).any(|directory| {
        fs::read_to_string(directory.join("Cargo.toml"))
            .is_ok_and(|manifest| manifest.lines().any(|line| line.trim() == "[workspace]"))
    })
}

/// Bring `Cargo.toml` and `.env` up to what `rahti.config.json` says.
///
/// Driven by the config rather than by what this run added, so it repairs as
/// well as completes: a project whose config says `db` and whose manifest has
/// no `sea-orm` — a hand-edited config, or a run interrupted halfway — is
/// fixed by running `upgrade` again. Every edit is skipped when it is already there, so that is safe to
/// do any number of times.
///
/// A dry run computes all of this and writes none of it.
fn wire(root: &Path, config: &Config, plan: &Plan, dry_run: bool) -> Result<Wiring, String> {
    let mut wiring = Wiring::default();
    let browser_tests = plan.has(BROWSER_TESTS);

    let path = root.join("Cargo.toml");
    let original = fs::read_to_string(&path).map_err(|e| format!("cannot read Cargo.toml: {e}"))?;
    let mut manifest = original.clone();

    // Before the feature wiring, and unconditional: the files this run just
    // wrote are the tool's, and they are written against the tool's own
    // version. A pin left behind is the failure that hides best — the project
    // compiles, runs locally on its configured port, and quietly does none of
    // what its new `main.rs` says, because the `rahti` under it is older than
    // the file above it.
    for name in ["rahti", "rahti-build"] {
        match wiring::with_version(&manifest, name, VERSION) {
            Ok(Some((amended, was))) => {
                manifest = amended;
                wiring.bumps.push(format!("{name} {was} -> {VERSION}"));
            }
            Ok(None) => {}
            Err(reason) => wiring.manual.push(Manual {
                reason,
                line: format!("{name} = \"{VERSION}\""),
            }),
        }
    }

    if let Some(backend) = config.db {
        for (name, line) in t::sea_orm_dependencies(backend) {
            if let Some(amended) = wiring::with_dependency(&manifest, name, &line) {
                manifest = amended;
                wiring.dependencies.push(line);
            }
        }
        // The suite's SQLite driver, for a project on a database server.
        for (name, line) in t::test_database_dependencies(backend).into_iter().flatten() {
            if let Some(amended) = wiring::with_test_feature(&manifest, name, &line) {
                manifest = amended;
                wiring.dependencies.push(line);
            }
        }
    }

    // The test suite's dev-dependencies, unconditional like the version pins:
    // every project has a `src/tests/` (this run may just have written it),
    // and the harness in it drives the router through these two. A manifest
    // the author edited before there was a suite gains them here, so the
    // suite compiles rather than arriving with instructions.
    for (name, line) in t::DEV_DEPENDENCIES {
        if let Some(amended) = wiring::with_dev_dependency(&manifest, name, line) {
            manifest = amended;
            wiring.dependencies.push(line.to_string());
        }
    }

    // The browser tests compile against `rahti::browser`, which exists only
    // under this feature. Without it the file this run added fails with
    // `could not find `browser` in `rahti``.
    if browser_tests {
        match wiring::with_browser_test(&manifest) {
            Ok(Some(amended)) => {
                manifest = amended;
                wiring.browser_feature = true;
            }
            Ok(None) => {}
            Err(reason) => wiring.manual.push(Manual {
                reason,
                line: "[dev-dependencies]\n    rahti = { version = \"…\", features = \
                       [\"browser-test\"] }"
                    .to_string(),
            }),
        }
    }

    if config.ws {
        match wiring::with_ws_feature(&manifest) {
            Ok(Some(amended)) => {
                manifest = amended;
                wiring.ws_feature = true;
            }
            Ok(None) => {}
            Err(reason) => wiring.manual.push(Manual {
                reason,
                line: "rahti = { version = \"…\", features = [\"ws\"] }".to_string(),
            }),
        }
    }

    if config.mcp {
        match wiring::with_mcp_feature(&manifest) {
            Ok(Some(amended)) => {
                manifest = amended;
                wiring.mcp_feature = true;
            }
            Ok(None) => {}
            Err(reason) => wiring.manual.push(Manual {
                reason,
                line: "rahti = { version = \"…\", features = [\"mcp\"] }".to_string(),
            }),
        }
    }

    if config.a2a {
        match wiring::with_rahti_feature(&manifest, "a2a") {
            Ok(Some(amended)) => {
                manifest = amended;
                wiring.a2a_feature = true;
            }
            Ok(None) => {}
            Err(reason) => {
                return Err(format!(
                    "Cannot enable the rahti Cargo feature a2a: {reason}"
                ));
            }
        }
    }

    // Cargo reads profiles from a workspace's root manifest alone and warns
    // about one anywhere else, so a project inside someone's workspace is
    // left to that workspace.
    if !in_a_parent_workspace(root)
        && let Some(amended) = wiring::with_dev_profile(&manifest)
    {
        manifest = amended;
        wiring.dev_profile = true;
    }

    if manifest != original {
        if !dry_run {
            write_changed(&path, &manifest).map_err(|e| format!("cannot write Cargo.toml: {e}"))?;
        }
        wiring.manifest = Some(manifest.into_bytes());
    }

    // Only `.env`, and only when it is there. A `.env` the author deleted is a
    // decision — the same one an absent scaffold file records — and inventing
    // one here would write a connection string with none of the session
    // settings a running project also needs.
    if let Some(backend) = config.db {
        let name = ".env";
        let full = root.join(name);
        if let Ok(current) = fs::read_to_string(&full)
            && let Some(amended) = wiring::with_database_url(&current, backend)
        {
            if !dry_run {
                write_changed(&full, amended).map_err(|e| format!("cannot write {name}: {e}"))?;
            }
            wiring.env.push(name.to_string());
        }

        if !root.join(".env").exists() {
            wiring.manual.push(Manual {
                reason: "this project has no `.env`".to_string(),
                line: format!("DATABASE_URL=\"{}\"", t::database_url(backend)),
            });
        }
    }

    if config.a2a {
        let path = root.join(".env");
        let current = match fs::read_to_string(&path) {
            Ok(current) => current,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("cannot read .env: {error}")),
        };
        if !wiring::has_env_key(&current, "RAHTI_A2A_TOKEN") {
            if !dry_run {
                use std::io::Write;

                let mut section = String::new();
                if !current.is_empty() {
                    section.push_str("\n\n");
                }
                let needs_app_url = !wiring::has_env_key(&current, "APP_URL")
                    && !current.lines().any(|line| {
                        line.trim_start()
                            .strip_prefix('#')
                            .is_some_and(|comment| wiring::has_env_key(comment, "APP_URL"))
                    });
                section.push_str(&t::a2a_env(needs_app_url));
                fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .and_then(|mut file| file.write_all(section.as_bytes()))
                    .map_err(|e| format!("cannot update .env: {e}"))?;
            }
            wiring.a2a_env = true;
        }
    }

    if browser_tests {
        wire_tests(root, plan, dry_run, &mut wiring)?;
    }

    Ok(wiring)
}

const BROWSER_TESTS: &str = "src/tests/browser.rs";
const TESTS_MOD: &str = "src/tests/mod.rs";
const TESTS_SUPPORT: &str = "src/tests/support.rs";

/// Make `src/tests/browser.rs` a file that is compiled and that compiles.
///
/// It needs two things outside itself: a `mod browser;` in the collector, or
/// it is a file cargo never reads — no test runs, the count does not change,
/// and every check stays green; and the `open()` helper it starts from. The
/// scaffold's `mod.rs` and `support.rs` carry both, so a pristine pair is
/// simply rewritten by the plan. A pair the author has edited is theirs and
/// is not replaced, so the one line and the one function are added to it,
/// the way `Cargo.toml` gains a dependency: the smallest edit that finishes
/// what this run started. Whatever cannot be added is said, with the lines.
///
/// Driven by what is on disk, so a second run repairs a half-wired suite and
/// changes nothing in a wired one.
fn wire_tests(root: &Path, plan: &Plan, dry_run: bool, wiring: &mut Wiring) -> Result<(), String> {
    let write = |path: &str, text: String| -> Result<(), String> {
        if dry_run {
            return Ok(());
        }
        write_changed(&root.join(path), text).map_err(|e| format!("cannot write {path}: {e}"))
    };

    if !plan.writes(TESTS_MOD) {
        match fs::read_to_string(root.join(TESTS_MOD)) {
            // `None` when the collector already declares it.
            Ok(mut collector) => {
                for module in ["browser", "db_probe"] {
                    if module == "db_probe"
                        && !plan.writes("src/tests/db_probe.rs")
                        && !root.join("src/tests/db_probe.rs").is_file()
                    {
                        continue;
                    }
                    if let Some(amended) = crate::generate::with_test_module(&collector, module) {
                        collector = amended;
                        write(TESTS_MOD, collector.clone())?;
                        wiring
                            .tests
                            .push((TESTS_MOD.to_string(), format!("`mod {module};`")));
                    }
                }
            }
            Err(_) => wiring.manual.push(Manual {
                reason: format!(
                    "this project has no `{TESTS_MOD}`, so `{BROWSER_TESTS}` is not compiled"
                ),
                line: "mod browser;  // in the module that declares your tests".to_string(),
            }),
        }
    }

    // The helper is for the browser tests this project has. One that opens
    // its browser another way is given nothing: an unused function is a
    // `dead_code` warning the upgrade would have added.
    let calls_open = plan.writes(BROWSER_TESTS)
        || fs::read_to_string(root.join(BROWSER_TESTS)).is_ok_and(|tests| tests.contains("open("));
    if calls_open && !plan.writes(TESTS_SUPPORT) {
        match fs::read_to_string(root.join(TESTS_SUPPORT)) {
            Ok(support) if support.contains("fn open(") => {}
            // `open()` calls the suite's `setup()`; a harness without one is
            // not the scaffold's shape, and a function that does not compile
            // is not an addition.
            Ok(support) if support.contains("fn setup(") => {
                let mut amended = support.trim_end().to_string();
                amended.push_str("\n\n");
                amended.push_str(t::OPEN_HELPER);
                write(TESTS_SUPPORT, amended)?;
                wiring
                    .tests
                    .push((TESTS_SUPPORT.to_string(), "the `open()` helper".to_string()));
            }
            _ => wiring.manual.push(Manual {
                reason: format!(
                    "`{TESTS_SUPPORT}` is yours and has no `setup()` for `open()` to call"
                ),
                line: t::OPEN_HELPER.trim_end().replace('\n', "\n    "),
            }),
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ options

/// What the command line said.
///
/// The feature flags are the ones `new` takes, with the same meaning: each
/// adds something, and leaving it out is how you say no — the question an
/// interactive run asks defaults the same way.
struct Options {
    dry_run: bool,
    /// `--db [backend]`: add a database, if the project has none.
    db: Option<Backend>,
    /// `--ws`: add WebSockets, if the project does not have them.
    ws: bool,
    /// `--mcp`: enable local stdio and optional public HTTP MCP.
    mcp: bool,
    /// `--a2a`: add inbound Agent2Agent support.
    a2a: bool,
    /// `--force`, and the paths that followed it. `None` is the ordinary
    /// upgrade, which never takes an edited file. `Some([])` is the bulk
    /// form, which takes the framework's files and leaves the application's;
    /// a non-empty list takes exactly what it names, application or not.
    force: Option<Vec<String>>,
}

impl Options {
    fn parse(args: &[&str]) -> Result<Self, String> {
        let mut dry_run = false;
        let mut db: Option<Backend> = None;
        let mut ws = false;
        let mut mcp = false;
        let mut a2a = false;
        let mut force: Option<Vec<String>> = None;

        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            match *arg {
                "--dry-run" | "-n" => dry_run = true,
                "--ws" => ws = true,
                "--mcp" => mcp = true,
                "--a2a" => a2a = true,
                // Every following argument that is not itself an option is a
                // path, so `--force a b --dry-run` names two files.
                "--force" | "-f" => {
                    let mut paths = Vec::new();
                    while let Some(next) = rest.clone().next().filter(|a| !a.starts_with('-')) {
                        rest.next();
                        // Typed at a Windows prompt, a path arrives with
                        // backslashes; the ledger's keys never do.
                        paths.push(next.replace('\\', "/"));
                    }
                    force = Some(paths);
                }
                // A bare `--db` is SQLite, the same short form `new` has.
                "--db" => {
                    let named = rest.clone().next().filter(|a| !a.starts_with('-'));
                    match named {
                        Some(name) => {
                            rest.next();
                            db = Some(backend_of(name)?);
                        }
                        None => db = Some(Backend::Sqlite),
                    }
                }
                other => return Err(format!("`{other}` is not an option of `upgrade`.")),
            }
        }

        Ok(Options {
            dry_run,
            db,
            ws,
            mcp,
            a2a,
            force,
        })
    }

    /// Whether this run takes `path` back from the author.
    ///
    /// Only ever asked about a file the author has edited — a file that is
    /// still the scaffold's is rewritten by the ordinary rules, with or
    /// without a force.
    fn forces(&self, path: &str) -> bool {
        if NEVER_REWRITTEN.contains(&path) {
            return false;
        }
        match &self.force {
            None => false,
            Some(paths) if paths.is_empty() => !authored(path),
            Some(paths) => paths.iter().any(|named| named == path),
        }
    }

    /// Whether `path` was named after `--force`.
    ///
    /// A file the ledger has no entry for answers only to this. A bare
    /// `--force` sweeps the files the scaffold knows it wrote; one it never
    /// recorded may be the author's own that happens to share a template's
    /// name, so it has to be asked for by name.
    fn names(&self, path: &str) -> bool {
        !NEVER_REWRITTEN.contains(&path)
            && self
                .force
                .as_ref()
                .is_some_and(|paths| paths.iter().any(|named| named == path))
    }

    /// Refuse a named path the scaffold cannot restore.
    ///
    /// Two ways to name one that does not work, and both look identical in
    /// the report if they are let through: a file this project's scaffold
    /// never wrote, and the manifest, which has a template but is deliberately
    /// never written over it.
    fn check_forced(&self, files: &[(String, Vec<u8>)]) -> Result<(), String> {
        let Some(paths) = &self.force else {
            return Ok(());
        };
        for named in paths {
            if NEVER_REWRITTEN.contains(&named.as_str()) {
                return Err(format!(
                    "`{named}` is never rewritten, forced or not — your dependencies\n       \
                     are yours. A feature you add amends it instead."
                ));
            }
            if !files.iter().any(|(path, _)| path == named) {
                return Err(format!(
                    "`{named}` is not a scaffold file of this project, so there is no\n       \
                     template to restore it from. The files the scaffold owns are the\n       \
                     keys under `scaffold` in rahti.config.json."
                ));
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------- rewrite

/// Update `rahti.config.json` in place, touching only what the upgrade owns.
///
/// The config has two authors, and almost all of it belongs to the other one:
/// the port, the app directory, a pinned CLI hash, `minify` — settings this
/// command never asked about and has no answer for. `new` writes the whole
/// file because there is nothing to preserve yet; an upgrade that did the
/// same would reset every one of those to the scaffold's defaults, quietly
/// undoing configuration in the name of refreshing files. So the file's text
/// is kept as it stands, and the two keys the upgrade owns — `upgradedWith`
/// and the ledger — are replaced where they sit.
///
/// `createdWith` is the scaffold's and is never moved: it says which version
/// made the project, and a key rewritten on every upgrade would say that of
/// the last tool to run instead. `upgradedWith` is the version this command
/// last brought the project to, and the one the next run measures "changes
/// to act on" from.
fn rewrite_config(
    root: &Path,
    ledger: &Ledger,
    from: &str,
    added_db: Option<Backend>,
    added_ws: bool,
    added_mcp: bool,
    added_a2a: bool,
) -> Result<(), String> {
    let path = root.join("rahti.config.json");
    let raw =
        fs::read_to_string(&path).map_err(|e| format!("cannot read rahti.config.json: {e}"))?;

    let raw = record_upgrade(raw, from);
    let raw = record_features(raw, added_db, added_ws, added_mcp, added_a2a);
    let raw = replace_scaffold(&raw, ledger)?;

    write_changed(&path, raw).map_err(|e| format!("cannot write rahti.config.json: {e}"))
}

/// The config with `upgradedWith` saying this tool's version.
///
/// Nothing is written while the project is already at this version: a
/// project `new` just made has only `createdWith`, and it stays that way
/// until an upgrade actually crosses a release. A new key goes on the line
/// after `createdWith`, or above the ledger in a config that has neither.
fn record_upgrade(raw: String, from: &str) -> String {
    if from == VERSION {
        return raw;
    }
    if let Some(replaced) = replace_string_value(&raw, "upgradedWith", VERSION) {
        return replaced;
    }
    let line = format!("  \"upgradedWith\": \"{VERSION}\",\n");
    if let Some(key) = raw.find("\"createdWith\"")
        && let Some(end) = raw[key..].find('\n')
    {
        let at = key + end + 1;
        return format!("{}{line}{}", &raw[..at], &raw[at..]);
    }
    match raw.find("\"scaffold\"") {
        Some(at) => format!(
            "{}\"upgradedWith\": \"{VERSION}\",\n\n  {}",
            &raw[..at],
            &raw[at..]
        ),
        None => raw,
    }
}

/// The keys a feature added this run writes into the config, in the shape
/// `new` writes them.
///
/// Inserted immediately above `"scaffold"` — the one key guaranteed to be
/// there, since `Config::read` refused the project without it — so the rest
/// of the file stays the author's, byte for byte. JSON does not care about
/// the order, and a reader finds the keys beside the ledger that ships them.
fn record_features(
    mut raw: String,
    added_db: Option<Backend>,
    added_ws: bool,
    added_mcp: bool,
    added_a2a: bool,
) -> String {
    let mut block = String::new();
    if added_ws {
        block.push_str("\"ws\": true,\n\n  ");
    }
    if added_mcp {
        block.push_str("\"mcp\": true,\n\n  ");
    }
    if added_a2a && !enable_existing_a2a_key(&mut raw) {
        block.push_str("\"a2a\": true,\n\n  ");
    }
    if let Some(backend) = added_db {
        block.push_str(&format!(
            "\"db\": {{\n    \"backend\": \"{}\",\n    \"models\": \"src/models\",\n    \
             \"migrations\": \"src/migrations\"\n  }},\n\n  ",
            backend.label()
        ));
    }
    if block.is_empty() {
        return raw;
    }
    match raw.find("\"scaffold\"") {
        Some(at) => format!("{}{block}{}", &raw[..at], &raw[at..]),
        None => raw,
    }
}

/// Flip a top-level `"a2a": false` without touching unrelated config text.
fn enable_existing_a2a_key(raw: &mut String) -> bool {
    let mut depth = 0;
    let mut chars = raw.char_indices();
    while let Some((start, ch)) = chars.next() {
        match ch {
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            '"' => {
                while let Some((end, ch)) = chars.next() {
                    match ch {
                        '\\' => {
                            chars.next();
                        }
                        '"' => {
                            if depth == 1
                                && serde_json::from_str::<String>(&raw[start..=end])
                                    .as_deref()
                                    .ok()
                                    == Some("a2a")
                                && let Some(after_colon) =
                                    raw[end + 1..].trim_start().strip_prefix(':')
                                && let Some(value) = after_colon.trim_start().strip_prefix("false")
                            {
                                let end = raw.len() - value.len();
                                raw.replace_range(end - "false".len()..end, "true");
                                return true;
                            }
                            break;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// The string value of `key` replaced with `value`, everything else untouched.
///
/// `None` when the key is not in the file. Found by text rather than parsed
/// and re-serialized, because a parser round trip rewrites the whole file —
/// reordering keys and dropping blank lines — and the point of this function
/// is that the file stays the author's.
fn replace_string_value(raw: &str, key: &str, value: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let at = raw.find(&needle)?;
    let after = at + needle.len();
    let colon = after + raw[after..].find(':')?;
    let open = colon + raw[colon..].find('"')?;
    let close = open + 1 + raw[open + 1..].find('"')?;
    Some(format!("{}\"{value}\"{}", &raw[..open], &raw[close + 1..]))
}

/// The `scaffold` object replaced with the ledger as it now stands.
///
/// The object holds only string values, so the first `}` after the opening
/// brace closes it — there is nothing nested to skip. The replacement is
/// written in the shape `new` writes, which keeps an untouched config
/// byte-identical across the round trip.
fn replace_scaffold(raw: &str, ledger: &Ledger) -> Result<String, String> {
    // Unreachable in practice: `Config::read` refused the project already if
    // the ledger was missing. Kept as an error rather than a panic because
    // the file may have changed between that read and this write.
    let missing = || {
        "rahti.config.json has no scaffold ledger to rewrite.\n       \
         Was the file edited while the upgrade ran?"
            .to_string()
    };

    let at = raw.find("\"scaffold\"").ok_or_else(missing)?;
    let open = at + raw[at..].find('{').ok_or_else(missing)?;
    let close = open + raw[open..].find('}').ok_or_else(missing)?;

    let mut block = String::from("{\n");
    let mut entries = ledger.iter().peekable();
    while let Some((path, hash)) = entries.next() {
        let comma = if entries.peek().is_some() { "," } else { "" };
        block.push_str(&format!("    \"{path}\": \"{hash}\"{comma}\n"));
    }
    block.push_str("  }");

    Ok(format!("{}{block}{}", &raw[..open], &raw[close + 1..]))
}

// --------------------------------------------------------------------- plan

#[derive(Default)]
struct Plan {
    /// Ours, out of date, rewritten.
    updated: Vec<String>,
    /// New in this version of Rahti, created.
    added: Vec<String>,
    /// Ours and already current.
    current: Vec<String>,
    /// The author's, taken back because `--force` said to.
    forced: Vec<String>,
    /// The author's, left alone.
    yours: Vec<String>,
    /// Recorded but no longer on disk.
    deleted: Vec<String>,
    /// Ours and out of date, but never rewritten by policy.
    skipped: Vec<String>,
}

impl Plan {
    /// Whether `path` is in the project once this run is over: written by
    /// it, or there already.
    fn has(&self, path: &str) -> bool {
        self.writes(path)
            || self
                .current
                .iter()
                .chain(&self.yours)
                .chain(&self.skipped)
                .any(|kept| kept == path)
    }

    /// Whether this run writes `path`.
    ///
    /// Three lists reach the same write: ours and out of date, new to the
    /// project, and the author's but taken back by `--force`. They are
    /// separate in the report because they read differently to whoever is
    /// watching — a plan that reported a file and then did not write it would
    /// be worse than either.
    fn writes(&self, path: &str) -> bool {
        self.updated
            .iter()
            .chain(&self.added)
            .chain(&self.forced)
            .any(|written| written == path)
    }
}

/// The features this run added to the project.
struct Added {
    db: Option<Backend>,
    ws: bool,
    mcp: bool,
    a2a: bool,
}

fn report(
    plan: &Plan,
    config: &Config,
    wiring: &Wiring,
    dry_run: bool,
    added: Added,
    force: Option<&[String]>,
) {
    let Added {
        db: added_db,
        ws: added_ws,
        mcp: added_mcp,
        a2a: added_a2a,
    } = added;
    fn verb<'a>(dry_run: bool, past: &'a str, future: &'a str) -> &'a str {
        if dry_run { future } else { past }
    }
    let verb = |past, future| verb(dry_run, past, future);

    println!();
    for path in &plan.updated {
        println!("  {} {path}", verb("updated", "would update"));
    }
    for path in &plan.added {
        println!("  {} {path}", verb("added", "would add"));
    }
    // Named one at a time even in bulk, because this is the only line in the
    // report that stands for work being destroyed.
    for path in &plan.forced {
        println!(
            "  {} {path} — yours, replaced by --force",
            verb("forced ", "would force")
        );
    }
    for path in &plan.yours {
        println!("  kept    {path} — yours, left as it is");
    }
    for path in &plan.deleted {
        println!("  absent  {path} — you removed it, so it stays removed");
    }
    for path in &plan.skipped {
        println!("  skipped {path} — the template's copy is not yours to take");
    }

    // The files that were amended rather than replaced, named by the one
    // thing that changed in each. A line here is why the project compiles
    // after gaining a feature, so it is reported beside the writes and not
    // as a footnote.
    // First of the amendments, because it is the one that applies to every
    // project rather than to a feature being added.
    for bump in &wiring.bumps {
        println!("  {} Cargo.toml — {bump}", verb("wired  ", "would wire"));
    }
    for line in &wiring.dependencies {
        let name = line.split_whitespace().next().unwrap_or(line);
        println!("  {} Cargo.toml — {name}", verb("wired  ", "would wire"));
    }
    if wiring.ws_feature {
        println!(
            "  {} Cargo.toml — the `ws` feature on rahti",
            verb("wired  ", "would wire")
        );
    }
    if wiring.mcp_feature {
        println!(
            "  {} Cargo.toml — the `mcp` feature on rahti",
            verb("wired  ", "would wire")
        );
    }
    if wiring.a2a_feature {
        println!(
            "  {} Cargo.toml — the `a2a` feature on rahti",
            verb("wired  ", "would wire")
        );
    }
    if wiring.dev_profile {
        println!(
            "  {} Cargo.toml — the development profile: a faster link and faster macros, \
             after one full rebuild",
            verb("wired  ", "would wire")
        );
    }
    if wiring.browser_feature {
        println!(
            "  {} Cargo.toml — the `browser-test` feature on the rahti dev-dependency",
            verb("wired  ", "would wire")
        );
    }
    for (path, what) in &wiring.tests {
        println!("  {} {path} — {what}", verb("wired  ", "would wire"));
    }
    for name in &wiring.env {
        println!("  {} {name} — DATABASE_URL", verb("wired  ", "would wire"));
    }

    let changed = plan.updated.len() + plan.added.len() + plan.forced.len();
    println!();

    if wiring.a2a_env {
        println!("  {} .env — RAHTI_A2A_TOKEN", verb("wired  ", "would wire"));
    }

    // What could not be wired, with the line that does it. Printed in both
    // modes: a dry run that hid this would promise an upgrade that lands
    // cleanly and then not deliver one.
    for item in &wiring.manual {
        println!(
            "  {}, so this is yours to add:\n\n    {}\n",
            item.reason, item.line
        );
    }

    if dry_run {
        println!(
            "  {changed} file(s) would change, {} already current, {} yours.\n",
            plan.current.len(),
            plan.yours.len()
        );
        if !plan.forced.is_empty() {
            println!(
                "  {} of those you had edited. Applying this replaces your version,\n  \
                 and nothing here keeps a copy.\n",
                plan.forced.len()
            );
        }
        // A feature previewed by flag has to be named again to land: the
        // apply run is a separate process with no memory of this one. A force
        // most of all — an apply line that dropped it would preview a
        // destructive run and hand back a harmless one.
        let mut apply = String::from("cargo rahti upgrade");
        if let Some(backend) = added_db {
            apply.push_str(&format!(" --db {}", backend.label()));
        }
        if added_ws {
            apply.push_str(" --ws");
        }
        if added_mcp {
            apply.push_str(" --mcp");
        }
        if added_a2a {
            apply.push_str(" --a2a");
        }
        if let Some(paths) = force {
            apply.push_str(" --force");
            for path in paths {
                apply.push(' ');
                apply.push_str(path);
            }
        }
        if changed == 0 && wiring.is_empty() {
            println!("  Nothing to apply: already up to date with cargo-rahti {VERSION}.\n");
        } else {
            println!("  Run `{apply}` to apply.\n");
        }
        return;
    }

    // An amendment is a change even when no file was rewritten: a run that
    // moved a version pin and then said "already up to date" would be read as
    // having done nothing, which is how a stale pin survives an upgrade.
    if changed == 0 && wiring.is_empty() {
        println!("  Already up to date with cargo-rahti {VERSION}.\n");
    } else if changed == 0 {
        println!("  Upgraded to cargo-rahti {VERSION}.\n");
    } else {
        println!("  Upgraded to cargo-rahti {VERSION} — {changed} file(s) changed.\n");
    }

    // Before the note about the files that were kept, because this is the
    // half of the same sentence that cannot be undone from here.
    if !plan.forced.is_empty() {
        println!(
            "  {} file(s) you had edited were replaced. Your version is not\n  \
             kept anywhere — recover it from version control if you need it.\n",
            plan.forced.len()
        );
    }

    if !plan.yours.is_empty() {
        println!(
            "  {} file(s) you had edited were left alone. If a page misbehaves\n  \
             after this, compare them against a fresh `cargo rahti new`.\n",
            plan.yours.len()
        );
    }

    // The manifest changed under a build that has already run, and cargo will
    // not have noticed on its own.

    // A pristine `src/lib.rs` was just rewritten to connect at startup; an
    // edited one was left alone.
    if added_db.is_some()
        && let Some(advice) = database_advice(&plan.yours)
    {
        println!("{advice}");
    }

    if added_mcp {
        println!("  MCP is optional and now enabled. The app serves discovery at");
        println!("  /.well-known/mcp.json and Streamable HTTP at /mcp/. Set a strong");
        println!("  RAHTI_MCP_TOKEN and APP_URL in the deployment environment before release.");
        println!("  Local stdio is configured in .mcp.json; install that server once:\n");
        println!("    cargo install rahti-mcp\n");
    }
    if added_a2a || wiring.a2a_env {
        println!("  A2A is optional and now enabled. src/a2a_agent.rs is the skill other");
        println!("  agents call; the app serves its Agent Card at /.well-known/agent-card.json");
        println!("  and the bearer-protected endpoint at /a2a. The generated RAHTI_A2A_TOKEN");
        println!("  is in .env. Set APP_URL and a strong token in the deployment environment");
        println!("  before release. See docs/conventions/a2a.md.\n");
    }

    // A backend that needs a server has to be pointed at one. The line the
    // wiring wrote is an example, and for anything but SQLite it is a wrong
    // one until somebody edits it.
    if let Some(backend) = added_db
        && backend != Backend::Sqlite
        && wiring.env.iter().any(|name| name == ".env")
    {
        println!(
            "  DATABASE_URL in `.env` is an example. Point it at your {} server\n  \
             before the next run.\n",
            backend.label()
        );
    }

    if config.from != VERSION {
        println!(
            "  This project was last at cargo-rahti {}; `upgradedWith` in\n  \
             rahti.config.json now records {VERSION}.\n",
            config.from
        );
    }
}

// ------------------------------------------------------------------- config

/// What `upgrade` needs from the project, gathered in one place.
struct Config {
    /// The cargo package name, which the templates put in the page title.
    /// Read from `Cargo.toml`, which is where a package's name lives — the
    /// scaffold does not keep a second copy to disagree with it.
    name: String,
    tailwind: bool,
    /// The backend `rahti.config.json` records, so an upgrade regenerates the
    /// files this project actually has rather than the ones a default project
    /// would.
    db: Option<Backend>,
    /// `"ws": true` in the config: this project uses WebSockets.
    ws: bool,
    /// `"mcp": true` in the config: this project opts into MCP support.
    mcp: bool,
    a2a: bool,
    /// A `path` dependency on a Rahti checkout, recovered from `Cargo.toml`
    /// so a project made with `--local` stays that way.
    local: Option<String>,
    ledger: Ledger,
    /// The version the project was last brought to: `upgradedWith`, or
    /// `createdWith` in a project no upgrade has touched. The releases after
    /// it are the ones this run crosses.
    from: String,
}

impl Config {
    fn read(root: &Path) -> Result<Self, String> {
        let path = root.join("rahti.config.json");
        let raw = fs::read_to_string(&path).map_err(|e| {
            format!(
                "no rahti.config.json here ({e}).\n       \
                 Run this from the root of a Rahti project."
            )
        })?;

        let value: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| format!("rahti.config.json is not valid JSON: {e}"))?;

        // The same refusal the build makes, for the same reason: a newer
        // schema may mean something different by a key this version reads.
        if let Some(schema) = value.get("schema").and_then(|v| v.as_i64())
            && schema > 1
        {
            return Err(format!(
                "this project is written for config schema {schema}, and this \
                 cargo-rahti understands 1.\n       \
                 Update it with `cargo install cargo-rahti`."
            ));
        }

        let tailwind = value
            .get("css")
            .and_then(|c| c.get("engine"))
            .and_then(|e| e.as_str())
            .map(|e| e == "tailwind")
            .unwrap_or(true);

        let ledger: Ledger = value
            .get("scaffold")
            .and_then(|s| s.as_object())
            .map(|table| {
                table
                    .iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default();

        if ledger.is_empty() {
            return Err(
                "rahti.config.json records no scaffolded files, so there is nothing \
                 this can safely replace.\n       \
                 A project created before the ledger existed has to be upgraded by hand."
                    .to_string(),
            );
        }

        let a2a = match value.get("a2a") {
            Some(serde_json::Value::Bool(enabled)) => *enabled,
            None => false,
            Some(_) => return Err("rahti.config.json a2a must be true or false".to_string()),
        };

        let manifest = fs::read_to_string(root.join("Cargo.toml"))
            .map_err(|e| format!("cannot read Cargo.toml: {e}"))?;

        let db = match value
            .get("db")
            .and_then(|d| d.get("backend"))
            .and_then(|b| b.as_str())
        {
            Some("sqlite") => Some(Backend::Sqlite),
            Some("postgres") => Some(Backend::Postgres),
            Some("mysql") => Some(Backend::MySql),
            Some(other) => {
                return Err(format!(
                    "rahti.config.json names `{other}` as db.backend, which is not \
                     a backend.\n       \
                     Use \"sqlite\", \"postgres\" or \"mysql\"."
                ));
            }
            // A `db` object with no backend named is SQLite, the same reading
            // the build makes. No `db` object at all is no database.
            None if value.get("db").is_some_and(|d| d.is_object()) => Some(Backend::Sqlite),
            None => None,
        };

        Ok(Config {
            name: package_name(&manifest)
                .ok_or("Cargo.toml has no [package] name")?
                .to_string(),
            tailwind,
            db,
            ws: value.get("ws").and_then(|v| v.as_bool()).unwrap_or(false),
            // An object is opted in too: `{ "http": false }` only drops the endpoint.
            mcp: value
                .get("mcp")
                .is_some_and(|v| v.is_object() || v.as_bool() == Some(true)),
            a2a,
            local: local_checkout(&manifest),
            ledger,
            from: value
                .get("upgradedWith")
                .or_else(|| value.get("createdWith"))
                .and_then(|v| v.as_str())
                .unwrap_or("an unknown version")
                .to_string(),
        })
    }
}

/// `name = "..."` from the `[package]` table.
///
/// Read by hand: pulling in a TOML parser to find one string in a file cargo
/// has already validated is a poor trade.
fn package_name(manifest: &str) -> Option<&str> {
    let mut in_package = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if in_package && let Some(rest) = line.strip_prefix("name") {
            return rest.split('"').nth(1);
        }
    }
    None
}

/// The checkout a `--local` project points at, so an upgrade regenerates the
/// same path dependency instead of a published version that may not exist.
fn local_checkout(manifest: &str) -> Option<String> {
    let line = manifest
        .lines()
        .find(|l| l.trim_start().starts_with("rahti ="))?;
    let path = line.split("path = \"").nth(1)?.split('"').next()?;
    path.strip_suffix("/crates/rahti").map(str::to_string)
}

#[cfg(test)]
#[path = "tests/upgrade.rs"]
mod tests;
