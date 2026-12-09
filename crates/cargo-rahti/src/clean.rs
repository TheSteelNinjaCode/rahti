//! `cargo rahti clean`.
//!
//! Cargo removes nothing it has built, so a project's `target/` grows for as
//! long as the project is worked on. `cargo rahti restart` sweeps the stale
//! part after every build; this is the same sweep on request, for a project
//! that is built some other way, with a dry run to see what it would take and
//! `--all` for the whole directory.

use crate::dev_server::{describe_no_build_dir, describe_sweep, project_root, say};
use rahti_build::build_output;
use std::collections::HashSet;
use std::process::Command;
use std::time::Duration;

const DAY_SECS: u64 = 24 * 60 * 60;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub dry_run: bool,
    pub all: bool,
    pub keep: Duration,
}

pub(crate) fn options(args: &[&str]) -> Result<Options, String> {
    let mut options = Options {
        dry_run: false,
        all: false,
        keep: build_output::KEEP,
    };
    let mut older_than = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--dry-run" | "-n" => options.dry_run = true,
            "--all" => options.all = true,
            "--older-than" => {
                let days: u64 = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .ok_or("`--older-than` takes a whole number of days")?;
                options.keep = Duration::from_secs(days.saturating_mul(DAY_SECS));
                older_than = true;
            }
            other => return Err(format!("unknown option `{other}`")),
        }
    }
    if options.all && older_than {
        return Err("`--all` removes everything, so it takes no `--older-than`".to_string());
    }
    Ok(options)
}

pub fn run(args: &[&str]) -> Result<(), String> {
    let options = options(args)?;
    let root = project_root()?;

    if options.all {
        // Cargo's own command: it knows its directory, locks it against a
        // build running beside this, and says what it removed.
        let mut command = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        command.arg("clean").current_dir(&root);
        if options.dry_run {
            command.arg("--dry-run");
        }
        let status = command
            .status()
            .map_err(|error| format!("cannot run cargo: {error}"))?;
        if !status.success() {
            return Err("`cargo clean` failed; its own message is above.".to_string());
        }
        if !options.dry_run {
            say(&describe_sweep(&build_output::sweep(
                &root,
                build_output::KEEP,
                &HashSet::new(),
                true,
            )));
        }
        return Ok(());
    }

    let swept = build_output::sweep(&root, options.keep, &HashSet::new(), !options.dry_run);
    if let Some(none) = describe_no_build_dir(&swept) {
        say(&format!("{none} Nothing to clean."));
        return Ok(());
    }
    say(&describe_sweep(&swept));
    let removable = ["staleBytes", "replacedBytes"]
        .iter()
        .map(|key| swept[*key].as_u64().unwrap_or(0))
        .sum::<u64>();
    if options.dry_run && removable > 0 {
        say(&format!(
            "Dry run: nothing was removed. Run it again without `--dry-run` to remove {}.",
            build_output::human(removable)
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/clean.rs"]
mod tests;
