//! Read-only queries. A project argument is explicit and applies to one invocation.
use rahti_build::{context, dev_server};
use serde_json::Value;
use std::path::Path;

pub(crate) fn query(command: &str, args: &[&str]) -> Result<(), String> {
    let mut positional = Vec::new();
    let mut compact = false;
    let mut full = false;
    let mut root = None;
    let mut words = args.iter();
    while let Some(&word) = words.next() {
        match word {
            "--json" => compact = true,
            "--full" => full = true,
            "--project" if root.is_none() => {
                root = Some(
                    *words
                        .next()
                        .filter(|s| !s.starts_with('-'))
                        .ok_or("--project needs a directory")?,
                )
            }
            flag if flag.starts_with('-') => {
                return Err(format!(
                    "Unexpected option {flag}. Run cargo rahti {command} --help."
                ));
            }
            other => positional.push(other),
        }
    }
    // `--full` asks for the whole of a report that has a short form.
    let shortened = match command {
        "context" => !history(&positional),
        "task" | "impact" | "verification" | "security" | "diagnose" => true,
        _ => false,
    };
    if full && !shortened {
        return Err(format!(
            "Unexpected option --full. Run cargo rahti {command} --help."
        ));
    }
    let start = Path::new(root.unwrap_or("."))
        .canonicalize()
        .map_err(|e| format!("Cannot resolve project: {e}"))?;
    let path = if root.is_some() {
        if !start.join("rahti.config.json").is_file() {
            return Err(format!("{} has no rahti.config.json", start.display()));
        }
        start
    } else {
        start
            .ancestors()
            .find(|dir| dir.join("rahti.config.json").is_file())
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("{} has no rahti.config.json", start.display()))?
    };
    let mut value = match (command, positional.as_slice()) {
        ("capabilities", []) => {
            let manifest = std::fs::read(path.join(".rahti/manifest.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok());
            context::capabilities(&path, manifest.as_ref(), "cli", env!("CARGO_PKG_VERSION"))
        }
        ("context", ["history"]) => rahti_build::exercises::history(&path)?,
        ("context", ["exercise"]) => rahti_build::exercises::latest(&path)?,
        _ => {
            let manifest = std::fs::read(path.join(".rahti/manifest.json")).map_err(|e| {
                format!(
                    "Run cargo check in {} to generate its manifest: {e}",
                    path.display()
                )
            })?;
            let m: Value = serde_json::from_slice(&manifest)
                .map_err(|e| format!("Invalid manifest. Run cargo check: {e}"))?;
            let mut v = match (command, positional.as_slice()) {
                ("context", [url]) if url.starts_with('/') => context::route_at(&path, &m, url)?,
                ("inspect", [kind, name]) => context::inspect(&m, kind, name)?,
                ("task", [..]) if !positional.is_empty() => {
                    context::task(&path, &m, &positional.join(" "))?
                }
                ("budget", [_, _, _, ..]) => context::budget(&path, &m, &positional)?,
                ("impact", [file]) => context::verification(&path, &m, Some(file))?,
                ("verification", []) => context::verification(&path, &m, None)?,
                ("security", [] | [_]) => {
                    context::security_at(&path, &m, positional.first().copied())?
                }
                ("diagnose", []) => context::diagnose(&m, &dev_server::status(&path))?,
                _ => return Err(super::help_for(command)),
            };
            if command != "security" && dev_server::manifest_stale(&path) {
                v["manifestStale"] = Value::Bool(true);
            }
            v
        }
    };
    if command != "security" {
        value["projectRoot"] = Value::String(path.display().to_string());
    }
    match context::short(command, &value).filter(|_| !full && shortened) {
        Some(short) if compact => println!("{}", context::line(&short)),
        Some(short) => {
            let mut again = format!("cargo rahti {command}");
            for word in &positional {
                again.push_str(&format!(" {word}"));
            }
            print!("{}", context::text(&short, &format!("{again} --full")));
        }
        None if compact => println!("{value}"),
        None => println!("{value:#}"),
    }
    if command == "budget" && value["ok"] == false {
        return Err("Performance budget failed. Inspect checks and sample availability.".into());
    }
    Ok(())
}

/// A saved exercise has no short form.
fn history(positional: &[&str]) -> bool {
    matches!(positional, ["history" | "exercise"])
}
