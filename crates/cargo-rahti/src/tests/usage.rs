use super::*;

/// The lines of `text` under the heading `heading`, up to the next heading:
/// a line that starts at the margin and ends with a colon.
fn section<'a>(text: &'a str, heading: &str) -> Vec<&'a str> {
    text.lines()
        .skip_while(|line| *line != heading)
        .skip(1)
        .take_while(|line| line.starts_with(' ') || line.is_empty())
        .collect()
}

/// Every command the dispatcher runs has a line under `USAGE:`. A command
/// is added to `COMMANDS`, so one left out of the usage text fails here.
#[test]
fn the_usage_lists_every_command() {
    let usage = usage();
    let listed = section(&usage, "USAGE:");
    assert!(!listed.is_empty(), "the usage text has no `USAGE:` section");
    for (name, _) in COMMANDS {
        if name.starts_with("__") {
            continue;
        }
        let line = format!("    cargo rahti {name}");
        assert!(
            listed
                .iter()
                .any(|written| *written == line || written.starts_with(&format!("{line} "))),
            "`cargo rahti {name}` runs, and `USAGE:` does not list it:\n{usage}"
        );
    }
}

/// And the other way: a line under `USAGE:` names a command that runs.
#[test]
fn the_usage_lists_no_command_that_does_not_run() {
    let usage = usage();
    for line in section(&usage, "USAGE:") {
        let Some(rest) = line.trim().strip_prefix("cargo rahti ") else {
            assert!(line.trim().is_empty(), "`{line}` is not a command line");
            continue;
        };
        let name = rest.split_whitespace().next().unwrap_or_default();
        assert!(
            command(name).is_some(),
            "`USAGE:` lists `cargo rahti {name}`, which is not a command"
        );
    }
}

/// A command the tool calls on itself is not one to document.
#[test]
fn an_internal_command_is_not_listed() {
    let usage = usage();
    for (name, _) in COMMANDS {
        if name.starts_with("__") {
            assert!(!usage.contains(name), "`{name}` is in the usage text");
        }
    }
}

/// Everything `generate` writes is listed three times, and each list is
/// held to the table `generate` runs from: a line under `USAGE:`, an entry
/// under `GENERATE:`, and an entry in `cargo rahti generate --help`.
#[test]
fn the_usage_lists_everything_generate_writes() {
    let usage = usage();
    let commands = section(&usage, "USAGE:");
    let described = section(&usage, "GENERATE:");
    let help: Vec<&str> = generate::USAGE.lines().collect();
    let entry = |lines: &[&str], name: &str| {
        let line = format!("    {name}");
        lines
            .iter()
            .any(|written| *written == line || written.starts_with(&format!("{line} ")))
    };
    for (name, _) in generate::WRITES {
        let line = format!("    cargo rahti generate {name}");
        assert!(
            commands
                .iter()
                .any(|written| *written == line || written.starts_with(&format!("{line} "))),
            "`USAGE:` does not list `cargo rahti generate {name}`:\n{usage}"
        );
        assert!(
            entry(&described, name),
            "`GENERATE:` does not describe `{name}`:\n{usage}"
        );
        assert!(
            entry(&help, name),
            "`cargo rahti generate --help` does not describe `{name}`:\n{}",
            generate::USAGE
        );
    }
}

/// A usage line for `generate` names something `generate` writes.
#[test]
fn the_usage_lists_nothing_generate_does_not_write() {
    let usage = usage();
    for line in section(&usage, "USAGE:") {
        let Some(rest) = line.trim().strip_prefix("cargo rahti generate ") else {
            continue;
        };
        let name = rest.split_whitespace().next().unwrap_or_default();
        assert!(
            generate::WRITES.iter().any(|(known, _)| *known == name),
            "`USAGE:` lists `cargo rahti generate {name}`, which generate does not write"
        );
    }
}

/// `cargo rahti <command> --help` is that command's part of the usage text,
/// for every command that reads its own arguments.
#[test]
fn every_command_answers_help_with_its_own_part() {
    for (name, _) in COMMANDS {
        if name.starts_with("__") {
            continue;
        }
        let help = help_for(name);
        assert!(
            help.starts_with(&format!("cargo rahti {name}")),
            "`{name}`: {help}"
        );
        assert!(help.lines().count() > 2, "`{name}` has no section: {help}");
    }
    let check = help_for("check");
    assert!(check.contains("One verdict on the source"), "{check}");
    assert!(
        !check.contains("DOCS:") && !check.contains("Prints one section"),
        "{check}"
    );
    let status = help_for("status");
    assert!(status.contains("--json"), "{status}");
    assert!(help_for("docs").contains("--in <document>"));
}

/// A mistyped command costs one line, and it says what was meant.
#[test]
fn an_unknown_command_names_what_was_meant() {
    for (asked, meant) in [
        ("history", "Did you mean `context history` or `db history`?"),
        ("histroy", "Did you mean `context history` or `db history`?"),
        ("diagnos", "Did you mean `diagnose`?"),
        ("contxt", "Did you mean `context`?"),
        ("doctor", "`doctor` is not a cargo-rahti command."),
    ] {
        let said = super::unknown(asked);
        assert!(said.contains(meant), "{asked}: {said}");
        assert!(said.lines().count() == 1 && said.len() < 240, "{said}");
    }
    assert!(!super::unknown("zzzzzz").contains("Did you mean"));
    assert!(!super::unknown("launch").contains("__launch"));
}

/// What a synopsis line is about: the command, and for `generate` what it
/// writes.
fn command_key(line: &str) -> Option<String> {
    let mut words = line.trim().strip_prefix("cargo rahti ")?.split_whitespace();
    let first = words.next()?;
    if first == "generate" {
        return Some(format!("generate {}", words.next()?));
    }
    Some(first.to_string())
}

/// The `--options` a synopsis line names.
fn options(line: &str) -> Vec<&str> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .filter(|word| word.starts_with("--") && word.len() > 2)
        .collect()
}

/// "Every command" in `configuration-and-tooling.md` is the usage text's
/// `USAGE:` block as a project's agent reads it: the same commands, each with
/// every option the usage text gives it.
#[test]
fn the_document_lists_every_command_and_option() {
    let document = include_str!("../../assets/docs/configuration-and-tooling.md");
    let written: Vec<&str> = document
        .lines()
        .skip_while(|line| *line != "### Every command")
        .skip_while(|line| *line != "```text")
        .skip(1)
        .take_while(|line| *line != "```")
        .collect();
    assert!(written.len() > 20, "no synopsis under \"Every command\"");
    let usage = usage();
    let listed = section(&usage, "USAGE:");
    for line in &listed {
        let Some(key) = command_key(line) else {
            continue;
        };
        let lines: Vec<&str> = written
            .iter()
            .copied()
            .filter(|written| command_key(written).as_deref() == Some(key.as_str()))
            .collect();
        assert!(
            !lines.is_empty(),
            "`cargo rahti {key}` is in the usage text and not under \"Every command\""
        );
        // The section sends a reader to `testing.md` for the options of these.
        if matches!(key.as_str(), "stress" | "profile") {
            continue;
        }
        for option in options(line) {
            assert!(
                lines.iter().any(|line| options(line).contains(&option)),
                "`cargo rahti {key}` takes `{option}`, which \"Every command\" leaves out"
            );
        }
    }
    for line in &written {
        let Some(key) = command_key(line) else {
            continue;
        };
        if key == "help" || key.starts_with('-') {
            continue;
        }
        assert!(
            listed
                .iter()
                .any(|listed| command_key(listed).as_deref() == Some(key.as_str())),
            "\"Every command\" lists `cargo rahti {key}`, which the usage text does not"
        );
    }
}
