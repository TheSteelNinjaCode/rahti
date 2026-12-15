//! Read-only queries. A project argument is explicit and applies to one invocation.
use rahti_build::{context, dev_server};
use serde_json::Value;
use std::path::Path;

pub(crate) fn query(command: &str, args: &[&str]) -> Result<(), String> {
    let mut positional = Vec::new();
    let mut compact = false;
    let mut root = None;
    let mut words = args.iter();
    while let Some(&word) = words.next() {
        match word {
            "--json" => compact = true,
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
    let path = Path::new(root.unwrap_or("."))
        .canonicalize()
        .map_err(|e| format!("Cannot resolve project: {e}"))?;
    if !path.join("rahti.config.json").is_file() {
        return Err(format!("{} has no rahti.config.json", path.display()));
    }
    let manifest = std::fs::read(path.join(".rahti/manifest.json")).map_err(|e| {
        format!(
            "Run cargo check in {} to generate its manifest: {e}",
            path.display()
        )
    })?;
    let m: Value = serde_json::from_slice(&manifest)
        .map_err(|e| format!("Invalid manifest. Run cargo check: {e}"))?;
    let mut value = match (command, positional.as_slice()) {
        ("context", ["history"]) => rahti_build::exercises::history(&path)?,
        ("context", ["exercise"]) => rahti_build::exercises::latest(&path)?,
        ("context", ["brief", url]) => {
            context::brief(&context::route(&m, url, &dev_server::status(&path))?)
        }
        ("context", [url]) | ("inspect", [url]) if url.starts_with('/') => {
            context::route_at(&path, &m, url)?
        }
        ("inspect", [kind, name]) => context::inspect(&m, kind, name)?,
        ("diagnose", []) => context::diagnose(&m, &dev_server::status(&path))?,
        _ => return Err(super::help_for(command)),
    };
    value["projectRoot"] = Value::String(path.display().to_string());
    if compact {
        println!("{value}")
    } else {
        println!("{value:#}")
    }
    Ok(())
}
