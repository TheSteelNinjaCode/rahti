use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use fluent_syntax::ast;
use fluent_syntax::parser;
use unic_langid::LanguageIdentifier;

use crate::{I18n, I18nResource};

/// Where the catalogs are when `i18n.dir` does not say.
const DEFAULT_DIR: &str = "lang";

/// The directory of the translation catalogs of the project at `root`, which
/// the build embeds: `i18n.dir`, or `lang`. `None` for a project with no
/// `i18n`.
pub fn catalog_dir(root: &Path) -> Option<PathBuf> {
    let config = fs::read_to_string(root.join(crate::CONFIG_PATH)).ok()?;
    let config = serde_json::from_str::<serde_json::Value>(&config).ok()?;
    let i18n = config["i18n"].as_object()?;
    let dir = i18n.get("dir").and_then(|value| value.as_str());
    Some(root.join(dir.unwrap_or(DEFAULT_DIR)))
}

pub fn parse(value: &serde_json::Value) -> Option<I18n> {
    let raw = value.get("i18n")?;
    let object = raw
        .as_object()
        .unwrap_or_else(|| panic!("rahti: i18n must be an object"));
    // Both keys are required, as `rahti.schema.json` says: which languages an
    // application serves is not something a build can guess.
    let required = |key: &str| {
        object.get(key).unwrap_or_else(|| {
            panic!(
                "rahti: i18n.{key} is missing.\n  \
                 An `i18n` object names both keys: \
                 `\"i18n\": {{ \"locales\": [\"en\"], \"default\": \"en\" }}`."
            )
        })
    };
    let default = canonical(
        required("default")
            .as_str()
            .unwrap_or_else(|| panic!("rahti: i18n.default must be a string")),
        "i18n.default",
    );
    let locales = required("locales")
        .as_array()
        .unwrap_or_else(|| panic!("rahti: i18n.locales must be an array"))
        .iter()
        .map(|value| {
            canonical(
                value
                    .as_str()
                    .unwrap_or_else(|| panic!("rahti: every i18n.locales entry must be a string")),
                "i18n.locales",
            )
        })
        .collect::<Vec<_>>();
    if locales.is_empty() {
        panic!("rahti: i18n.locales must contain at least one locale");
    }
    let unique = locales.iter().collect::<HashSet<_>>();
    if unique.len() != locales.len() {
        panic!("rahti: i18n.locales contains a duplicate locale");
    }
    if !locales.contains(&default) {
        panic!("rahti: i18n.default `{default}` is not listed in i18n.locales");
    }

    let mut fallbacks = Vec::new();
    if let Some(raw) = object.get("fallbacks") {
        let raw = raw
            .as_object()
            .unwrap_or_else(|| panic!("rahti: i18n.fallbacks must be an object"));
        for (locale, chain) in raw {
            let locale = canonical(locale, "i18n.fallbacks key");
            if !locales.contains(&locale) {
                panic!("rahti: i18n fallback source `{locale}` is not a configured locale");
            }
            let chain = chain
                .as_array()
                .unwrap_or_else(|| panic!("rahti: i18n.fallbacks.{locale} must be an array"))
                .iter()
                .map(|value| {
                    let fallback = canonical(
                        value.as_str().unwrap_or_else(|| {
                            panic!("rahti: every fallback for `{locale}` must be a string")
                        }),
                        "i18n fallback",
                    );
                    if !locales.contains(&fallback) {
                        panic!(
                            "rahti: fallback `{fallback}` for `{locale}` is not in i18n.locales"
                        );
                    }
                    fallback
                })
                .collect::<Vec<_>>();
            fallbacks.push((locale, chain));
        }
    }
    fallbacks.sort_by(|a, b| a.0.cmp(&b.0));
    reject_cycles(&fallbacks);

    let dir = object
        .get("dir")
        .and_then(|value| value.as_str())
        .unwrap_or(DEFAULT_DIR)
        .to_string();
    Some(I18n {
        default,
        locales,
        fallbacks,
        dir,
        resources: Vec::new(),
    })
}

fn canonical(value: &str, field: &str) -> String {
    value
        .parse::<LanguageIdentifier>()
        .unwrap_or_else(|_| panic!("rahti: {field} `{value}` is not a valid locale identifier"))
        .to_string()
}

fn reject_cycles(fallbacks: &[(String, Vec<String>)]) {
    for (locale, chain) in fallbacks {
        let mut seen = HashSet::new();
        for fallback in chain {
            if fallback == locale || !seen.insert(fallback) {
                panic!(
                    "rahti: i18n fallback chain for `{locale}` repeats `{fallback}` or falls back to itself"
                );
            }
        }
    }
}

pub fn scan(config: &mut I18n) {
    let root = Path::new(&config.dir);
    if !root.exists() {
        panic!(
            "rahti: i18n is configured, but its catalog directory `{}` does not exist",
            config.dir
        );
    }
    let mut resources = Vec::new();
    for locale in &config.locales {
        let directory = root.join(locale);
        if !directory.is_dir() {
            panic!(
                "rahti: locale `{locale}` has no catalog directory `{}`",
                directory.display()
            );
        }
        collect(&directory, locale, &mut resources);
    }
    resources.sort_by(|a, b| a.path.cmp(&b.path));

    // A locale's messages and terms are one set of names to the bundle the
    // server builds: `brand` and `-brand` are the same entry there.
    let mut identifiers: HashMap<(String, String), (String, String)> = HashMap::new();
    for resource in &resources {
        let parsed = parser::parse(resource.source.as_str()).unwrap_or_else(|(_, errors)| {
            panic!("rahti: {} is not valid Fluent: {:?}", resource.path, errors)
        });
        for entry in parsed.body {
            let (name, written) = match entry {
                ast::Entry::Message(message) => {
                    (message.id.name, format!("message `{}`", message.id.name))
                }
                ast::Entry::Term(term) => (term.id.name, format!("term `-{}`", term.id.name)),
                _ => continue,
            };
            let key = (resource.locale.clone(), name.to_string());
            let here = (resource.path.clone(), written.clone());
            let Some((first, earlier)) = identifiers.insert(key, here) else {
                continue;
            };
            if earlier == written {
                panic!(
                    "rahti: Fluent {written} for `{}` is declared in both {first} and {}",
                    resource.locale, resource.path
                );
            }
            panic!(
                "rahti: Fluent {earlier} in {first} and {written} in {} share one name for `{}`.\n  \
                 A locale's messages and terms are one set of names: rename one.",
                resource.path, resource.locale
            );
        }
    }
    config.resources = resources;
}

/// What `NUMBER` takes after the number, with whether the value is a number.
const NUMBER_OPTIONS: &[(&str, bool)] = &[
    ("useGrouping", false),
    ("type", false),
    ("minimumIntegerDigits", true),
    ("minimumFractionDigits", true),
    ("maximumFractionDigits", true),
];

/// One function call in a catalog that shows no text at run time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogProblem {
    pub path: String,
    pub line: u64,
    pub message: String,
}

/// The function calls in every catalog under `root` that Rahti cannot make:
/// a message holding one is treated as missing, so its key is shown. Nothing
/// for a project with no `i18n`, or a catalog that does not parse, which the
/// build refuses.
pub fn catalog_problems(root: &Path) -> Vec<CatalogProblem> {
    let Some(directory) = catalog_dir(root) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    catalogs(&directory, &mut files);
    files
        .iter()
        .flat_map(|path| {
            let source = fs::read_to_string(path).unwrap_or_default();
            let name = path.strip_prefix(root).unwrap_or(path);
            call_problems(&name.to_string_lossy().replace('\\', "/"), &source)
        })
        .collect()
}

fn catalogs(directory: &Path, output: &mut Vec<PathBuf>) {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            catalogs(&path, output);
        } else if path.extension().is_some_and(|extension| extension == "ftl") {
            output.push(path);
        }
    }
}

fn call_problems(path: &str, source: &str) -> Vec<CatalogProblem> {
    let Ok(parsed) = parser::parse(source) else {
        return Vec::new();
    };
    let mut wrong = Vec::new();
    for entry in &parsed.body {
        let (value, attributes) = match entry {
            ast::Entry::Message(message) => (message.value.as_ref(), &message.attributes),
            ast::Entry::Term(term) => (Some(&term.value), &term.attributes),
            _ => continue,
        };
        for pattern in value
            .into_iter()
            .chain(attributes.iter().map(|attribute| &attribute.value))
        {
            in_pattern(pattern, &mut wrong);
        }
    }
    let mut problems: Vec<CatalogProblem> = Vec::new();
    for (written, message) in wrong {
        // The syntax tree carries no place: the slice it borrowed does.
        let at = written.as_ptr() as usize - source.as_ptr() as usize;
        problems.push(CatalogProblem {
            path: path.to_string(),
            line: 1 + source[..at].matches('\n').count() as u64,
            message,
        });
    }
    problems
}

fn in_pattern<'a>(pattern: &ast::Pattern<&'a str>, wrong: &mut Vec<(&'a str, String)>) {
    for element in &pattern.elements {
        if let ast::PatternElement::Placeable { expression } = element {
            in_expression(expression, wrong);
        }
    }
}

fn in_expression<'a>(expression: &ast::Expression<&'a str>, wrong: &mut Vec<(&'a str, String)>) {
    match expression {
        ast::Expression::Inline(inline) => in_inline(inline, wrong),
        ast::Expression::Select { selector, variants } => {
            in_inline(selector, wrong);
            for variant in variants {
                in_pattern(&variant.value, wrong);
            }
        }
    }
}

fn in_inline<'a>(inline: &ast::InlineExpression<&'a str>, wrong: &mut Vec<(&'a str, String)>) {
    let (id, arguments) = match inline {
        ast::InlineExpression::Placeable { expression } => {
            return in_expression(expression, wrong);
        }
        ast::InlineExpression::FunctionReference { id, arguments } => (id, arguments),
        _ => return,
    };
    if id.name != "NUMBER" {
        wrong.push((
            id.name,
            format!(
                "`{}()` is no function of a catalog, so its message shows its key. `NUMBER` is \
                 the only one: format the value in Rust and pass it as text",
                id.name
            ),
        ));
        return;
    }
    if arguments.positional.len() != 1 {
        wrong.push((
            id.name,
            "`NUMBER` takes one value, then its options: `NUMBER($count)`".to_string(),
        ));
    }
    for argument in &arguments.named {
        let name = argument.name.name;
        let is_number = matches!(argument.value, ast::InlineExpression::NumberLiteral { .. });
        match NUMBER_OPTIONS.iter().find(|(known, _)| *known == name) {
            None => {
                let known: Vec<String> = NUMBER_OPTIONS
                    .iter()
                    .map(|(name, _)| format!("`{name}`"))
                    .collect();
                wrong.push((
                    name,
                    format!(
                        "`NUMBER` reads no option `{name}`: it has no effect. It takes {}",
                        known.join(", ")
                    ),
                ));
            }
            Some((_, number)) if *number != is_number => wrong.push((
                name,
                format!(
                    "`{name}` has no effect as written: its value is {}",
                    match (*number, name) {
                        (true, _) => "a number, `2`",
                        (false, "type") => "`\"cardinal\"` or `\"ordinal\"`, in quotes",
                        (false, _) => "`\"true\"` or `\"false\"`, in quotes",
                    }
                ),
            )),
            Some(_) => {}
        }
    }
    for argument in &arguments.positional {
        in_inline(argument, wrong);
    }
}

fn collect(directory: &Path, locale: &str, output: &mut Vec<I18nResource>) {
    let mut paths = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("rahti: cannot read {}: {error}", directory.display()))
        .map(|entry| {
            entry
                .expect("rahti: catalog directory entry disappeared")
                .path()
        })
        .collect::<Vec<PathBuf>>();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect(&path, locale, output);
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("ftl") {
            let source = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("rahti: cannot read {}: {error}", path.display()));
            output.push(I18nResource {
                locale: locale.to_string(),
                path: path.to_string_lossy().replace('\\', "/"),
                source,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Tree;

    fn configured(tree: &Tree) -> I18n {
        I18n {
            default: "en".into(),
            locales: vec!["en".into(), "es".into()],
            fallbacks: vec![("es".into(), vec!["en".into()])],
            dir: tree.path().to_string_lossy().into_owned(),
            resources: Vec::new(),
        }
    }

    #[test]
    fn catalogs_are_validated_sorted_and_loaded() {
        let tree = Tree::new("i18n-catalogs");
        tree.file("en/z.ftl", "z = Last")
            .file("en/nested/a.ftl", "a = First")
            .file("es/app.ftl", "a = Primero");
        let mut config = configured(&tree);
        scan(&mut config);
        assert_eq!(config.resources.len(), 3);
        assert!(config.resources[0].path.ends_with("en/nested/a.ftl"));
        assert_eq!(config.resources[2].locale, "es");
    }

    /// A call Rahti cannot make is named with its file and line, and what it
    /// can is not.
    #[test]
    fn a_call_a_catalog_cannot_make_is_named() {
        let tree = Tree::new("i18n-calls");
        tree.file(
            "rahti.config.json",
            r#"{"i18n":{"locales":["en"],"default":"en"}}"#,
        )
        .file(
            "lang/en/app.ftl",
            "fine = { NUMBER($n, minimumFractionDigits: 2, useGrouping: \"false\") }\n\
                 place = { NUMBER($n, type: \"ordinal\") ->\n    [one] { $n }st\n   \
                 *[other] { DATETIME($n) }\n }\n\
                 money = { NUMBER($n, currency: \"EUR\") }\n\
                 digits = { NUMBER($n, maximumFractionDigits: \"2\") }\n\
                 none = { NUMBER() }\n",
        );
        let said: Vec<(u64, String)> = catalog_problems(tree.path())
            .into_iter()
            .map(|problem| {
                assert_eq!(problem.path, "lang/en/app.ftl");
                (problem.line, problem.message)
            })
            .collect();
        let expected = [
            (4, "`DATETIME()` is no function of a catalog"),
            (6, "`NUMBER` reads no option `currency`"),
            (
                7,
                "`maximumFractionDigits` has no effect as written: its value is a number",
            ),
            (8, "`NUMBER` takes one value"),
        ];
        assert_eq!(said.len(), expected.len(), "{said:?}");
        for ((line, message), (at, start)) in said.iter().zip(expected) {
            assert_eq!(*line, at, "{message}");
            assert!(message.starts_with(start), "{message}");
        }
        // A project with no `i18n` has no catalog to read.
        let plain = Tree::new("i18n-none");
        plain
            .file("rahti.config.json", "{}")
            .file("lang/en/a.ftl", "a = { X() }");
        assert_eq!(catalog_problems(plain.path()), []);
    }

    #[test]
    #[should_panic(expected = "is declared in both")]
    fn duplicate_messages_in_one_locale_are_refused() {
        let tree = Tree::new("i18n-duplicate");
        tree.file("en/a.ftl", "same = First")
            .file("en/b.ftl", "same = Second")
            .file("es/app.ftl", "same = Otro");
        scan(&mut configured(&tree));
    }

    /// The bundle the server builds refuses a repeated term as it refuses a
    /// repeated message, so the build is where it is said.
    #[test]
    #[should_panic(expected = "Fluent term `-brand` for `en` is declared in both")]
    fn duplicate_terms_in_one_locale_are_refused() {
        let tree = Tree::new("i18n-duplicate-term");
        tree.file("en/a.ftl", "-brand = Acme")
            .file("en/b.ftl", "-brand = Acme Corp")
            .file("es/app.ftl", "-brand = Acme");
        scan(&mut configured(&tree));
    }

    #[test]
    #[should_panic(expected = "share one name for `en`")]
    fn a_term_named_as_a_message_is_refused() {
        let tree = Tree::new("i18n-term-and-message");
        tree.file("en/a.ftl", "brand = Acme\n-brand = Acme")
            .file("es/app.ftl", "brand = Acme");
        scan(&mut configured(&tree));
    }

    #[test]
    #[should_panic(expected = "is not valid Fluent")]
    fn malformed_fluent_is_refused() {
        let tree = Tree::new("i18n-invalid");
        tree.file("en/app.ftl", "message = {")
            .file("es/app.ftl", "message = Bien");
        scan(&mut configured(&tree));
    }
}
