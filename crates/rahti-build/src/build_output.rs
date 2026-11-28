//! Keeping cargo's build output from growing without bound.
//!
//! Cargo writes every configuration of every crate it compiles into a
//! directory of its own under `target/`, and removes none of them. A project
//! that is edited all day leaves one generation after another behind: a
//! changed dependency, a new framework version, or a different command gives
//! the same crate a new directory and strands the old one. Nothing reads a
//! stranded directory again, and months of them fill a disk.
//!
//! This module measures a project's build directories and removes the build
//! variants and incremental caches that nothing has written for a while.
//! Removing one is always safe: cargo rebuilds a variant it does not find, so
//! the worst a wrong guess costs is one recompile. A variant the build that
//! just ran reported is never removed, however old.
//!
//! `cargo rahti restart` sweeps after its build and `cargo rahti clean` sweeps
//! on request; both record the result in `.rahti/build-output.json`, which
//! `cargo rahti status` and the MCP `server_status` tool read. It follows
//! cargo's layout — `<profile>/build/<package>/<hash>/` and
//! `<profile>/incremental/<crate>-<hash>/` — and touches nothing else.

use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The last sweep, as `status` and MCP report it.
pub const REPORT_PATH: &str = ".rahti/build-output.json";
/// How long a build directory nothing writes is kept.
pub const KEEP: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// The size at which the report says the build output is large.
pub const LARGE_BYTES: u64 = 50 * 1024 * 1024 * 1024;

/// Cargo writes this file when it creates a build directory, and never again:
/// one removed by hand stays removed.
const CARGO_TAG: &str = "CACHEDIR.TAG";
/// Cargo rewrites this file in its build directory on every build.
const RUSTC_INFO: &str = ".rustc_info.json";
/// A build directory is taken for cargo's when it carries either file; one
/// with neither is not swept, whatever it is called.
const CARGO_MARKS: [&str; 2] = [CARGO_TAG, RUSTC_INFO];
/// A profile directory holds this lock.
const PROFILE_LOCK: &str = ".cargo-lock";
/// Profile directories sit at most this deep: `<editor>/<target tuple>/<profile>`.
const PROFILE_DEPTH: usize = 3;

/// The build directories of the project at `root`: its own, wherever
/// `CARGO_TARGET_DIR` puts it, and a native shell's.
pub fn target_dirs(root: &Path) -> Vec<PathBuf> {
    candidates(root).filter(|dir| is_cargos(dir)).collect()
}

/// The places a build directory would be that hold a directory cargo did not
/// mark: reported by name, so a report never reads as an empty project.
pub fn unrecognized_dirs(root: &Path) -> Vec<PathBuf> {
    candidates(root)
        .filter(|dir| dir.is_dir() && !is_cargos(dir))
        .collect()
}

fn candidates(root: &Path) -> impl Iterator<Item = PathBuf> {
    let own = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(dir) if !dir.is_empty() => root.join(dir),
        _ => root.join("target"),
    };
    [own, root.join("native").join("target")].into_iter()
}

fn is_cargos(dir: &Path) -> bool {
    CARGO_MARKS.iter().any(|mark| dir.join(mark).is_file())
}

/// Record the variants one line of `cargo build --message-format=json` names:
/// the build that printed it is using them.
pub fn note_live(message: &str, live: &mut HashSet<String>) {
    if !message.contains("\"compiler-artifact\"") && !message.contains("\"build-script-executed\"")
    {
        return;
    }
    let Ok(value) = serde_json::from_str::<Value>(message) else {
        return;
    };
    let files = value["filenames"].as_array().into_iter().flatten();
    for path in files.chain(value.get("out_dir")).filter_map(Value::as_str) {
        let parts: Vec<&str> = path.split(['/', '\\']).collect();
        for at in parts.windows(3) {
            if at[0] == "build" && is_variant(at[2]) {
                live.insert(at[2].to_string());
            }
        }
    }
}

/// Measure the project's build output and, when `remove` is set, delete the
/// build directories nothing has written for `keep`, sparing the variants in
/// `live`. Answers the report, and records it unless this was a dry run.
pub fn sweep(root: &Path, keep: Duration, live: &HashSet<String>, remove: bool) -> Value {
    let cutoff = SystemTime::now()
        .checked_sub(keep)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut directories = Vec::new();
    let mut total = Tally::default();
    let mut stale = Tally::default();
    let mut removed = Tally::default();

    for target in target_dirs(root) {
        let before = measure(&target);
        let mut target_stale = Tally::default();
        let mut target_removed = Tally::default();
        for unit in profile_dirs(&target)
            .iter()
            .flat_map(|profile| units(profile))
        {
            let name = unit.file_name().and_then(|name| name.to_str());
            if name.is_some_and(|name| live.contains(name)) {
                continue;
            }
            let size = measure(&unit);
            if size.newest.unwrap_or(SystemTime::UNIX_EPOCH) >= cutoff {
                continue;
            }
            if remove && fs::remove_dir_all(&unit).is_ok() {
                target_removed.add(&size);
                // The package's directory, once its last variant is gone.
                if let Some(parent) = unit.parent() {
                    let _ = fs::remove_dir(parent);
                }
            } else {
                target_stale.add(&size);
            }
        }
        let bytes = before.bytes.saturating_sub(target_removed.bytes);
        let files = before.files.saturating_sub(target_removed.files);
        directories.push(json!({
            "path": display(root, &target),
            "bytes": bytes,
            "files": files,
            "staleBytes": target_stale.bytes,
            "removedBytes": target_removed.bytes,
        }));
        total.bytes += bytes;
        total.files += files;
        stale.merge(&target_stale);
        removed.merge(&target_removed);
    }

    let report = json!({
        "status": "measured",
        "measuredAtMs": now_ms(),
        "keepDays": keep.as_secs() / (24 * 60 * 60),
        "bytes": total.bytes,
        "files": total.files,
        "large": total.bytes >= LARGE_BYTES,
        "staleBytes": stale.bytes,
        "staleDirectories": stale.directories,
        "removedBytes": removed.bytes,
        "removedDirectories": removed.directories,
        "directories": directories,
        "unrecognized": unrecognized_dirs(root)
            .iter()
            .map(|dir| display(root, dir))
            .collect::<Vec<_>>(),
    });
    if remove {
        let path = root.join(REPORT_PATH);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, report.to_string());
    }
    report
}

/// The last recorded sweep. Reads one file and measures nothing, so `status`
/// and MCP stay quick on a build directory of any size.
pub fn report(root: &Path) -> Value {
    fs::read_to_string(root.join(REPORT_PATH))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "status": "unmeasured" }))
}

/// `1536` as `1.5 KiB`: binary units, which is what a file manager shows.
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[derive(Default)]
struct Tally {
    bytes: u64,
    files: u64,
    directories: u64,
    newest: Option<SystemTime>,
}

impl Tally {
    /// Count one directory of this size.
    fn add(&mut self, directory: &Tally) {
        self.bytes += directory.bytes;
        self.files += directory.files;
        self.directories += 1;
    }

    /// Count everything another tally counted.
    fn merge(&mut self, other: &Tally) {
        self.bytes += other.bytes;
        self.files += other.files;
        self.directories += other.directories;
    }
}

/// A variant directory is named by the sixteen hex digits cargo hashes its
/// configuration to.
fn is_variant(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Real directories only: a link is never followed out of the build directory.
fn subdirectories(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}

fn profile_dirs(target: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut level = vec![target.to_path_buf()];
    for _ in 0..PROFILE_DEPTH {
        let mut next = Vec::new();
        for dir in level.iter().flat_map(|dir| subdirectories(dir)) {
            if dir.join(PROFILE_LOCK).is_file() {
                found.push(dir);
            } else {
                next.push(dir);
            }
        }
        level = next;
    }
    found
}

/// What a sweep may remove from one profile: each build variant and each
/// incremental cache.
fn units(profile: &Path) -> Vec<PathBuf> {
    let mut found = subdirectories(&profile.join("incremental"));
    for package in subdirectories(&profile.join("build")) {
        found.extend(subdirectories(&package).into_iter().filter(|variant| {
            variant
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_variant)
        }));
    }
    found
}

/// The size of everything under `dir` and when the newest file was written.
/// An empty directory is as old as itself.
fn measure(dir: &Path) -> Tally {
    let mut tally = Tally::default();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if let Ok(metadata) = entry.metadata() {
                tally.bytes += metadata.len();
                tally.files += 1;
                tally.newest = tally.newest.max(metadata.modified().ok());
            }
        }
    }
    if tally.newest.is_none() {
        tally.newest = fs::metadata(dir)
            .and_then(|metadata| metadata.modified())
            .ok();
    }
    tally
}

fn display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "tests/build_output.rs"]
mod tests;
