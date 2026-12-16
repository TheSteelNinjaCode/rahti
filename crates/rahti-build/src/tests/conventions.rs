use std::path::Path;

use serde_json::json;

use super::*;

const DOC: &str = "# PulsePoint\n\nIntro.\n\n## Bindings\n\nA binding renders text.\n\n\
### Forms\n\nA form submit sends `FormData` through `pp.rpc`.\n\n```js\n# not a heading\n\
const x = 1;\n```\n\n### Lists\n\nA list is a `<template pp-for>` with a key.\n\n\
## Typed Scripts\n\nEvery script is type-checked. A form handler is typed.\n";

fn all() -> Vec<Section> {
    let mut all = sections("pulsepoint", DOC);
    all.extend(sections(
        "routing",
        "# Routing\n\n## Pages\n\nA page is `page.rs`.\n\n## Forms of a route\n\nNone.\n",
    ));
    all
}

#[test]
fn a_document_is_read_as_sections() {
    let all = sections("pulsepoint", DOC);
    let headings: Vec<&str> = all.iter().map(|s| s.heading.as_str()).collect();
    assert_eq!(
        headings,
        ["PulsePoint", "Bindings", "Forms", "Lists", "Typed Scripts"],
        "a `#` in a fenced block is code"
    );
    let bindings = &all[1];
    assert_eq!(bindings.level, 2);
    assert_eq!(bindings.line, 5);
    assert_eq!(bindings.text, "## Bindings\n\nA binding renders text.");
    assert_eq!(bindings.subsections, ["Forms", "Lists"]);
    assert!(all[2].text.contains("# not a heading"));
    assert_eq!(all[0].subsections, ["Bindings", "Typed Scripts"]);
}

/// A topic names a heading and gets that section alone, not the file.
#[test]
fn a_topic_returns_one_section() {
    let answer = lookup(
        &all(),
        &Request {
            topic: Some("forms"),
            ..Request::default()
        },
    );
    assert_eq!(answer["found"], true);
    assert_eq!(answer["document"], "pulsepoint");
    assert_eq!(answer["heading"], "Forms", "the exact heading wins");
    assert_eq!(answer["file"], "docs/conventions/pulsepoint.md");
    assert_eq!(answer["line"], 9);
    let text = answer["text"].as_str().unwrap();
    assert!(text.starts_with("### Forms"), "{text}");
    assert!(!text.contains("### Lists"), "{text}");
    assert!(!text.contains("Typed Scripts"), "{text}");
    assert_eq!(answer["otherMatches"][0]["heading"], "Forms of a route");
}

#[test]
fn a_document_narrows_the_search() {
    let answer = lookup(
        &all(),
        &Request {
            document: Some("routing.md"),
            topic: Some("forms"),
            ..Request::default()
        },
    );
    assert_eq!(answer["heading"], "Forms of a route");

    let missing = lookup(
        &all(),
        &Request {
            document: Some("nope"),
            ..Request::default()
        },
    );
    assert_eq!(missing["found"], false);
    assert_eq!(missing["documents"], json!(["pulsepoint", "routing"]));
}

/// A search finds the section that holds every word, heading or not.
#[test]
fn a_query_searches_the_text() {
    let answer = lookup(
        &all(),
        &Request {
            query: Some("FormData rpc"),
            ..Request::default()
        },
    );
    assert_eq!(answer["heading"], "Forms");

    let none = lookup(
        &all(),
        &Request {
            query: Some("websocket"),
            ..Request::default()
        },
    );
    assert_eq!(none["found"], false);
    assert_eq!(none["nearest"], json!([]));
}

const KIT: &str = "# Components\n\n## Client Props\n\nA tag's props arrive in `bindings`.\n\n\
## Wrapping a Native Input\n\nA component keeps the `<input>` and adds a label.\n\n\
## Children\n\nChildren are wrapped for their owner. See `pp-ref` on an element.\n";

fn kit() -> Vec<Section> {
    let mut all = all();
    all.extend(sections("components", KIT));
    all
}

/// A word is found by what it names: `wrapping` answers `wrap`, and a
/// section that says `props` answers a question about attributes. The words
/// that ask nothing are set aside.
#[test]
fn a_query_finds_a_word_in_its_other_forms() {
    let search = |query: &str| {
        lookup(
            &kit(),
            &Request {
                query: Some(query),
                ..Request::default()
            },
        )
    };
    assert_eq!(
        search("how do I wrap an input")["heading"],
        "Wrapping a Native Input"
    );
    assert_eq!(
        search("wrapped inputs")["heading"],
        "Wrapping a Native Input"
    );
    assert_eq!(search("tag attributes")["heading"], "Client Props");
    // `wrap` is not found inside `wrapped` by accident of spelling alone:
    // the section whose heading says it comes first.
    assert_eq!(search("wrap")["heading"], "Wrapping a Native Input");
    // A word written as code is found as written.
    assert_eq!(search("pp-ref")["heading"], "Children");
}

/// When no section holds every word, the nearest are named with their
/// place and the words they do hold, and no section's text is shown.
#[test]
fn a_query_nothing_holds_whole_names_the_nearest() {
    let answer = lookup(
        &kit(),
        &Request {
            query: Some("wrap input websocket"),
            ..Request::default()
        },
    );
    assert_eq!(answer["found"], false);
    assert!(answer["text"].is_null());
    let nearest = answer["nearest"].as_array().unwrap();
    assert!(!nearest.is_empty() && nearest.len() <= 5, "{answer}");
    assert_eq!(nearest[0]["heading"], "Wrapping a Native Input");
    assert_eq!(nearest[0]["file"], "docs/conventions/components.md");
    assert_eq!(nearest[0]["line"], 7);
    assert_eq!(nearest[0]["matched"], json!(["wrap", "input"]));

    let text = describe(&answer);
    assert!(
        text.starts_with("no section holds every word; these are the nearest\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "  docs/conventions/components.md:7  Wrapping a Native Input  (has: wrap, input)\n"
        ),
        "{text}"
    );
    assert!(
        text.ends_with("Read one: cargo rahti docs Wrapping a Native Input --in components\n"),
        "{text}"
    );
}

/// With nothing asked the answer is the outline, which is what to ask
/// from.
#[test]
fn no_request_is_the_outline() {
    let answer = lookup(&all(), &Request::default());
    assert_eq!(answer["documents"][0]["document"], "pulsepoint");
    assert_eq!(
        answer["documents"][0]["headings"],
        json!(["PulsePoint", "  Bindings", "  Typed Scripts"]),
        "the whole set lists two levels"
    );
    let one = lookup(
        &all(),
        &Request {
            document: Some("pulsepoint"),
            ..Request::default()
        },
    );
    assert_eq!(
        one["documents"][0]["headings"],
        json!([
            "PulsePoint",
            "  Bindings",
            "    Forms",
            "    Lists",
            "  Typed Scripts"
        ])
    );
    let text = describe(&answer);
    assert!(
        text.contains("docs/conventions/routing.md\n  Routing\n    Pages\n"),
        "{text}"
    );
}

#[test]
fn an_answer_reads_as_text() {
    let answer = lookup(
        &all(),
        &Request {
            topic: Some("Bindings"),
            ..Request::default()
        },
    );
    let text = describe(&answer);
    assert!(
        text.starts_with("docs/conventions/pulsepoint.md:5\n\n## Bindings\n"),
        "{text}"
    );
    assert!(text.contains("Subsections:\n  Forms\n  Lists\n"), "{text}");
}

/// The real documents: every one is read, and a heading the guides cite
/// answers.
#[test]
fn the_workspace_documents_answer() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let all = read(&root).expect("the convention documents");
    let answer = lookup(
        &all,
        &Request {
            topic: Some("Typed Scripts"),
            ..Request::default()
        },
    );
    assert_eq!(answer["document"], "pulsepoint");
    assert_eq!(answer["heading"], "Typed Scripts");
    assert!(answer["text"].as_str().unwrap().len() <= MAX_TEXT);
}

/// The questions an agent asked while building an application, against the
/// real documents: each is answered, or names where to look.
#[test]
fn the_workspace_documents_answer_a_question_in_its_own_words() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let all = read(&root).expect("the convention documents");
    let search = |query: &str| {
        lookup(
            &all,
            &Request {
                query: Some(query),
                ..Request::default()
            },
        )
    };
    for (query, heading) in [
        ("wrap input", "Wrapping a Native Input"),
        ("date picker", "Native Pickers and Controls"),
        ("shared helper functions", "Shared Client Helpers"),
        ("format money", "Shared Client Helpers"),
        ("duplicate function", "Write It Once"),
        ("repeated cards", "Reuse repeated UI"),
    ] {
        let answer = search(query);
        let named: Vec<&str> = std::iter::once(&answer["heading"])
            .chain(
                answer["otherMatches"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(3)
                    .map(|other| &other["heading"]),
            )
            .chain(
                answer["nearest"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|near| &near["heading"]),
            )
            .filter_map(Value::as_str)
            .collect();
        assert!(named.contains(&heading), "`{query}` named {named:?}");
    }
    // A name written as code is found as written, underscores included.
    assert_eq!(search("wait_for_text")["document"], "testing");
    for query in ["pp-ref autofocus dialog", "spread bindings inner element"] {
        let answer = search(query);
        assert!(
            answer["found"] == true || !answer["nearest"].as_array().unwrap().is_empty(),
            "`{query}` was answered with nothing"
        );
    }
}

/// The workspace guide's rules, each `N. …` under "Non-Negotiable
/// Conventions", as written.
fn guide_rules() -> Vec<(usize, String)> {
    let guide = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../AGENTS.md"))
        .expect("the workspace AGENTS.md");
    let start = guide
        .find("## Non-Negotiable Conventions")
        .expect("the rules section");
    let body = &guide[start..];
    let end = body[3..].find("\n## ").map_or(body.len(), |at| at + 3);
    let mut rules: Vec<(usize, String)> = Vec::new();
    for line in body[..end].lines().skip(1) {
        let number = line
            .split_once(". ")
            .and_then(|(number, _)| number.parse::<usize>().ok());
        match number {
            Some(number) => rules.push((number, line.to_string())),
            None => {
                if let Some((_, rule)) = rules.last_mut() {
                    rule.push('\n');
                    rule.push_str(line);
                }
            }
        }
    }
    rules
}

/// The `→ document.md "Heading", "Heading"; other.md "Heading"` pointers of
/// a rule.
fn pointers(rule: &str) -> Vec<(String, String)> {
    let Some((_, after)) = rule.split_once('→') else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for part in after.split("; ") {
        let part = part.trim();
        let Some((document, headings)) = part.split_once(".md ") else {
            continue;
        };
        for heading in headings.split("\", \"") {
            out.push((
                document.trim().to_string(),
                heading.trim().trim_matches('"').to_string(),
            ));
        }
    }
    out
}

/// The guide is read whole before the first edit, so each rule is the rule
/// itself and a pointer to the one section that holds its detail: a rule
/// stays within its budget, the guide within its own, and every pointer names
/// a section that exists, so `cargo rahti docs` finds it.
#[test]
fn every_workspace_rule_is_short_and_points_at_a_section_that_exists() {
    const RULE_WORDS: usize = 80;
    const GUIDE_WORDS: usize = 4_500;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let all = read(&root).unwrap();
    let rules = guide_rules();
    assert_eq!(
        rules.iter().map(|(number, _)| *number).collect::<Vec<_>>(),
        (1..=rules.len()).collect::<Vec<_>>(),
        "the rules are numbered from 1 without a gap"
    );
    for (number, rule) in &rules {
        let words = rule.split_whitespace().count();
        assert!(
            words <= RULE_WORDS,
            "rule {number} is {words} words:\n{rule}"
        );
        let pointed = pointers(rule);
        assert!(
            !pointed.is_empty(),
            "rule {number} points at no section:\n{rule}"
        );
        for (document, heading) in pointed {
            assert!(
                all.iter()
                    .any(|section| section.document == document && section.heading == heading),
                "rule {number} points at {document}.md \"{heading}\", which does not exist"
            );
        }
    }
    let guide = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let words = guide.split_whitespace().count();
    assert!(words <= GUIDE_WORDS, "AGENTS.md is {words} words");
}

#[test]
fn a_rule_pointer_names_each_document_and_heading() {
    let rule = "7. A rule.\n   → a.md \"One\", \"Two: `x`\"; b-c.md \"Three\"";
    assert_eq!(
        pointers(rule),
        [
            ("a".to_string(), "One".to_string()),
            ("a".to_string(), "Two: `x`".to_string()),
            ("b-c".to_string(), "Three".to_string()),
        ]
    );
    assert!(pointers("8. No pointer.").is_empty());
}
