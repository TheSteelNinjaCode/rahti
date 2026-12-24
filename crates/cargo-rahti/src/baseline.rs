//! The source the running development server was compiled from.
//!
//! An edit to a template is applied to a running server as the difference
//! between the file as that server compiled it and the file as it reads now,
//! so each command that starts a server records what it built from:
//! `.rahti/dev-compiled.json` holds the server's boot, when the source was
//! read, every Rust file of the project's own package, and the directories of
//! the other packages it is built from. `cargo rahti restart` reads it back to
//! tell which files were edited since, and whether those edits need a build;
//! `cargo rahti status` reads the directories.
//!
//! The record is taken before the build starts, so an edit made while it ran
//! is an edit since.

use crate::watch::Watched;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const PATH: &str = rahti_build::dev_server::COMPILED_PATH;

/// The project's Rust source as it read at one moment.
pub(crate) struct Capture {
    at: SystemTime,
    pub(crate) sources: HashMap<PathBuf, String>,
}

/// A [`Capture`] with the server that was built from it.
pub(crate) struct Baseline {
    pub(crate) boot: String,
    at: SystemTime,
    pub(crate) sources: HashMap<PathBuf, String>,
}

/// Every Rust file under the project's `src/`, by path, as it reads now.
pub(crate) fn capture(root: &Path) -> Capture {
    fn read(directory: &Path, out: &mut HashMap<PathBuf, String>) {
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                read(&path, out);
            } else if is_rust(&path)
                && let Ok(text) = fs::read_to_string(&path)
            {
                out.insert(path, text);
            }
        }
    }
    let at = SystemTime::now();
    let mut sources = HashMap::new();
    read(&root.join("src"), &mut sources);
    Capture { at, sources }
}

fn is_rust(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "rs")
}

fn name(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

impl Capture {
    /// Record this as what the server of `boot` was compiled from, with the
    /// source of `packages`.
    pub(crate) fn record(&self, root: &Path, boot: &str, packages: &[PathBuf]) {
        let sources: serde_json::Map<String, Value> = self
            .sources
            .iter()
            .map(|(path, text)| (name(root, path), json!(text)))
            .collect();
        let at = self
            .at
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis());
        let packages: Vec<String> = packages
            .iter()
            .filter(|package| *package != root)
            .map(|package| package.to_string_lossy().replace('\\', "/"))
            .collect();
        let record = json!({
            "boot": boot,
            "readAtMs": u64::try_from(at).unwrap_or(0),
            "packages": packages,
            "sources": sources,
        });
        // A record that cannot be written costs the next edit a build.
        let _ = fs::write(root.join(PATH), record.to_string());
    }
}

/// What the running server was compiled from, when a command recorded it.
pub(crate) fn read(root: &Path) -> Option<Baseline> {
    let record: Value = serde_json::from_str(&fs::read_to_string(root.join(PATH)).ok()?).ok()?;
    let sources = record["sources"]
        .as_object()?
        .iter()
        .filter_map(|(name, text)| Some((root.join(name), text.as_str()?.to_string())))
        .collect();
    Some(Baseline {
        boot: record["boot"].as_str()?.to_string(),
        at: UNIX_EPOCH + Duration::from_millis(record["readAtMs"].as_u64()?),
        sources,
    })
}

impl Baseline {
    /// The watched files that do not read as they did when the server was
    /// compiled: a Rust file of the project by its text, anything else by
    /// when it was last written. The files a build writes itself are left
    /// out.
    pub(crate) fn edited(&self, root: &Path, watched: &Watched) -> Vec<PathBuf> {
        let source = root.join("src");
        let now = watched.snapshot();
        let mut edited: Vec<PathBuf> = now
            .iter()
            .filter(|(path, (written, _))| {
                if watched.is_generated(path) {
                    false
                } else if is_rust(path) && path.starts_with(&source) {
                    fs::read_to_string(path).ok().as_ref() != self.sources.get(*path)
                } else {
                    written.is_none_or(|written| written > self.at)
                }
            })
            .map(|(path, _)| path.clone())
            .collect();
        edited.extend(
            self.sources
                .keys()
                .filter(|path| !now.contains_key(*path) && !watched.is_generated(path))
                .cloned(),
        );
        edited
    }
}

#[cfg(test)]
#[path = "tests/baseline.rs"]
mod tests;
