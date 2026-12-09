//! What a release changed that an application has to act on.
//!
//! `cargo rahti upgrade` moves a project from the version that last touched
//! it to this one. A release in between may have changed what a construct
//! means, and code written from the documents at the old version then
//! behaves differently, or is refused, with nothing to say why. This table
//! is the why: each entry names the release, what it does now, what to
//! write, and the section that teaches it, and knows how to find the
//! construct in a project's source. `upgrade` prints the entries a project
//! crosses with the `file:line` of every use.
//!
//! An entry describes Rahti as it is in this version. A change a later
//! release replaced is rewritten to what holds now, so nobody is told to
//! write a form that no longer exists. `docs/conventions/changelog.md`, which
//! stays in this workspace and ships nowhere, is the same list as prose,
//! release by release, and a test holds every entry here to it.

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
    /// The lines of a source file that use the construct, counted from one.
    /// `None` for a change no application source shows: a command's output,
    /// a report's shape.
    pub uses: Option<fn(&str) -> Vec<usize>>,
}

/// Every such change, newest first.
pub(crate) const BREAKING: &[Change] = &[
    Change {
        version: "0.0.109",
        title: "`pp-style` is refused: a dynamic style is the `style` attribute, bound to CSS \
                text",
        now: "Write `style={\"width: \" + width + \"px\"}`. Declarations that never change \
              are part of the same string; a static `style` beside the binding is not merged \
              in.",
        document: "pulsepoint.md",
        section: "Template syntax",
        uses: Some(writes_pp_style),
    },
    Change {
        version: "0.0.109",
        title: "`pp-spread={...object}` is refused: an object is spread as `{...object}`, \
                where an attribute name goes",
        now: "Write `<span {...object}>`, once per element. A component tag takes no spread: \
              pass the object as one named prop and write `{...pp.props.name}` on an element \
              inside the component.",
        document: "pulsepoint.md",
        section: "Template syntax",
        uses: Some(writes_pp_spread),
    },
    Change {
        version: "0.0.108",
        title: "`cargo rahti status` exits 1 when a page loaded under this boot reported an \
                error or the job store failed, and 0 whenever nothing failed",
        now: "A script that branches on the exit code reads it as the report's `ok`; \
              `status --json` carries `ok`, `failures` and `notes`.",
        document: "diagnostics.md",
        section: "What `status` Exits With",
        uses: None,
    },
    Change {
        version: "0.0.108",
        title: "`buildOutput.large` is gone from `status --json` and MCP `server_status`",
        now: "Read the `build-output` entry of the report's `notes`, said past \
              `buildOutput.warnAtGiB` (5 by default) in rahti.config.json.",
        document: "configuration-and-tooling.md",
        section: "Build output",
        uses: None,
    },
    Change {
        version: "0.0.108",
        title: "`rahti::browser::Browser::goto` is an error on a page that gets no animation \
                frame",
        now: "A browser test loads a page that is shown, and does not replace \
              `requestAnimationFrame` before `goto` returns.",
        document: "testing.md",
        section: "A Hidden Page Runs No Animation Frames",
        uses: Some(replaces_animation_frames),
    },
    Change {
        version: "0.0.107",
        title: "A `{…}` binding spread with `@{..bindings}` below the root of a block that has \
                a `<script>` is a prop of the component",
        now: "The caller's scope evaluates it, the element is given `pp.props.name`, and a \
              handler arrives as a function. The spread is written as a plain name and the \
              block's root is an element; a handler of the component's own for the same event \
              goes after the spread and calls `pp.props.onchange?.(event)`.",
        document: "rendering-and-components.md",
        section: "Passing everything to the input",
        uses: Some(spreads_bindings_beside_a_script),
    },
];

/// The lines that spread a `Bindings` parameter in a file that has a
/// `<script>`: the spreads whose values are props since 0.0.107.
fn spreads_bindings_beside_a_script(source: &str) -> Vec<usize> {
    if !source.contains("<script>") {
        return Vec::new();
    }
    // `bindings: Bindings`, under whatever name the component gave it.
    let mut names: Vec<&str> = source
        .match_indices(": Bindings")
        .filter_map(|(at, _)| {
            let before = &source[..at];
            let start = before
                .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
                .map_or(0, |at| at + 1);
            Some(&before[start..]).filter(|name| !name.is_empty())
        })
        .collect();
    names.dedup();
    lines_with(source, |line| {
        names
            .iter()
            .any(|name| line.contains(&format!("@{{..{name}}}")))
    })
}

/// The lines that name the `pp-style` attribute, in markup or in a set of
/// attributes built in Rust.
fn writes_pp_style(source: &str) -> Vec<usize> {
    lines_with(source, |line| line.contains("pp-style"))
}

/// The lines that name the `pp-spread` attribute.
fn writes_pp_spread(source: &str) -> Vec<usize> {
    lines_with(source, |line| line.contains("pp-spread"))
}

/// The lines of a test that assign `requestAnimationFrame`.
fn replaces_animation_frames(source: &str) -> Vec<usize> {
    lines_with(source, |line| {
        line.split("requestAnimationFrame").skip(1).any(|after| {
            after.trim_start().starts_with('=') && !after.trim_start().starts_with("==")
        })
    })
}

fn lines_with(source: &str, matches: impl Fn(&str) -> bool) -> Vec<usize> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| matches(line))
        .map(|(at, _)| at + 1)
        .collect()
}

/// `0.0.107` as numbers that compare the way versions do. `None` for
/// anything else, such as a project that records no version.
fn parse(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// The changes a project moving from `from` to `to` crosses: later than
/// `from`, and no later than `to`. A project that records no version
/// crosses every one.
pub(crate) fn crossed(from: &str, to: &str) -> Vec<&'static Change> {
    let from = parse(from).unwrap_or((0, 0, 0));
    let Some(to) = parse(to) else {
        return Vec::new();
    };
    BREAKING
        .iter()
        .filter(|change| parse(change.version).is_some_and(|at| at > from && at <= to))
        .collect()
}

/// Every place under `src/` and `tests/` that uses what `change` changed, as
/// `file:line` relative to the project.
pub(crate) fn uses(root: &Path, change: &Change) -> Vec<String> {
    let Some(find) = change.uses else {
        return Vec::new();
    };
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    rust_files(&root.join("tests"), &mut files);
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

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// What `upgrade` says about the releases a project crosses: each change,
/// where the project uses it, what to write, and where that is taught. Empty
/// when the project crosses none.
pub(crate) fn report(root: &Path, from: &str, to: &str) -> String {
    let crossed = crossed(from, to);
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
        match (change.uses, uses(root, change).as_slice()) {
            (None, _) => {}
            (Some(_), []) => out.push_str("    Used in: no file of this project.\n"),
            (Some(_), places) => {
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
        "  Rahti keeps no replaced form working: write the current one. What an\n  \
         application builds on is in docs/conventions/stability.md.\n\n",
    );
    out
}
