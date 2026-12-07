//! `cargo rahti explain <CODE>` and the MCP `explain` tool: what a
//! `RAHTI_…` code means, a wrong form beside the right one, and the section
//! of the convention documents that teaches it.
//!
//! The entries live beside the refusals, in `rahti-js`; this is how tooling
//! reads them.

use serde_json::{Value, json};

pub use rahti_js::explain::{ENTRIES, Entry, code_of, describe, entry};

/// A code's entry as JSON, or what there is to ask for when the code is not
/// one Rahti emits.
pub fn lookup(code: &str) -> Value {
    match entry(code) {
        Some(entry) => json!({
            "found": true,
            "code": entry.code,
            "meaning": entry.meaning,
            "wrong": entry.wrong,
            "right": entry.right,
            "document": format!("{}/{}", crate::conventions::DIR, entry.document),
            "section": entry.section,
            "docs": format!(
                "cargo rahti docs {} --in {}",
                entry.section.replace('`', ""),
                entry.document.trim_end_matches(".md")
            ),
        }),
        None => json!({
            "found": false,
            "message": format!(
                "`{}` is not a code Rahti emits; a refusal names its code as `rahti[RAHTI_…]`",
                code.trim()
            ),
            "codes": codes(),
        }),
    }
}

/// Every code, in the order they are listed.
pub fn codes() -> Vec<&'static str> {
    ENTRIES.iter().map(|entry| entry.code).collect()
}

/// Every code with the first sentence of its meaning, for a terminal.
pub fn list() -> String {
    let width = ENTRIES.iter().map(|e| e.code.len()).max().unwrap_or(0);
    let mut out = String::new();
    for entry in ENTRIES {
        let first = entry
            .meaning
            .split_inclusive(". ")
            .next()
            .unwrap_or(entry.meaning)
            .trim();
        out.push_str(&format!("{:<width$}  {first}\n", entry.code));
    }
    out
}

#[cfg(test)]
#[path = "tests/explain.rs"]
mod tests;
