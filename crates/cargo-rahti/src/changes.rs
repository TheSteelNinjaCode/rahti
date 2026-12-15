//! What a release changed that an application has to act on.
//!
//! `cargo rahti upgrade` moves a project from the version that last touched
//! it to this one. A release in between may change what a construct means,
//! and code written from the documents at the earlier version then behaves
//! differently, or is refused, with nothing to say why. This table is the
//! why: each entry names the release, what it does, what to write, and the
//! section that teaches it, and knows how to find the construct in a
//! project's source. `upgrade` prints the entries a project crosses with the
//! `file:line` of every use.
//!
//! What the documents teach at `0.1.0` keeps working to `1.0`, so an entry
//! is an exception the maintainer approved, and the table is empty until
//! one is. An entry describes Rahti as it is in this version.
//! `docs/conventions/changelog.md`, which stays in this workspace and ships
//! nowhere, is the same list as prose, release by release, and a test holds
//! every entry here to it.

use std::fs;
use std::path::{Path, PathBuf};

#[cfg(test)]
#[path = "tests/changes.rs"]
mod tests;

/// One change an application may have to act on.
pub(crate) struct Change {
    /// The release that made it.
    pub version: &'static str,
    /// What that release does, in one sentence. The changelog carries the
    /// same words.
    pub title: &'static str,
    /// What to write, or what to check.
    pub now: &'static str,
    /// The convention document and the heading in it that teach the form.
    pub document: &'static str,
    pub section: &'static str,
    /// How the places a project meets the change are found.
    pub uses: Uses,
}

/// Where a project meets a change.
///
/// A finder matches the construct the change is about, never the text
/// around it: a place listed under "Used in" is one to open and edit, and a
/// list that flags places needing no edit teaches its reader to skip it.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "`BREAKING` has no entry yet; the first one constructs these"
    )
)]
pub(crate) enum Uses {
    /// The lines of one source file that hold the construct, counted from
    /// one.
    Lines(fn(&str) -> Vec<usize>),
    /// The places found by reading the project as a whole, as `file:line`.
    Project(fn(&Path) -> Vec<String>),
    /// Nothing in source to search for. The words say where the project
    /// meets the change instead: a command's output, a file `upgrade` wrote,
    /// the checks the upgrade ends with.
    Elsewhere(&'static str),
}

/// Every such change, newest first.
pub(crate) const BREAKING: &[Change] = &[];

/// `1.4.2` as numbers that compare the way versions do. `None` for
/// anything else, such as a project that records no version.
fn parse(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The changes a project moving from `from` to `to` crosses: later than
/// `from`, and no later than `to`. A project that records no version
/// crosses every one.
fn crossed<'a>(table: &'a [Change], from: &str, to: &str) -> Vec<&'a Change> {
    let from = parse(from).unwrap_or((0, 0, 0));
    let Some(to) = parse(to) else {
        return Vec::new();
    };
    table
        .iter()
        .filter(|change| parse(change.version).is_some_and(|at| at > from && at <= to))
        .collect()
}

/// Every place under `src/` and `tests/` that uses what `change` changed, as
/// `file:line` relative to the project. `None` for a change that is not
/// found by searching source.
fn uses(root: &Path, change: &Change) -> Option<Vec<String>> {
    match change.uses {
        Uses::Lines(find) => Some(places(root, &["src", "tests"], "rs", find)),
        Uses::Project(find) => Some(find(root)),
        Uses::Elsewhere(_) => None,
    }
}

/// The lines `find` names in every file with `extension` under
/// `directories`, as `file:line` relative to the project.
fn places(
    root: &Path,
    directories: &[&str],
    extension: &str,
    find: impl Fn(&str) -> Vec<usize>,
) -> Vec<String> {
    let mut files = Vec::new();
    for directory in directories {
        source_files(&root.join(directory), extension, &mut files);
    }
    let mut found = Vec::new();
    for file in files {
        let Ok(source) = fs::read_to_string(&file) else {
            continue;
        };
        let name = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        found.extend(
            find(&source)
                .into_iter()
                .map(|line| format!("{name}:{line}")),
        );
    }
    found
}

fn source_files(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            source_files(&path, extension, out);
        } else if path.extension().is_some_and(|found| found == extension) {
            out.push(path);
        }
    }
}

/// What `upgrade` says about the releases a project crosses: each change,
/// where the project uses it, what to write, and where that is taught. Empty
/// when the project crosses none.
pub(crate) fn report(root: &Path, from: &str, to: &str) -> String {
    report_of(BREAKING, root, from, to)
}

/// `report` over `table`.
fn report_of(table: &[Change], root: &Path, from: &str, to: &str) -> String {
    let crossed = crossed(table, from, to);
    if crossed.is_empty() {
        return String::new();
    }
    let since = if parse(from).is_some() {
        format!("since cargo-rahti {from}")
    } else {
        format!("up to cargo-rahti {to}")
    };
    let mut out = format!("  Changes to act on {since}:\n\n");
    for change in crossed {
        out.push_str(&format!("  {}  {}.\n", change.version, change.title));
        // Every entry says where the project meets it, so that a list with
        // no place under it reads as "searched, and found nothing" and never
        // as "not searched".
        match (&change.uses, uses(root, change).as_deref()) {
            (Uses::Elsewhere(place), _) => {
                out.push_str(&format!("    Not in source: {place}.\n"));
            }
            (_, None | Some([])) => out.push_str("    Used in: no file of this project.\n"),
            (_, Some(places)) => {
                for (at, place) in places.iter().enumerate() {
                    let label = if at == 0 { "Used in:" } else { "        " };
                    out.push_str(&format!("    {label} {place}\n"));
                }
            }
        }
        out.push_str(&format!("    Now: {}\n", change.now));
        out.push_str(&format!(
            "    Read: \"{}\" in docs/conventions/{}\n\n",
            change.section, change.document
        ));
    }
    out.push_str(
        "  Each entry is a break approved as an exception to the beta rule: write\n  \
         the form it names. What an application builds on is in\n  \
         docs/conventions/stability.md.\n\n",
    );
    out
}
