use super::*;

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-scripts-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("public/js")).unwrap();
    fs::write(root.join(CONFIG_PATH), "{}").unwrap();
    root
}

/// A project-local `tsc` that prints `output` and exits with `code`, the way
/// `npm install --save-dev typescript` puts one in `node_modules/.bin`.
fn fake_tsc(root: &Path, output: &str, code: i32) {
    let bin = root.join("node_modules/.bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(root.join("tsc-output.txt"), output).unwrap();
    if cfg!(windows) {
        fs::write(
            bin.join("tsc.cmd"),
            format!("@type tsc-output.txt\r\n@exit /b {code}\r\n"),
        )
        .unwrap();
    } else {
        let script = bin.join("tsc");
        fs::write(
            &script,
            format!("#!/bin/sh\ncat tsc-output.txt\nexit {code}\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

#[test]
fn a_located_error_is_read_with_its_position() {
    let errors =
        parse("public/js/drive-store.js(10,48): error TS2300: Duplicate identifier 'Storage'.\n");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["file"], "public/js/drive-store.js");
    assert_eq!(errors[0]["line"], 10);
    assert_eq!(errors[0]["column"], 48);
    assert_eq!(errors[0]["code"], "TS2300");
    assert_eq!(errors[0]["message"], "Duplicate identifier 'Storage'.");
}

#[test]
fn an_indented_line_continues_the_message_before_it() {
    let errors = parse(
        "public/js/a.js(2,5): error TS2322: Type 'string' is not assignable.\n  \
         Type 'string' is not assignable to type 'number'.\n",
    );
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0]["message"],
        "Type 'string' is not assignable.\nType 'string' is not assignable to type 'number'."
    );
}

#[test]
fn an_error_without_a_file_is_the_projects() {
    let errors = parse("error TS5023: Unknown compiler option 'nope'.\n");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["file"], CONFIG_PATH);
    assert_eq!(errors[0]["code"], "TS5023");
}

#[test]
fn a_parenthesised_directory_does_not_confuse_the_position() {
    let errors = parse("public/js (old)/a.js(3,1): error TS1005: ';' expected.\n");
    assert_eq!(errors[0]["file"], "public/js (old)/a.js");
    assert_eq!(errors[0]["line"], 3);
}

#[test]
fn without_a_jsconfig_there_is_nothing_to_check() {
    let root = project("no-config");
    fs::remove_file(root.join(CONFIG_PATH)).unwrap();
    assert_eq!(report(&root)["status"], "skipped");
    assert_eq!(report(&root)["stale"], false);
}

#[test]
fn a_project_with_no_compiler_fails_rather_than_skips() {
    let root = project("no-compiler");
    // Only when no `tsc` is on this machine's PATH either can the absence be
    // observed; where one is installed the check simply runs.
    if find_tsc(&root).is_some() {
        return;
    }
    let result = run(&root);
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["errorCount"], 1);
    assert!(result["tool"].is_null());
    assert!(
        result["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("npm install")
    );
    assert!(
        result["next"]
            .as_str()
            .unwrap()
            .contains("Install TypeScript")
    );
}

#[test]
fn every_error_is_listed() {
    let root = project("many");
    let output: String = (1..=120)
        .map(|line| {
            format!("public/js/a.js({line},1): error TS2304: Cannot find name 'x{line}'.\n")
        })
        .collect();
    fake_tsc(&root, &output, 2);
    let result = run(&root);
    assert_eq!(result["errorCount"], 120);
    assert_eq!(result["errors"].as_array().unwrap().len(), 120);
}

/// The same error at the same place, reported more than once, is listed once.
#[test]
fn a_repeated_error_is_listed_once() {
    let root = project("repeated");
    let line = "public/js/a.js(3,5): error TS2304: Cannot find name 'x'.\n";
    let output =
        format!("{line}{line}public/js/a.js(4,5): error TS2304: Cannot find name 'y'.\n{line}");
    fake_tsc(&root, &output, 2);
    let result = run(&root);
    assert_eq!(result["errorCount"], 2, "{result}");
}

#[test]
fn a_project_never_checked_needs_a_check() {
    let root = project("unchecked");
    assert_eq!(report(&root)["status"], "unchecked");
    assert_eq!(report(&root)["stale"], true);
}

#[test]
fn errors_are_recorded_and_go_stale_when_a_script_changes() {
    let root = project("failed");
    fake_tsc(
        &root,
        "public/js/a.js(1,7): error TS2300: Duplicate identifier 'Storage'.\n",
        2,
    );
    let result = run(&root);
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["errorCount"], 1);
    assert_eq!(result["stale"], false);
    assert!(
        result["tool"]
            .as_str()
            .unwrap()
            .starts_with("node_modules/.bin/tsc")
    );

    // Read back by another process, the way `status` and MCP read it.
    let recorded = report(&root);
    assert_eq!(recorded["errors"][0]["file"], "public/js/a.js");
    assert_eq!(report(&root)["stale"], false);

    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(root.join("public/js/a.js"), "// @ts-check\n").unwrap();
    assert_eq!(report(&root)["stale"], true);
    assert_eq!(report(&root)["stale"], true);
}

#[test]
fn a_check_goes_stale_when_the_server_contracts_change() {
    let root = project("contracts-changed");
    fake_tsc(&root, "", 0);
    assert_eq!(run(&root)["stale"], false);
    assert_eq!(report(&root)["stale"], false);

    // A Cargo build rewrote the declarations: an rpc changed its signature.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(root.join(CONTRACTS_PATH), "declare namespace Rahti {}\n").unwrap();
    assert_eq!(report(&root)["stale"], true);
    assert_eq!(report(&root)["stale"], true);
}

#[test]
fn a_clean_check_passes() {
    let root = project("passed");
    fake_tsc(&root, "", 0);
    let result = run(&root);
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(result["errorCount"], 0);
}

#[test]
fn a_failure_tsc_cannot_place_is_still_an_error() {
    let root = project("crashed");
    fake_tsc(&root, "something went badly wrong\n", 1);
    let result = run(&root);
    assert_eq!(result["status"], "failed");
    assert_eq!(result["errors"][0]["file"], CONFIG_PATH);
    assert!(
        result["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("something went badly wrong")
    );
}

const TEMPLATE: &str = "pub fn page() -> Html {\n    html! {\n        <div>\n            <script>r##\"\n                const total = rows.lenght;\n            \"##</script>\n        </div>\n    }\n}\n";

fn template_project(name: &str, jsconfig: &str) -> PathBuf {
    let root = project(name);
    fs::write(root.join(CONFIG_PATH), jsconfig).unwrap();
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(root.join("src/app/page.rs"), TEMPLATE).unwrap();
    root
}

#[test]
fn an_error_in_a_templates_script_is_reported_on_the_rust_file() {
    let root = template_project(
        "template",
        r#"{ "include": ["public/js/**/*.js", ".rahti/check/*.js"] }"#,
    );
    fake_tsc(
        &root,
        ".rahti/check/src_app_page_rs.0.js(3,36): error TS2339: Property 'lenght' does not exist on type 'any[]'.\n",
        2,
    );
    let result = run(&root);
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["templateScripts"], 1);
    assert_eq!(result["errorCount"], 1);
    let error = &result["errors"][0];
    assert_eq!(error["file"], "src/app/page.rs");
    assert_eq!(error["line"], 5);
    assert_eq!(error["column"], 36);
    assert_eq!(error["code"], "TS2339");
    assert_eq!(error["checked"], ".rahti/check/src_app_page_rs.0.js");
    assert!(
        root.join(".rahti/check/src_app_page_rs.0.js").is_file(),
        "the script is written for the compiler to read"
    );
    assert!(
        result["next"]
            .as_str()
            .unwrap()
            .contains("cargo rahti restart")
    );

    // Editing the Rust file is editing a script.
    assert_eq!(report(&root)["stale"], false);
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(root.join("src/app/page.rs"), "pub fn page() {}\n").unwrap();
    assert_eq!(report(&root)["stale"], true);
}

/// A passed check lists each server value it could not type with its place
/// and the reason, and a pass that is reused lists them again.
#[test]
fn an_open_server_value_is_recorded_with_its_place_and_reason() {
    let root = project("open-values");
    fs::write(
        root.join(CONFIG_PATH),
        r#"{ "include": ["public/js/**/*.js", ".rahti/check/*.js"] }"#,
    )
    .unwrap();
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(
        root.join("src/app/page.rs"),
        "pub fn page(session: Session, limit: u32) -> Html {\n    let rows = session.projects();\n    html! {\n        <div>\n            <script>r##\"\n                const limit = pp.props.limit;\n                const rows = pp.props.rows;\n            \"##</script>\n        </div>\n    }\n}\n",
    )
    .unwrap();
    fake_tsc(&root, "", 0);

    for result in [run(&root), run(&root), report(&root)] {
        assert_eq!(result["status"], "passed", "{result}");
        assert_eq!(result["serverValues"]["typed"], 1);
        assert_eq!(result["serverValues"]["open"], 1);
        assert_eq!(
            result["serverValues"]["openValues"],
            json!([{
                "file": "src/app/page.rs",
                "line": 7,
                "column": 30,
                "expression": "pp.props.rows",
                "name": "rows",
                "boundLine": 2,
                "reason": "`rows` is bound on line 2 from a method call, which states no type: \
                           write `let rows: Type = …;`",
                "scriptUnplaced": false,
            }])
        );
    }
}

#[test]
fn templates_a_jsconfig_leaves_out_are_reported_rather_than_passed() {
    let root = template_project("left-out", r#"{ "include": ["public/js/**/*.js"] }"#);
    fake_tsc(&root, "", 0);
    let result = run(&root);
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["errors"][0]["file"], CONFIG_PATH);
    assert!(
        result["errors"][0]["message"]
            .as_str()
            .unwrap()
            .contains("\".rahti/check/*.js\"")
    );
}

#[test]
fn a_project_with_no_template_scripts_needs_no_include() {
    let root = project("no-templates");
    fake_tsc(&root, "", 0);
    let result = run(&root);
    assert_eq!(result["status"], "passed", "{result}");
    assert_eq!(result["templateScripts"], 0);
}

/// The fake compiler prints whatever `tsc-output.txt` holds when it runs, so
/// changing that file without changing an input shows whether it ran.
#[test]
fn a_pass_is_reused_while_the_compiler_would_read_the_same_thing() {
    let root = project("reused");
    fs::write(root.join("public/js/a.js"), "// @ts-check\n").unwrap();
    fake_tsc(&root, "", 0);
    let first = run(&root);
    assert_eq!(first["status"], "passed", "{first}");

    let error = "public/js/a.js(1,1): error TS2304: Cannot find name 'nope'.\n";
    fs::write(root.join("tsc-output.txt"), error).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let second = run(&root);
    assert_eq!(
        second["status"], "passed",
        "the compiler was not run: {second}"
    );
    assert_eq!(second["inputs"], first["inputs"]);
    assert_eq!(second["stale"], false);
    assert!(second["checkedAtMs"].as_u64() > first["checkedAtMs"].as_u64());

    // A script changed: the compiler runs, and its answer is the result.
    fs::write(root.join("public/js/a.js"), "// @ts-check\nnope;\n").unwrap();
    let third = run(&root);
    assert_eq!(third["status"], "failed", "{third}");
    assert_ne!(third["inputs"], first["inputs"]);

    // A failure is never reused: the compiler runs again on the same inputs.
    fs::write(root.join("tsc-output.txt"), "").unwrap();
    let fourth = run(&root);
    assert_eq!(fourth["status"], "passed", "{fourth}");
    assert_eq!(fourth["inputs"], third["inputs"]);
}

#[test]
fn a_changed_contract_or_config_is_a_changed_input() {
    let root = project("inputs");
    fake_tsc(&root, "", 0);
    let first = run(&root)["inputs"].clone();

    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::write(root.join(CONTRACTS_PATH), "declare namespace Rahti {}\n").unwrap();
    let with_contracts = run(&root)["inputs"].clone();
    assert_ne!(with_contracts, first);

    fs::write(root.join(CONFIG_PATH), "{ \"compilerOptions\": {} }").unwrap();
    assert_ne!(run(&root)["inputs"], with_contracts);
}

/// What is checked changes between releases while no file in the project
/// does, so a pass another version of the checker recorded is not this
/// one's answer.
#[test]
fn a_record_from_another_checker_is_stale() {
    let root = project("other-checker");
    fake_tsc(&root, "", 0);
    assert_eq!(run(&root)["stale"], false);
    assert_eq!(report(&root)["checker"], env!("CARGO_PKG_VERSION"));

    let path = root.join(RECORD_PATH);
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record["checker"] = json!("0.0.0");
    fs::write(&path, record.to_string()).unwrap();
    assert_eq!(report(&root)["stale"], true);

    // Running it again is this checker's own answer.
    assert_eq!(run(&root)["stale"], false);
    assert_eq!(report(&root)["stale"], false);
}
