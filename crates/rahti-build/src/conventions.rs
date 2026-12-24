//! One section of the convention documents, by heading or by search.
//!
//! The documents under `docs/conventions/` are long because they are
//! complete, and a reader with one question needs one section. This reads
//! them as sections — a heading and the text under it, up to the next
//! heading — and answers with the one that matches, so `cargo rahti docs`
//! and the MCP `docs` tool hand over a screen of text, not a file.

mod topics;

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

/// How many sections are named when none holds every word asked for.
const MAX_NEAREST: usize = 5;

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

/// Compare all meaningful words, including qualifiers like "Android".
/// Keep punctuation within identifiers, and accept the wrappers printed
/// by status, PulsePoint and HTTP tools.
fn topic_key(question: &str) -> Vec<String> {
    let mut words = asked_words(question);
    if let Some(first) = words.first() {
        if matches!(first.as_str(), "[pp-error]" | "[pp-warn]") {
            return vec![first.trim_matches(['[', ']']).to_string()];
        }
        if let Some(code) = first
            .strip_prefix("note[")
            .and_then(|s| s.strip_suffix(']'))
        {
            return vec![code.to_string()];
        }
        if first == "http"
            && words
                .get(1)
                .is_some_and(|w| w.len() == 3 && w.bytes().all(|c| c.is_ascii_digit()))
        {
            words.remove(0);
        }
    }
    words.retain(|w| !matches!(w.as_str(), "why" | "this" | "measure" | "find"));
    words.sort_unstable();
    words
}

fn owner(question: &str) -> Option<(&'static str, &'static str)> {
    use std::collections::BTreeMap;
    use std::sync::LazyLock;

    static INDEX: LazyLock<BTreeMap<Vec<String>, (&str, &str)>> = LazyLock::new(|| {
        topics::TOPICS
            .iter()
            .flat_map(|&(doc, heading, terms)| {
                terms
                    .iter()
                    .map(move |term| (topic_key(term), (doc, heading)))
            })
            .collect()
    });
    INDEX.get(&topic_key(question)).copied()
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

/// Words that carry no question: `how do I wrap an input` asks for `wrap`
/// and `input`.
const STOP_WORDS: [&str; 30] = [
    "a", "an", "the", "to", "of", "in", "on", "for", "how", "do", "does", "i", "is", "are", "with",
    "and", "or", "my", "what", "when", "where", "which", "can", "it", "its", "from", "by", "as",
    "be", "that",
];

/// Words a reader uses for one thing. A section that says `props` answers a
/// question about `bindings`, less surely than one that says `bindings`.
const SYNONYMS: [&[&str]; 14] = [
    &["binding", "prop", "attribute", "attr"],
    &["wrap", "wrapper", "reusable", "reuse", "component"],
    &["input", "field", "textbox"],
    &["duplicate", "copy", "repeat", "reuse", "twice"],
    &["helper", "util", "utility", "shared", "module", "function"],
    &["money", "currency", "price", "amount"],
    &["picker", "calendar", "datepicker", "date"],
    &["dialog", "modal", "overlay", "popup"],
    &["focus", "autofocus"],
    &["scope", "closure", "context"],
    &["child", "children", "slot"],
    &["handler", "event", "callback", "listener"],
    &["list", "loop", "row", "iterate"],
    &["error", "failure", "refusal", "refuse"],
];

/// A word without the endings that do not change what it names: `wrapping`,
/// `wrapped` and `wraps` are `wrap`.
fn stem(word: &str) -> String {
    let mut word = word.trim_matches('.').to_string();
    for ending in ["ing", "ed", "es", "s"] {
        if word.len() > ending.len() + 2 && word.ends_with(ending) {
            word.truncate(word.len() - ending.len());
            break;
        }
    }
    // `wrapp` from `wrapping`, and `attribut` for `attribute` and what is
    // left of `attributes`.
    let bytes = word.as_bytes();
    if bytes.len() > 3
        && (bytes[bytes.len() - 1] == bytes[bytes.len() - 2] || bytes[bytes.len() - 1] == b'e')
    {
        word.pop();
    }
    word
}

/// The stems of a text's words, where a word is letters and digits:
/// `pp.rpc` holds `rpc`, `tag's` holds `tag`, and a code such as
/// `RAHTI_UNKNOWN_NAME` holds each of its words.
fn stems(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(stem)
        .collect()
}

/// The words of a question that ask for something.
fn asked_words(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in query.to_lowercase().split_whitespace() {
        let word = word.trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | ',' | '?' | '!'));
        if word.is_empty() || STOP_WORDS.contains(&word) || out.iter().any(|had| had == word) {
            continue;
        }
        out.push(word.to_string());
    }
    out
}

/// How one asked word is found in a piece of text: how often as itself, and
/// whether a word used for the same thing is there.
fn word_hits(asked: &str, text: &str, stems: &[String]) -> (usize, bool) {
    // A word written as code is found as written: `pp-ref`, `pp.state`,
    // `wait_for_text`.
    if asked.contains(|c: char| !c.is_alphanumeric()) {
        return (text.matches(asked).count(), false);
    }
    let wanted = stem(asked);
    let exact = stems.iter().filter(|stem| **stem == wanted).count();
    if exact > 0 {
        return (exact, false);
    }
    let holds = |group: &[&str], word: &str| group.iter().any(|entry| stem(entry) == word);
    let alike = SYNONYMS
        .iter()
        .filter(|group| holds(group, &wanted))
        .any(|group| stems.iter().any(|stem| holds(group, stem)));
    (0, alike)
}

/// How well a section answers a search: which of the asked words it holds,
/// and a score to order sections that hold the same number.
fn query_match<'a>(section: &Section, asked: &'a [String]) -> (Vec<&'a str>, usize) {
    if asked.is_empty() {
        return (Vec::new(), 0);
    }
    let text = section.text.to_lowercase();
    let stems = stems(&text);
    let heading = section.heading.to_lowercase();
    let heading_stems = self::stems(&heading);
    let mut matched = Vec::new();
    let mut score = 0;
    for word in asked {
        let (exact, alike) = word_hits(word, &text, &stems);
        if exact == 0 && !alike {
            continue;
        }
        matched.push(word.as_str());
        score += if exact > 0 { 10 + 3 * exact.min(5) } else { 4 };
        let (in_heading, alike_in_heading) = word_hits(word, &heading, &heading_stems);
        if in_heading > 0 {
            score += 25;
        } else if alike_in_heading {
            score += 8;
        }
    }
    // Of two sections that hold the words, the shorter is about them; a
    // long inventory mentions everything.
    (matched, score.saturating_sub(section.text.len() / 1_500))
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

    // A heading that answers the topic is the answer; words found in the
    // text order the headings that tie.
    let asked = asked_words(query.unwrap_or_default());
    let mut scored: Vec<(usize, &Section)> = Vec::new();
    if let Some(topic) = topic {
        scored = within
            .iter()
            .map(|section| {
                let by_query = query_match(section, &asked).1;
                (topic_score(section, topic) * 1_000, by_query, *section)
            })
            .filter(|(by_topic, _, _)| *by_topic > 0)
            .map(|(by_topic, by_query, section)| (by_topic + by_query, section))
            .collect();
    }
    // Prefer the owning section to incidental mentions. An exact topic
    // still wins, and an absent optional guide leaves normal search intact.
    if let Some((document, heading)) = topic.or(query).and_then(owner)
        && let Some(&target) = within
            .iter()
            .find(|s| s.document == document && s.heading == heading)
        && !topic.is_some_and(|name| scored.iter().any(|(_, s)| topic_score(s, name) == 1_000))
    {
        scored.retain(|(_, s)| s.document != document || s.heading != heading);
        scored.push((usize::MAX, target));
    }
    if scored.is_empty() && !asked.is_empty() {
        let found: Vec<(Vec<&str>, usize, &Section)> = within
            .iter()
            .map(|section| {
                let (matched, score) = query_match(section, &asked);
                (matched, score, *section)
            })
            .filter(|(matched, _, _)| !matched.is_empty())
            .collect();
        // A section that holds every word answers. When none does, the
        // sections that hold most of them are named, and none is shown: a
        // screen of the wrong section reads as the answer.
        scored = found
            .iter()
            .filter(|(matched, _, _)| matched.len() == asked.len())
            .map(|(_, score, section)| (*score, *section))
            .collect();
        if scored.is_empty() {
            let mut near = found;
            near.sort_by_key(|(matched, score, _)| std::cmp::Reverse((matched.len(), *score)));
            let nearest: Vec<Value> = near
                .iter()
                .take(MAX_NEAREST)
                .map(|(matched, _, section)| {
                    json!({
                        "document": section.document,
                        "file": format!("{DIR}/{}.md", section.document),
                        "heading": section.heading,
                        "line": section.line,
                        "matched": matched,
                    })
                })
                .collect();
            if !nearest.is_empty() {
                return json!({
                    "found": false,
                    "message": "no section holds every word; these are the nearest",
                    "nearest": nearest,
                    "next": "ask for one by its heading, with its document: `topic` and `document`",
                });
            }
        }
    }
    scored.sort_by_key(|scored| std::cmp::Reverse(scored.0));

    let Some((_, best)) = scored.first() else {
        return json!({
            "found": false,
            "message": "no section matches; call with no arguments for every document's \
                        headings, or search with other words",
            "nearest": [],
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
        let nearest = answer["nearest"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for section in nearest {
            let matched: Vec<&str> = section["matched"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            out.push_str(&format!(
                "  {}:{}  {}  (has: {})\n",
                section["file"].as_str().unwrap_or(""),
                section["line"],
                section["heading"].as_str().unwrap_or(""),
                matched.join(", ")
            ));
        }
        if let Some(first) = nearest.first() {
            out.push_str(&format!(
                "\nRead one: cargo rahti docs {} --in {}\n",
                first["heading"].as_str().unwrap_or(""),
                first["document"].as_str().unwrap_or("")
            ));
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
