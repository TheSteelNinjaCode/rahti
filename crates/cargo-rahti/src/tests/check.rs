use std::path::Path;

use serde_json::json;

use super::*;

fn root() -> &'static Path {
    Path::new(r"C:\work\app")
}

fn message(value: serde_json::Value) -> String {
    json!({ "reason": "compiler-message", "message": value }).to_string()
}

/// A refusal `html!` words carries its code, and the next step is the
/// command that explains it.
#[test]
fn a_rahti_refusal_is_placed_and_points_at_its_explanation() {
    let line = message(json!({
        "level": "error",
        "code": null,
        "message": "rahti[RAHTI_UNKNOWN_NAME]: this binding reads `nmae`, a name nothing gives it.",
        "spans": [{
            "file_name": r"C:\work\app\src\app\page.rs",
            "line_start": 12, "column_start": 9, "is_primary": true,
        }],
        "children": [],
    }));
    let problem = compiler_problem(&line, root()).expect("a problem");
    assert_eq!(problem.step, "build");
    assert_eq!(problem.severity, "error");
    assert_eq!(problem.file, "src/app/page.rs");
    assert_eq!((problem.line, problem.column), (12, 9));
    assert_eq!(problem.code, "RAHTI_UNKNOWN_NAME");
    assert_eq!(problem.next, "cargo rahti explain RAHTI_UNKNOWN_NAME");
}

/// A trait diagnostic names its explanation in a note, which is a child.
#[test]
fn a_trait_error_takes_its_code_from_the_note() {
    let line = message(json!({
        "level": "error",
        "code": { "code": "E0277" },
        "message": "`Row` cannot be written into a `<script>` with `@{…}`",
        "spans": [{ "file_name": "src/app/page.rs", "line_start": 4, "column_start": 5, "is_primary": true }],
        "children": [
            { "level": "note", "message": "run: cargo rahti explain RAHTI_RENDER_JS" },
        ],
    }));
    let problem = compiler_problem(&line, root()).expect("a problem");
    assert_eq!(problem.code, "RAHTI_RENDER_JS");
    assert_eq!(problem.next, "cargo rahti explain RAHTI_RENDER_JS");
}

/// A name in a script's `@{…}` is placed on its own line, not on the line the
/// script's string starts.
#[test]
fn an_error_in_a_script_is_placed_where_the_name_is() {
    let line = |name: &str| {
        message(json!({
            "level": "error",
            "code": { "code": "E0425" },
            "message": format!("cannot find value `{name}` in this scope"),
            "spans": [{ "file_name": "src/app/page.rs", "line_start": 6, "line_end": 9,
                "column_start": 21, "is_primary": true, "text": [
                    { "text": "            <script>r##\"" },
                    { "text": "                const total = 1;" },
                    { "text": "                const all = @{totals.len()} + @{total};" },
                    { "text": "            \"##</script>" },
                ] }],
            "children": [],
        }))
    };
    let place = |name: &str| {
        let problem = compiler_problem(&line(name), root()).expect("a problem");
        (problem.line, problem.column)
    };
    assert_eq!(place("total"), (8, 49));
    assert_eq!(place("totals"), (8, 31));
    assert_eq!(place("elsewhere"), (6, 21));
}

/// The imports of a template that was refused are not reported as unused; a
/// file whose templates expanded still is.
#[test]
fn a_refused_template_hides_its_unused_imports() {
    let said = |level: &str, code: &str, text: &str, file: &str| {
        let line = message(json!({
            "level": level, "code": { "code": code }, "message": text, "children": [],
            "spans": [{ "file_name": file, "line_start": 1, "column_start": 1, "is_primary": true }],
        }));
        compiler_problem(&line, root()).expect("a problem")
    };
    let import = "unused import: `crate::components::card::Card`";
    let mut problems = vec![
        said(
            "error",
            "",
            "rahti[RAHTI_QUOTED_HANDLER]: no",
            "src/app/page.rs",
        ),
        said("warning", "unused_imports", import, "src/app/page.rs"),
        said("warning", "unused_imports", import, "src/app/about/page.rs"),
    ];
    drop_imports_of_refused_templates(&mut problems);
    let files: Vec<&str> = problems.iter().map(|p| p.file.as_str()).collect();
    assert_eq!(files, ["src/app/page.rs", "src/app/about/page.rs"]);
}

/// A crash of the compiler is not an error at a line of the source.
#[test]
fn a_compiler_crash_says_to_run_the_command_again() {
    let line = message(json!({
        "level": "error",
        "code": null,
        "message": "internal compiler error: encountered incremental compilation error with evaluate_obligation(9d)",
        "spans": [],
        "children": [{ "level": "help", "message": "to work around this issue, run `cargo clean -p app` or `cargo clean`" }],
    }));
    let problem = compiler_problem(&line, root()).expect("a problem");
    assert_eq!(problem.code, "compiler-crash");
    assert!(problem.next.contains("again"), "{}", problem.next);
}

/// A warning is a problem, and an unused item is told to go.
#[test]
fn a_warning_fails_the_check() {
    let line = message(json!({
        "level": "warning",
        "code": { "code": "dead_code" },
        "message": "function `Unused` is never used",
        "spans": [{ "file_name": "src/components/unused.rs", "line_start": 3, "column_start": 8, "is_primary": true }],
        "children": [],
    }));
    let problem = compiler_problem(&line, root()).expect("a problem");
    assert_eq!(problem.severity, "warning");
    assert_eq!(problem.code, "dead_code");
    assert!(
        problem.next.contains("delete the unused item"),
        "{}",
        problem.next
    );

    let mut report = Report::default();
    report.finish("build", String::new(), vec![problem]);
    assert!(!report.ok());
}

/// An ordinary rustc error keeps rustc's code and its first suggestion.
#[test]
fn a_rustc_error_keeps_its_code_and_help() {
    let line = message(json!({
        "level": "error",
        "code": { "code": "E0425" },
        "message": "cannot find value `nmae` in this scope",
        "spans": [
            { "file_name": "src/lib.rs", "line_start": 1, "column_start": 1, "is_primary": false },
            { "file_name": "src/app/page.rs", "line_start": 7, "column_start": 21, "is_primary": true },
        ],
        "children": [{ "level": "help", "message": "a local variable with a similar name exists: `name`" }],
    }));
    let problem = compiler_problem(&line, root()).expect("a problem");
    assert_eq!(problem.file, "src/app/page.rs");
    assert_eq!(problem.code, "E0425");
    assert_eq!(
        problem.next,
        "a local variable with a similar name exists: `name` (rustc --explain E0425)"
    );
}

/// A framework type looked for at the root of `rahti` is answered with the
/// line to write. A name the framework does not have keeps rustc's words.
#[test]
fn an_import_from_the_wrong_place_says_the_line_to_write() {
    let next = |text: &str| {
        let line = message(json!({
            "level": "error",
            "code": { "code": "E0432" },
            "message": text,
            "spans": [{ "file_name": "src/components/leaf.rs", "line_start": 2, "column_start": 13, "is_primary": true }],
            "children": [],
        }));
        compiler_problem(&line, root()).expect("a problem").next
    };
    assert_eq!(
        next("unresolved imports `rahti::Prop`, `crate::rahti::Callback`"),
        "write `use crate::rahti::client::{Callback, Prop};`"
    );
    assert_eq!(
        next("unresolved imports `rahti::Socket`, `rahti::Prop`"),
        "write `use crate::rahti::client::Prop;` and `use crate::rahti::ws::Socket;`"
    );
    for other in [
        "unresolved import `rahti::Porp`",
        "unresolved imports `rahti::Prop`, `crate::components::Leaf`",
    ] {
        assert_eq!(next(other), "rustc --explain E0432", "{other}");
    }
}

/// Each type is public in the module the line names.
#[test]
fn the_framework_types_are_where_the_import_says() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rahti/src");
    for (module, names) in IN_A_MODULE {
        let source = std::fs::read_to_string(src.join(format!("{module}.rs"))).unwrap();
        for name in *names {
            let declared = source.contains(&format!("pub struct {name}"));
            let exported = source.split("pub use ").skip(1).any(|item| {
                item.split(';')
                    .next()
                    .unwrap_or("")
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| word == *name)
            });
            assert!(declared || exported, "rahti::{module} has no `{name}`");
        }
    }
}

/// A component prop with no `Default` is told what to declare, and any other
/// missing `Default` keeps rustc's own words.
#[test]
fn a_prop_without_a_default_says_what_to_declare() {
    let problem = |message_text: &str, child: &str| {
        let line = message(json!({
            "level": "error",
            "code": { "code": "E0277" },
            "message": message_text,
            "spans": [{ "file_name": "src/app/page.rs", "line_start": 11, "column_start": 14, "is_primary": true }],
            "children": [{ "level": "help", "message": child }],
        }));
        compiler_problem(&line, root()).expect("a problem")
    };
    let borrowed = problem(
        "the trait bound `&Item: std::default::Default` is not satisfied",
        "the trait `std::default::Default` is conditionally implemented for `StructProp<__RahtiP0>`",
    );
    assert_eq!(borrowed.code, "E0277");
    assert!(
        borrowed
            .next
            .contains("`Option<&Item>` and pass `@{Some(…)}`, or take the value owned"),
        "{}",
        borrowed.next
    );
    let owned = problem(
        "the trait bound `Item: Default` is not satisfied",
        "required by a bound in `a_tag_may_leave_out_this_prop_so_its_type_has_a_default`",
    );
    assert!(
        owned
            .next
            .contains("`Option<Item>` and pass `@{Some(…)}`, or derive `Default` on the type"),
        "{}",
        owned.next
    );
    let other = problem(
        "the trait bound `Item: Default` is not satisfied",
        "consider annotating `Item` with `#[derive(Default)]`",
    );
    assert_eq!(
        other.next,
        "consider annotating `Item` with `#[derive(Default)]` (rustc --explain E0277)"
    );
}

/// rustc's closing lines and cargo's other records are not problems.
#[test]
fn summaries_and_artifacts_are_not_problems() {
    for text in [
        "aborting due to 2 previous errors",
        "1 warning emitted",
        "3 warnings emitted",
    ] {
        let line =
            message(json!({ "level": "error", "message": text, "spans": [], "children": [] }));
        assert_eq!(compiler_problem(&line, root()), None, "{text}");
    }
    let artifact =
        json!({ "reason": "compiler-artifact", "target": { "name": "app" } }).to_string();
    assert_eq!(compiler_problem(&artifact, root()), None);
    let note =
        message(json!({ "level": "note", "message": "see above", "spans": [], "children": [] }));
    assert_eq!(compiler_problem(&note, root()), None);
}

#[test]
fn the_code_is_read_from_either_spelling() {
    assert_eq!(
        explain_code("rahti[RAHTI_SLOT]: children are the `children: Html` argument"),
        Some("RAHTI_SLOT")
    );
    assert_eq!(
        explain_code("…\n  run: cargo rahti explain RAHTI_PROP_MISSING"),
        Some("RAHTI_PROP_MISSING")
    );
    assert_eq!(explain_code("rahti: a plain message"), None);
    assert_eq!(explain_code("set RAHTI_DEV=1"), None);
}

const TEST_OUTPUT: &str = r"
running 3 tests
test app_tests::pages::the_home_page_renders ... ok
test app_tests::rpc::the_hello_rpc_answers ... FAILED
test app_tests::rpc::an_unknown_rpc_name_is_refused ... ok

failures:

---- app_tests::rpc::the_hello_rpc_answers stdout ----

thread 'app_tests::rpc::the_hello_rpc_answers' (1234) panicked at src\tests\rpc.rs:14:5:
assertion `left == right` failed: the rpc did not answer
  left: 404
 right: 200
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    app_tests::rpc::the_hello_rpc_answers

test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s

running 4 tests
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";

/// A failed test is one problem, at its panic, with the command that runs
/// it alone.
#[test]
fn a_failed_test_is_placed_at_its_panic() {
    let (passed, problems) = test_failures(TEST_OUTPUT, root());
    assert_eq!(passed, 6);
    assert_eq!(problems.len(), 1);
    let problem = &problems[0];
    assert_eq!(problem.step, "tests");
    assert_eq!(problem.file, "src/tests/rpc.rs");
    assert_eq!((problem.line, problem.column), (14, 5));
    assert_eq!(problem.code, "test");
    assert!(
        problem.message.starts_with(
            "`app_tests::rpc::the_hello_rpc_answers` failed: assertion `left == right` failed"
        ),
        "{}",
        problem.message
    );
    assert!(
        problem.message.contains("right: 200"),
        "{}",
        problem.message
    );
    assert!(
        !problem.message.contains("RUST_BACKTRACE"),
        "{}",
        problem.message
    );
    assert_eq!(
        problem.next,
        "cargo test app_tests::rpc::the_hello_rpc_answers"
    );
}

#[test]
fn rustfmt_names_the_files_that_differ() {
    let files = rustfmt_files(
        "C:\\work\\app\\src\\app\\page.rs\r\n\\\\?\\C:\\work\\app\\src\\lib.rs\n",
        root(),
    );
    assert_eq!(files, ["src/app/page.rs", "src/lib.rs"]);
}

/// A script error keeps the Rust place the check gave it and TypeScript's
/// code.
#[test]
fn a_script_error_is_a_problem_at_its_template() {
    let scripts = json!({
        "status": "failed",
        "errors": [{
            "file": "src/app/page.rs", "line": 21, "column": 17,
            "code": "TS2339", "message": "Property 'nmae' does not exist on type 'Row'.",
        }],
    });
    let problems = script_problems(&scripts);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].place(), "src/app/page.rs:21:17");
    assert_eq!(problems[0].code, "TS2339");
    assert!(problems[0].next.contains("Typed Scripts"));

    assert!(script_problems(&json!({ "status": "passed", "errors": [] })).is_empty());
}

/// A server value the check could not type is a note at its `@{…}` that
/// names the binding to type, and fails nothing.
#[test]
fn an_open_server_value_is_a_note_at_its_place() {
    let scripts = json!({
        "status": "passed",
        "errors": [],
        "serverValues": {
            "typed": 7,
            "open": 1,
            "openValues": [{
                "file": "src/app/page.rs", "line": 40, "column": 30,
                "expression": "rows", "name": "rows", "boundLine": 12,
                "reason": "`rows` is bound on line 12 from a method call, which states no \
                           type: write `let rows: Type = …;`",
            }],
        },
    });
    let problems = script_problems(&scripts);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].severity, "note");
    assert_eq!(problems[0].code, "server-value-open");
    assert_eq!(problems[0].place(), "src/app/page.rs:40:30");
    assert!(problems[0].message.contains("`@{rows}`"));
    assert!(
        problems[0]
            .message
            .contains("bound on line 12 from a method call")
    );
    assert!(problems[0].next.contains("Typed server values"));

    let mut report = Report::default();
    report.finish("scripts", String::new(), problems);
    assert!(report.ok(), "a note fails nothing");
}

/// A server on old source is a note whose next step is the restart: said,
/// and not a failure, because applying the edit comes after the check. A
/// page error recorded before the latest edits is also a note until restart,
/// whereas a page error on current source is a hard error, and a warning is not.
#[test]
fn a_stale_server_is_a_note_and_a_page_error_is_a_problem() {
    let status = json!({
        "running": true,
        "stale": true,
        "changedFiles": ["src/app/page.rs", "src/lib.rs"],
        "browser": { "problems": [
            {
                "level": "error", "routes": ["/board", "/"], "count": 3,
                "message": "save is not defined", "at": ["src/app/board/page.rs:14"],
            },
            { "level": "warn", "routes": ["/board"], "count": 1, "message": "slow" },
        ]},
        "jobs": null,
    });
    let problems = server_problems(&status);
    assert_eq!(problems.len(), 2);
    assert_eq!(problems[0].code, "stale");
    assert_eq!(problems[0].severity, "note");
    assert_eq!(problems[0].file, "src/app/page.rs");
    assert!(problems[0].next.starts_with("cargo rahti restart"));
    assert_eq!(problems[1].code, "stale-browser");
    assert_eq!(problems[1].severity, "note");
    assert_eq!(
        problems[1].message,
        "/board, / reported ×3: save is not defined"
    );
    // The line the failing code was written on, as an editor links it.
    assert_eq!(problems[1].place(), "src/app/board/page.rs:14:1");

    let live_error = json!({
        "running": true,
        "stale": false,
        "changedFiles": [],
        "browser": { "problems": [
            {
                "level": "error", "routes": ["/board"], "count": 1,
                "message": "save is not defined", "at": ["src/app/board/page.rs:14"],
            },
        ]},
        "jobs": null,
    });
    let live = server_problems(&live_error);
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].code, "browser");
    assert_eq!(live[0].severity, "error");

    let current = json!({ "running": true, "stale": false, "changedFiles": [], "browser": { "problems": [] } });
    assert!(server_problems(&current).is_empty());
}

/// An uncaught error fails the check as a logged one does, and so does a
/// route that still owes an answer for an error from before the last
/// restart. A page that was not painted while it was tested, and the pages
/// nothing loaded, are said as notes.
#[test]
fn an_uncaught_error_is_a_problem_and_an_unpainted_page_is_a_note() {
    let status = json!({
        "running": true,
        "stale": false,
        "changedFiles": [],
        "browser": {
            "problems": [{ "level": "uncaught", "routes": ["/board"], "count": 1, "message": "boom" }],
            "unresolved": [{
                "route": "/todo",
                "problems": [{ "level": "error", "message": "broken" }],
            }],
            "notes": [
                {
                    "code": "untested",
                    "routes": ["/a"],
                    "message": "1 of 3 page route(s) were not loaded under this boot",
                    "next": "load each route your change can reach",
                },
                {
                    "code": "no-frame",
                    "cause": "hidden",
                    "routes": ["/sales"],
                    "message": "no animation frame has run since the last load of 1 route(s): /sales",
                    "next": "show the page, reload it, and test again",
                },
            ],
        },
    });
    let problems = server_problems(&status);
    assert_eq!(problems.len(), 4);
    assert_eq!(problems[0].code, "browser");
    assert_eq!(problems[0].severity, "error");
    assert_eq!(problems[0].message, "/board reported: boom");
    assert_eq!(problems[1].code, "unresolved");
    assert_eq!(problems[1].severity, "error");
    assert_eq!(
        problems[1].message,
        "/todo reported an error before the last restart and has not been loaded since: broken"
    );
    assert_eq!(problems[2].code, "untested");
    assert_eq!(problems[2].severity, "note");
    assert_eq!(problems[3].code, "no-frame");
    assert_eq!(problems[3].severity, "note");
    assert_eq!(
        problems[3].message,
        "no animation frame has run since the last load of 1 route(s): /sales"
    );
    assert_eq!(problems[3].next, "show the page, reload it, and test again");
}

/// One line a check, every problem with its next step, one verdict; and the
/// same content as JSON.
#[test]
fn the_summary_and_the_json_say_the_same() {
    let mut report = Report::default();
    report.finish("fmt", String::new(), Vec::new());
    report.finish(
        "build",
        String::new(),
        vec![Problem {
            step: "build",
            severity: "error",
            file: "src/app/page.rs".to_string(),
            line: 12,
            column: 9,
            code: "RAHTI_UNKNOWN_NAME".to_string(),
            message: "rahti[RAHTI_UNKNOWN_NAME]: this binding reads `nmae`.\n  Declare it."
                .to_string(),
            next: "cargo rahti explain RAHTI_UNKNOWN_NAME".to_string(),
        }],
    );
    report.skip("tests", "the build has errors");
    report.finish("scripts", "3 template script(s)".to_string(), Vec::new());
    report.skip("server", "no development server is running");

    let text = report.describe();
    assert!(text.contains("fmt      ok\n"), "{text}");
    assert!(text.contains("build    1 problem\n"), "{text}");
    assert!(
        text.contains("tests    skipped: the build has errors\n"),
        "{text}"
    );
    assert!(
        text.contains("scripts  ok (3 template script(s))\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "src/app/page.rs:12:9 error[RAHTI_UNKNOWN_NAME] rahti[RAHTI_UNKNOWN_NAME]: this \
             binding reads `nmae`.\n      Declare it.\n    next: cargo rahti explain \
             RAHTI_UNKNOWN_NAME\n"
        ),
        "{text}"
    );
    assert!(text.ends_with("FAILED: 1 problem(s). Fix them and run `cargo rahti check` again.\n"));

    let json = report.json();
    assert_eq!(json["ok"], false);
    assert_eq!(json["problemCount"], 1);
    assert_eq!(json["steps"][1]["name"], "build");
    assert_eq!(json["steps"][1]["status"], "failed");
    assert_eq!(json["steps"][1]["problems"], 1);
    assert_eq!(json["steps"][2]["status"], "skipped");
    assert_eq!(json["steps"][2]["reason"], "the build has errors");
    let problem = &json["problems"][0];
    assert_eq!(problem["file"], "src/app/page.rs");
    assert_eq!(problem["line"], 12);
    assert_eq!(problem["column"], 9);
    assert_eq!(problem["code"], "RAHTI_UNKNOWN_NAME");
    assert_eq!(problem["next"], "cargo rahti explain RAHTI_UNKNOWN_NAME");

    let mut clean = Report::default();
    clean.finish("fmt", String::new(), Vec::new());
    clean.skip("server", "no development server is running");
    assert!(clean.ok(), "a skipped check is not a failure");
    assert!(clean.describe().ends_with("OK: every check passed.\n"));
    assert_eq!(clean.json()["ok"], true);
}

/// A note is printed with its next step and counted apart: the check passes.
#[test]
fn a_note_is_said_and_does_not_fail_the_check() {
    let status = json!({
        "running": true,
        "stale": true,
        "changedFiles": ["src/app/page.rs"],
        "browser": { "problems": [] },
    });
    let mut report = Report::default();
    report.finish(
        "server",
        "running at http://127.0.0.1:3000".to_string(),
        server_problems(&status),
    );
    assert!(report.ok());
    let text = report.describe();
    assert!(
        text.contains(
            "server   ok (running at http://127.0.0.1:3000; 1 note)
"
        ),
        "{text}"
    );
    assert!(text.contains("src/app/page.rs note[stale] "), "{text}");
    assert!(text.contains("next: cargo rahti restart"), "{text}");
    assert!(
        text.ends_with(
            "OK: every check passed.
"
        ),
        "{text}"
    );
    let json = report.json();
    assert_eq!(json["ok"], true);
    assert_eq!(json["problemCount"], 0);
    assert_eq!(json["noteCount"], 1);
    assert_eq!(json["steps"][0]["status"], "passed");
    assert_eq!(json["steps"][0]["notes"], 1);
    assert_eq!(json["problems"][0]["severity"], "note");
}

/// A function written in two scripts is one problem, at the second copy,
/// naming every copy and the code that explains what to do.
#[test]
fn a_duplicated_function_is_a_problem_at_its_second_copy() {
    use rahti_build::duplicates::{Copy, Duplicate};
    let copy = |file: &str, line: usize| Copy {
        file: file.to_string(),
        line,
        column: 17,
        name: "pageOf".to_string(),
    };
    let problems = duplicate_problems(&[Duplicate {
        copies: vec![
            copy("src/app/sales/page.rs", 40),
            copy("src/app/users/page.rs", 52),
        ],
        handlers: None,
    }]);
    assert_eq!(problems.len(), 1);
    let problem = &problems[0];
    assert_eq!(problem.step, "reuse");
    assert_eq!(problem.severity, "error");
    assert_eq!(problem.code, "RAHTI_DUPLICATE_CLIENT_CODE");
    assert_eq!(problem.file, "src/app/users/page.rs");
    assert_eq!((problem.line, problem.column), (52, 17));
    assert_eq!(
        problem.message,
        "the function `pageOf` is written the same in 2 scripts: src/app/sales/page.rs:40, src/app/users/page.rs:52"
    );
    assert!(
        problem
            .next
            .ends_with("cargo rahti explain RAHTI_DUPLICATE_CLIENT_CODE")
    );
    let mut report = Report::default();
    report.finish("reuse", "2 template script(s)".to_string(), problems);
    assert!(!report.ok());
}

/// A field that loses what is typed is a note at its binding, and a 5xx given
/// on purpose is one under `server`: neither fails the check.
#[test]
fn a_field_that_loses_its_text_and_a_meant_5xx_are_notes() {
    let root = std::env::temp_dir().join(format!("rahti-check-field-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/app")).unwrap();
    std::fs::write(
        root.join("src/app/page.rs"),
        "pub fn page() -> Html {\n    html! {\n        <p>\n            <input value={name} />\n            <script>r##\"const [name] = pp.state(\\\"\\\");\"##</script>\n        </p>\n    }\n}\n",
    )
    .unwrap();
    let mut notes = field_notes(&root);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].severity, "note");
    assert_eq!(notes[0].code, "RAHTI_UNHANDLED_FIELD");
    assert_eq!(notes[0].place(), "src/app/page.rs:4:26");
    assert!(
        notes[0]
            .next
            .ends_with("cargo rahti explain RAHTI_UNHANDLED_FIELD"),
        "{}",
        notes[0].next
    );
    assert!(
        notes[0].next.contains("or write `readonly`"),
        "{}",
        notes[0].next
    );
    assert_eq!(clean_build(&notes), "no errors, no warnings");

    let status = json!({
        "running": true, "stale": false, "changedFiles": [], "serverErrors": [],
        "browser": { "problems": [] },
        "serverNotes": [{ "code": "public-error", "message": "503", "next": "nothing" }],
    });
    let server = server_problems(&status);
    assert_eq!(server.len(), 1);
    assert_eq!(
        (server[0].severity, server[0].code.as_str()),
        ("note", "public-error")
    );
    notes.extend(server);
    let mut report = Report::default();
    report.finish("build", String::new(), notes);
    assert!(report.ok(), "a note fails nothing");
    let _ = std::fs::remove_dir_all(root);
}

/// A place a socket leaves its frames untyped is a note at its line, one per
/// place however many sockets share it, and nothing where there is none.
#[test]
fn a_socket_with_untyped_frames_is_a_note() {
    let root = std::env::temp_dir().join(format!("rahti-check-socket-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(".rahti")).unwrap();
    assert!(socket_notes(&root).is_empty(), "no manifest, no note");
    let open = json!([{ "line": 12, "side": "receives", "why": "`sender()` may send a frame of any type",
        "next": "write `typed_sender::<T>()`" }]);
    let manifest = json!({
        "generatedBy": "rahti-build", "routes": [],
        "sockets": [
            { "name": "room", "file": "src/app/page.rs" },
            { "name": "lobby", "file": "src/app/page.rs" },
            { "name": "typed", "file": "src/app/page.rs" },
        ],
        "context": { "version": 1, "files": {}, "sockets": {
            "room": { "send": "string", "receive": "any", "open": open },
            "lobby": { "send": "string", "receive": "any", "open": open },
            "typed": { "send": "string", "receive": "string", "open": [] },
        } },
    });
    std::fs::write(root.join(".rahti/manifest.json"), manifest.to_string()).unwrap();
    let notes = socket_notes(&root);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = &notes[0];
    assert_eq!((note.step, note.severity), ("scripts", "note"));
    assert_eq!(note.code, "socket-frames-open");
    assert_eq!(note.place(), "src/app/page.rs:12:1");
    assert_eq!(
        note.message,
        "the frames a script receives through `room` are not typed, so nothing it does with them \
         is checked: `sender()` may send a frame of any type"
    );
    assert!(note.next.starts_with("write `typed_sender::<T>()`; see"));
    let _ = std::fs::remove_dir_all(root);
}

/// `cancelled` on an answer whose call cannot be cancelled is a type error
/// whose fix is in the call, not at the place it is reported.
#[test]
fn a_guard_for_a_call_that_cannot_be_cancelled_says_what_makes_it_so() {
    let next = |code: &str, message: &str| {
        script_problems(&json!({ "status": "failed", "errors": [
            { "file": "src/app/page.rs", "line": 4, "column": 9, "code": code, "message": message },
        ] }))[0]
            .next
            .clone()
    };
    let cancelled = next(
        "TS2339",
        "Property 'cancelled' does not exist on type 'Row[]'.",
    );
    assert!(
        cancelled.contains("`{ abortPrevious: true }`"),
        "{cancelled}"
    );
    let other = next("TS2339", "Property 'nmae' does not exist on type 'Row'.");
    assert!(other.starts_with("fix the script at that place"), "{other}");
}

/// Behaviour added to a native picker is something only a browser test that
/// reads the picker's state can cover: without one, the check says so, at
/// the line, as a note.
#[test]
fn picker_behaviour_with_no_browser_test_is_a_note() {
    let root = std::env::temp_dir().join(format!("rahti-check-picker-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/components")).unwrap();
    std::fs::create_dir_all(root.join("src/tests")).unwrap();
    std::fs::write(
        root.join("src/components/date_input.rs"),
        "fn x() {}
    wasOpen.current = event.currentTarget.matches(\":open\");
",
    )
    .unwrap();
    std::fs::write(
        root.join("src/components/plain.rs"),
        "fn y() {}
",
    )
    .unwrap();
    std::fs::write(
        root.join("src/tests/browser.rs"),
        "browser.click(\"x\");
",
    )
    .unwrap();

    let notes = picker_notes(&root);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].severity, "note");
    assert_eq!(notes[0].code, "picker-untested");
    assert_eq!(notes[0].file, "src/components/date_input.rs");
    assert_eq!((notes[0].line, notes[0].column), (2, 43));
    assert!(notes[0].next.contains("is_open"), "{}", notes[0].next);
    let mut report = Report::default();
    report.finish("tests", "3 passed".to_string(), notes);
    assert!(report.ok(), "a note fails nothing");

    // A test that reads the state covers it.
    std::fs::write(
        root.join("src/tests/browser.rs"),
        "assert!(browser.is_open(\".day\").await.unwrap());
",
    )
    .unwrap();
    assert!(picker_notes(&root).is_empty());
    let _ = std::fs::remove_dir_all(root);
}

/// A warning in a crate outside the project is not the application's to fix:
/// a path dependency's deprecation must not fail the application's check.
#[test]
fn a_warning_outside_the_project_is_not_a_problem() {
    let warning = |file: &str, level: &str| {
        message(json!({
            "level": level,
            "code": { "code": "deprecated" },
            "message": "use of deprecated function",
            "spans": [{ "file_name": file, "line_start": 3, "column_start": 8, "is_primary": true }],
            "children": [],
        }))
    };
    for file in [
        r"C:\checkouts\rahti\crates\rahti\src\a2a\client.rs",
        "/home/me/rahti/crates/rahti/src/a2a/client.rs",
        "../rahti/crates/rahti/src/a2a/client.rs",
    ] {
        assert_eq!(
            compiler_problem(&warning(file, "warning"), root()),
            None,
            "{file}"
        );
        // An error there still stops the build, and is still said.
        assert!(
            compiler_problem(&warning(file, "error"), root()).is_some(),
            "{file}"
        );
    }
    assert!(compiler_problem(&warning(r"C:\work\app\src\lib.rs", "warning"), root()).is_some());
    assert!(compiler_problem(&warning("src/lib.rs", "warning"), root()).is_some());
}

/// A test file no `mod` line declares is not compiled: its tests never run
/// and the suite stays green, so the check says so.
#[test]
fn a_test_file_no_module_declares_is_a_problem() {
    let root = std::env::temp_dir().join(format!("rahti-check-orphan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/tests/admin/reports")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(root.join(path), text).unwrap();
    write(
        "src/tests/mod.rs",
        "mod support;
use support::*;

mod pages;
pub(crate) mod admin;
// mod browser;
",
    );
    write("src/tests/support.rs", "");
    write("src/tests/pages.rs", "");
    write("src/tests/browser.rs", "");
    // A directory module, declared by the collector above it.
    write(
        "src/tests/admin/mod.rs",
        "mod users;
",
    );
    write(
        "src/tests/admin/users.rs",
        "mod inline { }
",
    );
    write("src/tests/admin/orders.rs", "");
    // A directory named after a sibling file, the other module layout.
    write(
        "src/tests/admin/reports.rs",
        "mod weekly;
",
    );
    write("src/tests/admin/reports/weekly.rs", "");

    let problems = orphan_tests(&root);
    let _ = std::fs::remove_dir_all(&root);
    let files: Vec<&str> = problems.iter().map(|p| p.file.as_str()).collect();
    assert_eq!(
        files,
        [
            "src/tests/admin/orders.rs",
            "src/tests/admin/reports.rs",
            "src/tests/browser.rs"
        ],
        "{problems:?}"
    );
    assert_eq!(problems[2].code, "test-not-compiled");
    assert!(
        problems[2].message.contains("`mod browser;`"),
        "{}",
        problems[2].message
    );
    assert!(
        problems[2].next.contains("add `mod browser;`"),
        "{}",
        problems[2].next
    );

    let mut report = Report::default();
    report.finish("tests", "3 passed".to_string(), problems);
    assert!(!report.ok(), "tests that never run fail the check");
}

/// A browser test that ran nothing is counted from what the passing run wrote.
#[test]
fn a_skipped_browser_test_is_said() {
    let stdout = "\
---- app_tests::browser::the_button_counts stdout ----
rahti browser test skipped: no Chrome, Chromium or Edge found (set RAHTI_BROWSER)

---- app_tests::pages::the_lab_renders stdout ----
";
    assert_eq!(skipped_browser_tests(stdout), 1);

    assert_eq!(tests_detail(41, 0, 0), "41 passed");
    assert!(
        tests_detail(41, 3, 0)
            .starts_with("41 passed, 3 of them browser test(s) that were skipped"),
        "{}",
        tests_detail(41, 3, 0)
    );
}

/// A test marked `#[ignore]` did not run, and the count says so.
#[test]
fn ignored_tests_are_counted() {
    let stdout = "test result: ok. 5 passed; 0 failed; 2 ignored; 0 measured\n\
                  test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured\n";
    assert_eq!(counted(stdout, " passed"), 6);
    assert_eq!(counted(stdout, " ignored"), 3);
    assert_eq!(tests_detail(6, 0, 3), "6 passed; 3 ignored and not run");
}

/// A documentation example fenced `ignore` is prose, not a skipped test.
#[test]
fn an_ignored_doc_example_is_not_an_ignored_test() {
    let stdout = concat!(
        "test tests::slow ... ignored\n",
        "test src/db.rs - db::connect (line 12) ... ignored\n",
        "test src/db.rs - db::migrate (line 40) ... ignored\n",
        "test result: ok. 5 passed; 0 failed; 1 ignored; 0 measured\n",
        "test result: ok. 0 passed; 0 failed; 2 ignored; 0 measured\n",
    );
    assert_eq!(ignored_examples(stdout), 2);
    assert_eq!(counted(stdout, " ignored") - ignored_examples(stdout), 1);
}

/// A pass with no page loaded says that no page is verified, in the
/// summary and in `--json`; a loaded page clears it.
#[test]
fn a_pass_with_no_page_loaded_says_what_it_does_not_cover() {
    let status = |loaded: u64| {
        json!({
            "running": true, "url": "http://localhost:3000",
            "browser": { "coverage": { "pages": 12, "loaded": loaded } },
        })
    };
    assert_eq!(
        server_detail(&status(3)),
        "running at http://localhost:3000, 3 of 12 page route(s) loaded"
    );
    assert_eq!(unverified(&status(3)), None);
    let none = unverified(&status(0)).expect("a caveat");
    assert!(
        none.starts_with("None of the 12 page route(s) was loaded"),
        "{none}"
    );
    let stopped = unverified(&json!({ "running": false })).expect("a caveat");
    assert!(stopped.contains("no page is verified"), "{stopped}");

    let mut report = Report::default();
    report.finish("build", String::new(), Vec::new());
    report.caveat = Some(none.clone());
    assert!(report.ok(), "a caveat never changes the verdict");
    assert!(
        report
            .describe()
            .ends_with(&format!("OK: every check passed.\n{none}\n"))
    );
    assert_eq!(report.json()["caveat"], none);
}

/// A failed check still says what held: how many tests passed.
#[test]
fn a_failed_check_keeps_its_count() {
    let mut report = Report::default();
    let (_, problems) = test_failures(TEST_OUTPUT, root());
    report.finish("tests", tests_detail(6, 0, 0), problems);
    let said = report.describe();
    assert!(said.contains("tests    1 problem (6 passed)"), "{said}");
}

/// `db.backend` and the SeaORM driver are set in two files; a project
/// switched in one and not the other is refused, wherever the feature list
/// is written.
#[test]
fn a_backend_the_manifest_does_not_enable_is_refused() {
    let postgres = "[dependencies]\nsea-orm = { version = \"2\", features = [\"macros\", \"sqlx-postgres\"] }\n\
                    sea-orm-migration = { version = \"2\", features = [\n    \"sqlx-postgres\",\n] }\n\n\
                    [dev-dependencies]\nsea-orm = { version = \"2\", features = [\"sqlx-sqlite\"] }\n";
    assert!(backend_mismatches("postgres", postgres).is_empty());

    // The test-only SQLite driver does not make the application SQLite.
    let wrong = backend_mismatches("sqlite", postgres);
    assert_eq!(wrong.len(), 2, "{wrong:?}");
    assert_eq!(wrong[0].code, "db-backend");
    assert!(wrong[0].message.contains("`sea-orm`") && wrong[0].message.contains("sqlx-sqlite"));
    assert!(wrong[1].message.contains("`sea-orm-migration`"));

    let table = "[dependencies.sea-orm]\nversion = \"2\"\nfeatures = [\"sqlx-mysql\"]\n\n[build-dependencies]\nx = \"1\"\n";
    assert!(backend_mismatches("mysql", table).is_empty());
    assert_eq!(backend_mismatches("postgres", table).len(), 1);

    // No SeaORM at all is not this check's business.
    assert!(backend_mismatches("sqlite", "[dependencies]\naxum = \"0.8\"\n").is_empty());
}

#[test]
fn performance_evidence_is_advisory() {
    let issues = server_problems(&json!({"running":true,"performanceNotes":[{
        "code":"slow-route","message":"slow document","next":"compare the timings"
    }]}));
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, "note");
    assert_eq!(issues[0].code, "slow-route");
}

#[test]
fn focused_checks_require_a_filter_and_keep_json_optional() {
    assert_eq!(check_options(&[]).unwrap(), (false, None));
    assert_eq!(
        check_options(&["--test", "app::sidebar", "--json"]).unwrap(),
        (true, Some("app::sidebar"))
    );
    assert_eq!(
        check_options(&["--json", "--test", "sidebar"]).unwrap(),
        (true, Some("sidebar"))
    );
    for args in [
        &["--test"][..],
        &["--test", ""],
        &["--test", "--help"],
        &["--test", "x", "y"],
    ] {
        assert!(check_options(args).is_err());
    }
}

#[test]
fn focused_reports_never_claim_a_full_pass() {
    let report = Report {
        test_filter: Some("sidebar".into()),
        ..Report::default()
    };
    assert_eq!(report.json()["testFilter"], "sidebar");
    assert!(report.describe().contains("focused check passed"));
    assert!(!report.describe().contains("every check passed"));
}
