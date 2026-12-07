//! One section of the convention documents, by heading or by search.
//!
//! The documents under `docs/conventions/` are long because they are
//! complete, and a reader with one question needs one section. This reads
//! them as sections — a heading and the text under it, up to the next
//! heading — and answers with the one that matches, so `cargo rahti docs`
//! and the MCP `convention` tool hand over a screen of text, not a file.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

/// Where a project keeps the documents.
pub const DIR: &str = "docs/conventions";

/// The most text one answer carries. A section longer than this is cut and
/// says so; its subsections are listed so the next question can name one.
const MAX_TEXT: usize = 12_000;

/// How many other matches an answer lists beside the one it shows.
const MAX_OTHERS: usize = 8;

/// A heading and the text under it, up to the next heading of any level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The file's stem: `pulsepoint` for `pulsepoint.md`.
    pub document: String,
    pub heading: String,
    /// `1` for `#`, `2` for `##`, and so on.
    pub level: usize,
    /// The 1-based line of the heading.
    pub line: usize,
    /// The heading line and the text under it.
    pub text: String,
    /// The headings directly below this one.
    pub subsections: Vec<String>,
}

/// A document's sections, in order. A `#` inside a fenced block is code.
pub fn sections(document: &str, markdown: &str) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    let mut fenced = false;
    for (index, line) in markdown.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        let heading = (!fenced && (1..=6).contains(&level))
            .then(|| line[level..].strip_prefix(' '))
            .flatten();
        match heading {
            Some(heading) => out.push(Section {
                document: document.to_string(),
                heading: heading.trim().to_string(),
                level,
                line: index + 1,
                text: format!("{line}\n"),
                subsections: Vec::new(),
            }),
            None => {
                if let Some(section) = out.last_mut() {
                    section.text.push_str(line);
                    section.text.push('\n');
                }
            }
        }
    }
    for index in 0..out.len() {
        let level = out[index].level;
        let below: Vec<String> = out[index + 1..]
            .iter()
            .take_while(|section| section.level > level)
            .filter(|section| section.level == level + 1)
            .map(|section| section.heading.clone())
            .collect();
        out[index].subsections = below;
        let trimmed = out[index].text.trim_end().to_string();
        out[index].text = trimmed;
    }
    out
}

/// Every section of every document in a project, documents in name order.
pub fn read(root: &Path) -> Result<Vec<Section>, String> {
    let directory = root.join(DIR);
    let mut files: Vec<_> = fs::read_dir(&directory)
        .map_err(|error| format!("cannot read {DIR}: {error}"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "md"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Some(stem) = file.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let markdown = fs::read_to_string(&file)
            .map_err(|error| format!("cannot read {}: {error}", file.display()))?;
        out.extend(sections(stem, &markdown));
    }
    Ok(out)
}

/// What a reader asked for.
#[derive(Debug, Default, Clone)]
pub struct Request<'a> {
    /// Only this document: `pulsepoint`, or `pulsepoint.md`.
    pub document: Option<&'a str>,
    /// A heading, or words from one: `Forms`, `typed scripts`.
    pub topic: Option<&'a str>,
    /// Words to find anywhere in a section.
    pub query: Option<&'a str>,
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '#' || c == '.'))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// How well a heading answers a topic; zero when it does not.
fn topic_score(section: &Section, topic: &str) -> usize {
    let heading = section.heading.to_lowercase().replace('`', "");
    let topic = topic.trim().to_lowercase().replace('`', "");
    if topic.is_empty() {
        return 0;
    }
    if heading == topic {
        return 1_000;
    }
    if heading.contains(&topic) {
        // The shorter heading is the closer one.
        return 500 + 100usize.saturating_sub(heading.len());
    }
    let asked = words(&topic);
    let has = words(&heading);
    if !asked.is_empty()
        && asked
            .iter()
            .all(|word| has.iter().any(|h| h.contains(word)))
    {
        return 200 + 100usize.saturating_sub(heading.len());
    }
    0
}

/// How well a section answers a search; zero unless it holds every word.
fn query_score(section: &Section, query: &str) -> usize {
    let asked = words(query);
    if asked.is_empty() {
        return 0;
    }
    let heading = section.heading.to_lowercase();
    let text = section.text.to_lowercase();
    let mut score = 0;
    for word in &asked {
        let found = text.matches(word.as_str()).count();
        if found == 0 {
            return 0;
        }
        score += found.min(10);
        if heading.contains(word.as_str()) {
            score += 25;
        }
    }
    score
}

fn summary(section: &Section) -> Value {
    json!({
        "document": section.document,
        "heading": section.heading,
        "line": section.line,
    })
}

/// The answer to a request: the best section's text and where it is, the
/// other matches by heading, or, with nothing asked, each document's
/// outline.
pub fn lookup(all: &[Section], request: &Request<'_>) -> Value {
    let document = request
        .document
        .map(|name| name.trim().trim_end_matches(".md").to_lowercase());
    let within: Vec<&Section> = all
        .iter()
        .filter(|section| document.as_deref().is_none_or(|d| section.document == d))
        .collect();
    if let Some(name) = &document
        && within.is_empty()
    {
        let mut documents: Vec<&str> = all.iter().map(|s| s.document.as_str()).collect();
        documents.dedup();
        return json!({
            "found": false,
            "message": format!("there is no convention document `{name}`"),
            "documents": documents,
        });
    }

    let topic = request.topic.filter(|topic| !topic.trim().is_empty());
    let query = request.query.filter(|query| !query.trim().is_empty());
    if topic.is_none() && query.is_none() {
        return outline(&within, document.is_some());
    }

    let mut scored: Vec<(usize, &Section)> = within
        .iter()
        .map(|section| {
            let by_topic = topic.map_or(0, |topic| topic_score(section, topic));
            let by_query = query.map_or(0, |query| query_score(section, query));
            // A request with both wants the topic's section that also holds
            // the words; a heading match alone still answers.
            (by_topic * 10 + by_query, *section)
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by_key(|scored| std::cmp::Reverse(scored.0));

    let Some((_, best)) = scored.first() else {
        return json!({
            "found": false,
            "message": "no section matches; call with no arguments for every document's \
                        headings, or search with other words",
        });
    };
    let truncated = best.text.len() > MAX_TEXT;
    let text = if truncated {
        let mut end = MAX_TEXT;
        while !best.text.is_char_boundary(end) {
            end -= 1;
        }
        &best.text[..end]
    } else {
        &best.text
    };
    json!({
        "found": true,
        "document": best.document,
        "file": format!("{DIR}/{}.md", best.document),
        "heading": best.heading,
        "line": best.line,
        "text": text,
        "truncated": truncated,
        "subsections": best.subsections,
        "otherMatches": scored[1..]
            .iter()
            .take(MAX_OTHERS)
            .map(|(_, section)| summary(section))
            .collect::<Vec<_>>(),
    })
}

/// Every document with its headings: all of them for one document, the top
/// two levels for the whole set.
fn outline(sections: &[&Section], whole: bool) -> Value {
    let mut documents: Vec<Value> = Vec::new();
    let mut current: Option<(&str, Vec<String>)> = None;
    for section in sections {
        if current
            .as_ref()
            .is_none_or(|(name, _)| *name != section.document)
        {
            if let Some((name, headings)) = current.take() {
                documents.push(json!({ "document": name, "headings": headings }));
            }
            current = Some((&section.document, Vec::new()));
        }
        if (whole || section.level <= 2)
            && let Some((_, headings)) = &mut current
        {
            headings.push(format!(
                "{}{}",
                "  ".repeat(section.level.saturating_sub(1)),
                section.heading
            ));
        }
    }
    if let Some((name, headings)) = current {
        documents.push(json!({ "document": name, "headings": headings }));
    }
    json!({
        "found": true,
        "documents": documents,
        "next": "ask for one section by `topic` (a heading) or `query` (words to find)",
    })
}

/// A lookup's answer as text for a terminal.
pub fn describe(answer: &Value) -> String {
    let mut out = String::new();
    if answer["found"] != true {
        out.push_str(answer["message"].as_str().unwrap_or("nothing found"));
        out.push('\n');
        for document in answer["documents"].as_array().into_iter().flatten() {
            out.push_str(&format!("  {}\n", document.as_str().unwrap_or("")));
        }
        return out;
    }
    if let Some(documents) = answer["documents"].as_array() {
        for document in documents {
            out.push_str(&format!(
                "{DIR}/{}.md\n",
                document["document"].as_str().unwrap_or("")
            ));
            for heading in document["headings"].as_array().into_iter().flatten() {
                out.push_str(&format!("  {}\n", heading.as_str().unwrap_or("")));
            }
        }
        return out;
    }
    out.push_str(&format!(
        "{}:{}\n\n{}\n",
        answer["file"].as_str().unwrap_or(""),
        answer["line"],
        answer["text"].as_str().unwrap_or("")
    ));
    if answer["truncated"] == true {
        out.push_str("\n[cut: the section is longer; open the file at that line]\n");
    }
    let list = |out: &mut String, title: &str, items: Vec<String>| {
        if !items.is_empty() {
            out.push_str(&format!("\n{title}\n"));
            for item in items {
                out.push_str(&format!("  {item}\n"));
            }
        }
    };
    list(
        &mut out,
        "Subsections:",
        answer["subsections"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect(),
    );
    list(
        &mut out,
        "Other matches:",
        answer["otherMatches"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| {
                format!(
                    "{}: {}",
                    m["document"].as_str().unwrap_or(""),
                    m["heading"].as_str().unwrap_or("")
                )
            })
            .collect(),
    );
    out
}

#[cfg(test)]
#[path = "tests/conventions.rs"]
mod tests;
