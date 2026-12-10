//! What `cargo rahti dev` watches, and how it sees an edit.
//!
//! The source of an application is a few hundred small files, so the watch
//! is a walk that reads each file's size and modification time several times
//! a second and compares two walks. That needs no operating-system watcher,
//! behaves the same on every platform and file system, and sees an edit made
//! while a build was running, which is what the comparison is for.
//!
//! `public/` is not watched: the running server serves those files as they
//! are and tells the page itself.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Every watched file, with what an edit changes about it.
pub(crate) type Snapshot = BTreeMap<PathBuf, (Option<SystemTime>, u64)>;

/// The most changed files a line names before it counts the rest.
const MAX_LISTED: usize = 3;

/// The files and directories whose contents the server is built from.
pub(crate) struct Watched {
    root: PathBuf,
    /// Directories read to their leaves.
    trees: Vec<PathBuf>,
    files: Vec<PathBuf>,
}

impl Watched {
    /// What to watch for the project at `root`, whose workspace has a
    /// package in each of `packages`: every package's source, manifest and
    /// build script, the project's configuration and environment, and its
    /// translation catalogs, which the build embeds.
    pub(crate) fn of(root: &Path, packages: &[PathBuf]) -> Self {
        let mut trees = Vec::new();
        let mut files = vec![root.join("rahti.config.json"), root.join(".env")];
        let mut packages = packages.to_vec();
        if !packages.iter().any(|package| package == root) {
            packages.push(root.to_path_buf());
        }
        for package in &packages {
            trees.push(package.join("src"));
            files.push(package.join("Cargo.toml"));
            files.push(package.join("build.rs"));
        }
        let catalogs = fs::read_to_string(root.join("rahti.config.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|config| Some(root.join(config["i18n"]["dir"].as_str()?)));
        trees.extend(catalogs);
        Self {
            root: root.to_path_buf(),
            trees,
            files,
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::new();
        for tree in &self.trees {
            walk(tree, &mut snapshot);
        }
        for file in &self.files {
            note(file, &mut snapshot);
        }
        snapshot
    }

    /// Whether the build writes `path` itself: the router and the module
    /// lists of the project's own package. A build that rewrote one is not
    /// an edit to build again for.
    pub(crate) fn is_generated(&self, path: &Path) -> bool {
        let Ok(relative) = path.strip_prefix(self.root.join("src")) else {
            return false;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        relative == "routes.rs"
            || relative == "models/mod.rs"
            || relative == "migrations/mod.rs"
            || (relative.starts_with("components/") && relative.ends_with("/mod.rs"))
    }

    /// Take what the build wrote into `seen`, so only an edit made since
    /// `seen` was read still differs from the files on disk.
    pub(crate) fn absorb_generated(&self, seen: &mut Snapshot) {
        let now = self.snapshot();
        for path in changed(seen, &now) {
            if !self.is_generated(&path) {
                continue;
            }
            match now.get(&path) {
                Some(state) => seen.insert(path, *state),
                None => seen.remove(&path),
            };
        }
    }

    /// The changed files as one phrase: `src/app/page.rs and 2 more`.
    pub(crate) fn listed(&self, changed: &[PathBuf]) -> String {
        let names: Vec<String> = changed
            .iter()
            .take(MAX_LISTED)
            .map(|path| {
                path.strip_prefix(&self.root)
                    .unwrap_or(path)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        match changed.len().saturating_sub(names.len()) {
            0 => names.join(", "),
            more => format!("{} and {more} more", names.join(", ")),
        }
    }

    /// Whether `path` is the project's environment file, which a server
    /// reads when it starts: a change needs a new server and no new build.
    pub(crate) fn is_environment(&self, path: &Path) -> bool {
        path == self.root.join(".env")
    }
}

fn walk(directory: &Path, snapshot: &mut Snapshot) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, snapshot);
        } else {
            note(&path, snapshot);
        }
    }
}

fn note(file: &Path, snapshot: &mut Snapshot) {
    if let Ok(metadata) = fs::metadata(file)
        && metadata.is_file()
    {
        snapshot.insert(
            file.to_path_buf(),
            (metadata.modified().ok(), metadata.len()),
        );
    }
}

/// The files that were added, removed or written between two snapshots.
pub(crate) fn changed(before: &Snapshot, after: &Snapshot) -> Vec<PathBuf> {
    let written = after
        .iter()
        .filter(|(path, state)| before.get(*path) != Some(state))
        .map(|(path, _)| path.clone());
    let removed = before
        .keys()
        .filter(|path| !after.contains_key(*path))
        .cloned();
    written.chain(removed).collect()
}

#[cfg(test)]
#[path = "tests/watch.rs"]
mod tests;
