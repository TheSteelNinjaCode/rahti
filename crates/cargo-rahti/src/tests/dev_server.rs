use super::*;

#[test]
fn a_stopped_server_says_what_to_do_next() {
    let out = describe(&json!({
        "running": false,
        "next": "Start the server with `cargo rahti restart`.",
    }));
    assert!(out.contains("Server: not running"), "{out}");
    assert!(out.contains("cargo rahti restart"), "{out}");
    let out = describe(&json!({
        "running": false,
        "crash": "thread 'tokio-rt-worker' has overflowed its stack",
        "next": "Find the request.",
    }));
    assert!(
        out.contains("Server: CRASHED: thread 'tokio-rt-worker' has overflowed its stack"),
        "{out}"
    );
}

#[test]
fn script_type_errors_are_listed_as_editor_links() {
    let out = describe(&json!({
        "running": false,
        "scripts": {
            "status": "failed",
            "stale": false,
            "errorCount": 2,
            "errors": [{
                "file": "public/js/drive-store.js",
                "line": 10,
                "column": 48,
                "code": "TS2300",
                "message": "Duplicate identifier 'Storage'.",
            }],
        },
        "next": "Start the server.",
    }));
    assert!(out.contains("Scripts: 2 type error(s)"), "{out}");
    assert!(
        out.contains("public/js/drive-store.js:10:48 TS2300 Duplicate identifier 'Storage'."),
        "{out}"
    );
    assert!(out.contains("and 1 more"), "{out}");
}

/// Each open server value is printed with its place and its reason, under a
/// clean check and under a failed one.
#[test]
fn an_open_server_value_is_printed_with_its_place_and_reason() {
    let values = json!({
        "typed": 7,
        "open": 1,
        "openValues": [{
            "file": "src/app/page.rs", "line": 40, "column": 30,
            "expression": "rows", "name": "rows", "boundLine": 12,
            "reason": "`rows` is bound on line 12 from a method call, which states no type: \
                       write `let rows: Type = …;`",
        }],
    });
    let line = "    src/app/page.rs:40:30 @{rows} is open: `rows` is bound on line 12 \
                from a method call, which states no type: write `let rows: Type = …;`\n";

    let out = describe_scripts(&json!({
        "status": "passed",
        "stale": false,
        "templateScripts": 31,
        "serverValues": values,
        "errorCount": 0,
        "errors": [],
    }));
    assert_eq!(
        out,
        format!(
            "Scripts: type-check clean\n  31 template script(s); server values: 7 typed, 1 open \
             (unchecked):\n{line}"
        )
    );

    let out = describe_scripts(&json!({
        "status": "failed",
        "stale": false,
        "templateScripts": 31,
        "serverValues": values,
        "errorCount": 1,
        "errors": [{
            "file": "src/app/page.rs", "line": 41, "column": 5,
            "code": "TS7006", "message": "Parameter 'row' implicitly has an 'any' type.",
        }],
    }));
    assert!(out.starts_with("Scripts: 1 type error(s)\n"), "{out}");
    assert!(out.ends_with(line), "{out}");

    // Every value typed: nothing is said.
    let out = describe_scripts(&json!({
        "status": "passed",
        "stale": false,
        "templateScripts": 31,
        "serverValues": { "typed": 8, "open": 0, "openValues": [] },
        "errorCount": 0,
        "errors": [],
    }));
    assert_eq!(out, "Scripts: type-check clean\n");
}

#[test]
fn a_skipped_script_check_says_how_to_install_typescript() {
    let out = describe_scripts(&json!({
        "status": "skipped",
        "stale": false,
        "reason": "TypeScript is not installed. Install it with `npm install --global typescript`.",
    }));
    assert!(out.starts_with("Scripts: not checked."), "{out}");
    assert!(out.contains("npm install"), "{out}");
}

#[test]
fn a_stale_server_names_the_files_that_changed() {
    let out = describe(&json!({
        "running": true,
        "url": "http://localhost:3000",
        "pid": 7,
        "boot": "b",
        "changedFiles": ["src/app/page.rs"],
        "browser": { "routes": [], "errors": 0, "warnings": 0, "problems": [] },
        "jobs": null,
        "next": "Run restart.",
    }));
    assert!(out.contains("STALE"), "{out}");
    assert!(out.contains("src/app/page.rs"), "{out}");
    assert!(out.contains("nothing is verified"), "{out}");
    assert!(!out.contains("Jobs:"), "{out}");
}

#[test]
fn browser_routes_and_failed_jobs_are_spelled_out() {
    let out = describe(&json!({
        "running": true,
        "url": "http://localhost:3000",
        "pid": 7,
        "boot": "b",
        "changedFiles": [],
        "browser": {
            "routes": [{ "route": "/todo", "loads": 2, "errors": 1, "warnings": 0 }],
            "errors": 1,
            "warnings": 0,
            "problems": [{ "level": "uncaught", "routes": ["/todo"], "count": 1, "message": "boom" }],
        },
        "jobs": {
            "durable": true,
            "handlers": ["send_receipt"],
            "metrics": { "succeeded": 3, "failed": 1 },
            "stored": { "pending": 2, "running": 0 },
            "storeError": null,
            "recentFailures": [{
                "name": "send_receipt",
                "outcome": "failed",
                "attempt": 3,
                "error": "smtp refused",
            }],
        },
        "next": "Load the routes.",
    }));
    assert!(out.contains("Source: current"), "{out}");
    assert!(out.contains("/todo loads=2 errors=1"), "{out}");
    assert!(out.contains("uncaught on /todo: boom"), "{out}");
    assert!(
        out.contains("1 handler(s), stored, 3 succeeded, 1 failed"),
        "{out}"
    );
    assert!(out.contains("2 pending"), "{out}");
    assert!(
        out.contains("send_receipt failed after 3 attempt(s): smtp refused"),
        "{out}"
    );
}

/// A route Rahti found an error in while rendering it is listed with the
/// error, and is not counted as loaded: no browser opened it.
#[test]
fn a_route_with_a_render_error_is_listed_and_not_counted_as_loaded() {
    let out = describe(&json!({
        "running": true,
        "url": "http://localhost:3000",
        "pid": 7,
        "boot": "b",
        "changedFiles": [],
        "browser": {
            "routes": [
                { "route": "/orders", "loads": 0, "errors": 1, "warnings": 0 },
                { "route": "/todo", "loads": 1, "errors": 0, "warnings": 0 },
            ],
            "errors": 1,
            "warnings": 0,
            "problems": [{
                "level": "error",
                "routes": ["/orders"],
                "count": 1,
                "message": "rahti[RAHTI_UNKNOWN_NAME]: `tick`, read at src/app/orders/page.rs:12",
                "at": ["src/app/orders/page.rs:12"],
            }],
        },
        "next": "Fix the cause.",
    }));
    assert!(
        out.contains("Browser: 1 route(s) loaded, 1 error(s), 0 warning(s)"),
        "{out}"
    );
    assert!(out.contains("/orders loads=0 errors=1"), "{out}");
    assert!(
        out.contains("error on /orders: rahti[RAHTI_UNKNOWN_NAME]: `tick`"),
        "{out}"
    );
    assert!(out.contains("at src/app/orders/page.rs:12"), "{out}");
}

#[test]
fn the_binary_is_read_from_cargos_own_report() {
    let binary = json!({
        "reason": "compiler-artifact",
        "target": { "kind": ["bin"] },
        "executable": "/project/target/debug/app",
    });
    assert_eq!(
        artifact_executable(&binary.to_string()),
        Some(PathBuf::from("/project/target/debug/app"))
    );

    let library = json!({
        "reason": "compiler-artifact",
        "target": { "kind": ["lib"] },
        "executable": null,
    });
    assert_eq!(artifact_executable(&library.to_string()), None);
    assert_eq!(artifact_executable("not json"), None);
}

#[test]
fn the_server_is_the_binary_cargo_run_would_start() {
    let root = std::env::temp_dir().join(format!("rahti-server-binary-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let manifest_file = root.join("Cargo.toml");
    fs::write(&manifest_file, "").unwrap();
    let manifest = fs::canonicalize(&manifest_file).unwrap();
    let bin = |name: &str| json!({ "name": name, "kind": ["bin"] });
    let lib = json!({ "name": "drive", "kind": ["lib"] });
    let package = |default_run: Value, targets: Vec<Value>| {
        json!({ "packages": [{
            "name": "drive",
            "manifest_path": manifest_file.to_string_lossy(),
            "default_run": default_run,
            "targets": targets,
        }] })
    };

    let tools = vec![lib.clone(), bin("migrate"), bin("drive"), bin("sync")];
    assert_eq!(
        server_binary_in(&package(json!("drive"), tools.clone()), &manifest).as_deref(),
        Some("drive"),
        "default-run decides"
    );
    assert_eq!(
        server_binary_in(&package(Value::Null, tools), &manifest).as_deref(),
        Some("drive"),
        "else the binary named after the package"
    );
    assert_eq!(
        server_binary_in(
            &package(Value::Null, vec![lib.clone(), bin("server")]),
            &manifest
        )
        .as_deref(),
        Some("server"),
        "else the only one"
    );
    assert_eq!(
        server_binary_in(&package(Value::Null, vec![bin("a"), bin("b")]), &manifest),
        None,
        "two strangers are left to the build's report"
    );
    assert_eq!(
        server_binary_in(&json!({ "packages": [] }), &manifest),
        None,
        "a virtual workspace root has no package"
    );

    // The library is what a restart builds beside a server holding the
    // executable, so a package without one is known not to have it.
    assert!(has_library_in(
        &package(Value::Null, vec![lib, bin("drive")]),
        &manifest
    ));
    assert!(!has_library_in(
        &package(Value::Null, vec![bin("drive")]),
        &manifest
    ));
    assert!(!has_library_in(&json!({ "packages": [] }), &manifest));
    fs::remove_dir_all(&root).unwrap();
}

/// A restart stops the server only for a failure the server causes, and reads
/// which kind it was from the build that failed rather than compiling again.
#[test]
fn a_failed_build_says_whether_the_source_or_the_linker_failed() {
    let message = |level: &str, text: &str| {
        json!({
            "reason": "compiler-message",
            "message": { "level": level, "message": text },
        })
        .to_string()
    };
    assert_eq!(
        build_error(&message("error", "mismatched types")),
        Some(BuildError::Source)
    );
    assert_eq!(
        build_error(&message(
            "error",
            "linking with `link.exe` failed: exit code: 1104"
        )),
        Some(BuildError::Link)
    );
    assert_eq!(
        build_error(&message("error", "aborting due to 1 previous error")),
        None,
        "the summary line follows either kind"
    );
    assert_eq!(build_error(&message("warning", "unused variable")), None);
    assert_eq!(
        build_error(&json!({ "reason": "compiler-artifact" }).to_string()),
        None
    );
    assert_eq!(build_error("not json"), None);
}

/// Stale means days, so a restart measures the build output once an hour and
/// otherwise repeats what the last sweep found.
#[test]
fn a_recent_sweep_stands_for_the_next_restart() {
    let hour = 60 * 60 * 1000;
    let measured = json!({ "status": "measured", "measuredAtMs": 10 * hour });
    assert!(swept_recently(&measured, 10 * hour + 1));
    assert!(swept_recently(&measured, 11 * hour - 1));
    assert!(!swept_recently(&measured, 11 * hour));
    assert!(!swept_recently(&json!({ "status": "unmeasured" }), hour));
    assert!(!swept_recently(&json!({ "status": "measured" }), hour));
}

#[test]
fn a_restart_says_where_its_time_went() {
    let phases = Phases {
        compile: Some(Duration::from_millis(7_840)),
        link: Some(Duration::from_millis(2_100)),
        stop: Some(Duration::from_millis(310)),
        boot: Some(Duration::from_millis(1_260)),
    };
    assert_eq!(
        phases.describe(Duration::from_millis(11_510)),
        "11.5s: compile 7.8s, link 2.1s, stop 0.3s, boot 1.3s."
    );
    // A first start has nothing to stop.
    let first = Phases {
        compile: Some(Duration::from_secs(40)),
        link: Some(Duration::from_secs(3)),
        boot: Some(Duration::from_secs(1)),
        ..Phases::default()
    };
    assert_eq!(
        first.describe(Duration::from_secs(44)),
        "44.0s: compile 40.0s, link 3.0s, boot 1.0s."
    );
}

#[test]
fn the_server_runs_a_copy_so_cargo_can_replace_its_own_file() {
    let root = std::env::temp_dir().join(format!(
        "cargo-rahti-stage-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let target = root.join("target/debug");
    fs::create_dir_all(&target).unwrap();
    let built = target.join("app.exe");
    fs::write(&built, b"first build").unwrap();

    #[cfg(windows)]
    fs::write(target.join("app.pdb"), b"symbols").unwrap();
    let staged = stage(&root, &built).unwrap();
    #[cfg(windows)]
    assert_eq!(fs::read(staged.with_extension("pdb")).unwrap(), b"symbols");
    assert!(staged.starts_with(root.join(".rahti/dev-server")));
    assert_eq!(staged.file_name().unwrap(), "app.exe");
    assert_eq!(fs::read(&staged).unwrap(), b"first build");

    // The next build replaces cargo's file; the copy is what was started.
    fs::write(&built, b"second build").unwrap();
    assert_eq!(fs::read(&staged).unwrap(), b"first build");

    // Each start has a path of its own, so one the last server still holds
    // cannot refuse the copy, and the earlier copy is removed once free.
    std::thread::sleep(Duration::from_millis(2));
    let next = stage(&root, &built).unwrap();
    assert_ne!(next, staged);
    assert_eq!(fs::read(&next).unwrap(), b"second build");
    assert!(!staged.exists());

    // Only a server started from the copy is known to leave cargo's file free.
    assert_eq!(holds_cargo_binary(&root, 41), cfg!(windows));
    fs::write(root.join(STAGED_PID), "41").unwrap();
    assert!(!holds_cargo_binary(&root, 41));
    assert_eq!(holds_cargo_binary(&root, 42), cfg!(windows));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_timeout_option_is_read_and_anything_else_is_refused() {
    assert_eq!(
        timeout_from(&["--timeout", "5"]).unwrap(),
        Duration::from_secs(5)
    );
    assert!(timeout_from(&["--timeout"]).is_err());
    assert!(timeout_from(&["--force"]).is_err());
}

#[test]
fn an_mcp_command_that_is_not_installed_is_named_with_its_install() {
    let out = describe(&json!({
        "running": false,
        "next": "Start the server with `cargo rahti restart`.",
        "mcpMissing": ["rahti-mcp"],
    }));
    assert!(out.contains("`rahti-mcp`, which is not installed"), "{out}");
    assert!(out.contains("cargo install rahti-mcp --version"), "{out}");
}

#[test]
fn a_command_is_found_on_path_or_as_a_path() {
    let dir = std::env::temp_dir().join(format!("rahti-mcp-path-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = if cfg!(windows) { "tool.exe" } else { "tool" };
    std::fs::write(dir.join(file), "").unwrap();
    let path = std::env::join_paths([&dir]).unwrap();

    assert!(installed("tool", &path));
    assert!(!installed("rahti-mcp-nowhere", &path));
    assert!(installed(dir.join(file).to_str().unwrap(), &path));

    std::fs::write(
        dir.join(".mcp.json"),
        r#"{ "mcpServers": { "rahti": { "command": "rahti-mcp-nowhere", "args": [] } } }"#,
    )
    .unwrap();
    assert_eq!(
        missing_mcp_commands(&dir),
        vec!["rahti-mcp-nowhere".to_string()]
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The linker's own line names the file; everything else about a locked
/// artifact starts from it.
#[test]
fn a_file_the_linker_could_not_replace_is_read_from_its_diagnostic() {
    let line = r"  = note: LINK : fatal error LNK1104: cannot open file 'C:\app\target\debug\deps\app_macros-1f.dll'";
    assert_eq!(
        locked_file(line),
        Some(PathBuf::from(r"C:\app\target\debug\deps\app_macros-1f.dll"))
    );
    assert_eq!(locked_file("error[E0425]: cannot find value `x`"), None);
    assert_eq!(locked_file("fatal error LNK1104: no file named"), None);
}

/// An editor's language server is the usual holder, and no restart of the
/// dev server releases it — so the message has to name the real fix.
#[test]
fn a_file_held_by_the_language_server_names_the_setting_that_frees_it() {
    let out = locked_message(
        Path::new("target/debug/deps/app_macros.dll"),
        &[(4242, "rust-analyzer-proc-macro-srv".to_string())],
    );
    assert!(out.contains("app_macros.dll"), "{out}");
    assert!(
        out.contains("rust-analyzer-proc-macro-srv (pid 4242)"),
        "{out}"
    );
    assert!(out.contains("rust-analyzer.cargo.targetDir"), "{out}");
}

#[test]
fn a_file_held_by_another_program_says_to_close_it() {
    let out = locked_message(Path::new("app.exe"), &[(7, "debugger".to_string())]);
    assert!(out.contains("debugger (pid 7)"), "{out}");
    assert!(out.contains("Close that program"), "{out}");
    assert!(!out.contains("rust-analyzer"), "{out}");
}

/// The linker's command line is one note tens of thousands of characters
/// long; passed on whole it buries the line that says what went wrong.
#[test]
fn an_enormous_diagnostic_line_is_cut_short() {
    let short = "error: could not compile `app`";
    assert_eq!(readable(short), short);

    let long = format!("  = note: \"link.exe\" {}", "x".repeat(30_000));
    let out = readable(&long);
    assert!(out.len() < 400, "{}", out.len());
    assert!(out.starts_with("  = note: \"link.exe\""), "{out}");
    assert!(out.contains("more characters omitted"), "{out}");
}

#[test]
fn the_build_output_line_reports_the_last_sweep() {
    let gib = 1024_u64 * 1024 * 1024;
    let out = describe_build_output(&json!({
        "status": "measured",
        "bytes": 9 * gib,
        "removedBytes": 2 * gib,
    }));
    assert_eq!(
        out,
        "Build output: 9.0 GiB at the last sweep, which removed 2.0 GiB.\n"
    );

    let unmeasured = describe_build_output(&json!({ "status": "unmeasured" }));
    assert!(unmeasured.contains("cargo rahti restart"), "{unmeasured}");
    assert_eq!(describe_build_output(&Value::Null), "");
}

#[test]
fn a_sweep_says_what_it_removed_and_what_it_could_not() {
    let mib = 1024_u64 * 1024;
    let out = describe_sweep(&json!({
        "bytes": 700 * mib,
        "removedBytes": 300 * mib,
        "removedDirectories": 12,
        "keepDays": 3,
        "staleBytes": 5 * mib,
        "staleDirectories": 1,
    }));
    assert_eq!(
        out,
        "Build output: 700.0 MiB after removing 300.0 MiB in 12 build directories nothing \
         had written for 3 days, 5.0 MiB of it in 1 build directories nothing has written \
         for 3 days."
    );
    let quiet = describe_sweep(&json!({ "bytes": 700 * mib }));
    assert_eq!(quiet, "Build output: 700.0 MiB.");
}

/// What an upgrade left behind is named by the versions it replaced, both
/// when it was removed and when a dry run only measured it.
#[test]
fn a_sweep_names_the_replaced_versions() {
    let mib = 1024_u64 * 1024;
    let removed = describe_sweep(&json!({
        "bytes": 700 * mib,
        "removedBytes": 300 * mib,
        "removedDirectories": 12,
        "removedReplacedBytes": 200 * mib,
        "removedReplacedDirectories": 8,
        "replacedVersions": ["rahti 0.1.0", "serde 1.0.200"],
        "replacedVersionCount": 5,
        "keepDays": 3,
    }));
    assert_eq!(
        removed,
        "Build output: 700.0 MiB after removing 300.0 MiB: 200.0 MiB in 8 build directories \
         of replaced versions (rahti 0.1.0, serde 1.0.200, and 3 more) and 100.0 MiB in 4 \
         build directories nothing had written for 3 days."
    );

    let dry = describe_sweep(&json!({
        "bytes": 700 * mib,
        "replacedBytes": 200 * mib,
        "replacedDirectories": 8,
        "replacedVersions": ["rahti 0.1.0"],
        "replacedVersionCount": 1,
        "keepDays": 3,
    }));
    assert_eq!(
        dry,
        "Build output: 700.0 MiB, 200.0 MiB of it in 8 build directories of replaced \
         versions (rahti 0.1.0)."
    );
}

/// A note names its code and the next step, and is the same line under
/// `restart` and `status`.
#[test]
fn a_note_is_written_with_its_code_and_next_step() {
    assert_eq!(
        describe_note(&json!({
            "code": "no-frame",
            "cause": "hidden",
            "routes": ["/dashboard/sales"],
            "message": "no animation frame has run since the last load of 1 route(s)",
            "next": "show the page, reload it, and test again",
        })),
        "note[no-frame] no animation frame has run since the last load of 1 route(s)\n    \
         next: show the page, reload it, and test again\n"
    );
    assert_eq!(
        describe_note(&json!({
            "code": "build-output",
            "message": "target/ is 11.8 GiB",
            "next": "cargo rahti clean",
        })),
        "note[build-output] target/ is 11.8 GiB\n    next: cargo rahti clean\n"
    );
}

/// The verdict is the last thing said before the next step, and a report
/// with notes and no failures is `ok`.
#[test]
fn the_result_line_is_the_exit_code_in_words() {
    let clean = json!({
        "running": false,
        "ok": true,
        "failures": [],
        "notes": [{ "code": "build-output", "message": "target/ is 11.8 GiB", "next": "cargo rahti clean" }],
        "next": "n",
    });
    let out = describe(&clean);
    assert!(
        out.contains("note[build-output] target/ is 11.8 GiB\n"),
        "{out}"
    );
    assert!(out.contains("\nResult: ok\n"), "{out}");
    assert_eq!(exit_code(&clean), 0);

    let failed = json!({
        "running": false,
        "ok": false,
        "failures": [
            { "code": "stale", "message": "the server was built before the source last changed" },
            { "code": "browser", "message": "1 error(s) reported by pages loaded under this boot" },
        ],
        "next": "n",
    });
    let out = describe(&failed);
    assert!(
        out.contains(
            "Result: FAILED: the server was built before the source last changed; 1 error(s) \
             reported by pages loaded under this boot\n"
        ),
        "{out}"
    );
    assert_eq!(exit_code(&failed), 1);
    // A report with no verdict is not a pass.
    assert_eq!(exit_code(&json!({})), 1);
}

/// A server that answers every request with `body` until the test ends.
fn answer_always(body: &'static str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

/// A project with a development server that answers, booted at `started`.
fn served_project(name: &str, started: u64) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-status-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(root.join("src/app/page.rs"), "").unwrap();
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    fs::write(
        root.join(dev_server::INFO_PATH),
        json!({
            "pid": 7,
            "url": "http://localhost:3000",
            "address": address,
            "boot": "boot-1",
            "token": "t",
            "startedAtMs": started,
        })
        .to_string(),
    )
    .unwrap();
    root
}

const FUTURE: u64 = 99_999_999_999_999;

/// The case that was reported as a failure: a current server, pages with no
/// errors, clean scripts, and a build output far past the limit. It is `0`.
#[test]
fn a_clean_server_with_a_large_build_output_exits_zero() {
    let root = served_project("clean", FUTURE);
    fs::write(
        root.join(build_output::REPORT_PATH),
        json!({
            "status": "measured",
            "bytes": 12_u64 * 1024 * 1024 * 1024,
            "keepDays": 3,
            "directories": [{ "path": "target" }],
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join(dev_server::LOG_PATH),
        [
            json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/sales","visibility":"visible"}),
            json!({"kind":"browser","boot":"boot-1","level":"frame","url":"http://x/sales"}),
            json!({"kind":"browser","boot":"boot-1","level":"warn","url":"http://x/sales","message":"odd"}),
        ]
        .map(|line| line.to_string())
        .join("\n"),
    )
    .unwrap();

    let report = status_report(&root);
    assert_eq!(exit_code(&report), 0, "{report}");
    assert_eq!(report["ok"], true);
    let out = describe(&report);
    assert!(out.contains("Source: current"), "{out}");
    assert!(
        out.contains("note[build-output] target/ is 12.0 GiB"),
        "{out}"
    );
    assert!(out.contains("Result: ok"), "{out}");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_page_loaded_hidden_is_a_note_and_exits_zero() {
    let root = served_project("hidden", FUTURE);
    fs::write(
        root.join(dev_server::LOG_PATH),
        json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/dashboard/sales","visibility":"hidden"})
            .to_string(),
    )
    .unwrap();

    let report = status_report(&root);
    assert_eq!(exit_code(&report), 0, "{report}");
    let out = describe(&report);
    assert!(
        out.contains(
            "note[no-frame] no animation frame has run since the last load of 1 route(s), so \
             they were not painted and nothing scheduled on a frame ran; each page said it was \
             hidden: /dashboard/sales"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "    next: run `cargo rahti status --visit` to load them where they are painted, or \
             show the page, reload it, and test again"
        ),
        "{out}"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_stale_server_exits_one() {
    let root = served_project("stale", 1);
    let report = status_report(&root);
    assert_eq!(report["failures"][0]["code"], "stale", "{report}");
    assert_eq!(exit_code(&report), 1);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_browser_error_on_a_loaded_route_exits_one() {
    let root = served_project("browser-error", FUTURE);
    fs::write(
        root.join(dev_server::LOG_PATH),
        [
            json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/todo"}),
            json!({"kind":"browser","boot":"boot-1","level":"uncaught","url":"http://x/todo","message":"boom"}),
        ]
        .map(|line| line.to_string())
        .join("\n"),
    )
    .unwrap();

    let report = status_report(&root);
    assert_eq!(report["failures"][0]["code"], "browser", "{report}");
    assert_eq!(exit_code(&report), 1);
    assert!(describe(&report).contains("Result: FAILED: 1 error(s)"));
    let _ = fs::remove_dir_all(root);
}

fn write_log(root: &Path, lines: &[Value]) {
    let log: Vec<String> = lines.iter().map(Value::to_string).collect();
    fs::write(root.join(dev_server::LOG_PATH), log.join("\n")).unwrap();
}

/// The report lists each distinct error once, ahead of every warning, with
/// its count, its routes, the Rust line it was written on and the frames
/// that are the application's; the count in the summary is the list's.
#[test]
fn the_errors_are_listed_once_each_and_before_the_warnings() {
    let root = served_project("grouped", FUTURE);
    let failed = |route: &str| {
        json!({
            "kind": "browser", "boot": "boot-1", "level": "error",
            "url": format!("http://localhost:3000{route}"),
            "message": "[PP-ERROR] Template Expression Failed: \"team.name\" TypeError: x\nTypeError: x\n    at team.name (http://localhost:3000/_rahti/client.js:373:6)\n    at Array.t (http://localhost:3000/js/pp-reactive-v2.min.js:2:28653)",
            "at": ["src/app/teams/page.rs:42"],
            "expression": "team.name",
        })
    };
    let mut lines: Vec<Value> = (0..25)
        .map(|index| json!({"kind":"browser","boot":"boot-1","level":"warn","url":"http://x/teams","message":format!("warning {}", "w".repeat(index + 1))}))
        .collect();
    lines.extend((0..9).map(|_| failed("/teams")));
    lines.push(failed("/teams/7"));
    lines.push(json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/teams"}));
    write_log(&root, &lines);

    let report = status_report(&root);
    assert_eq!(exit_code(&report), 1);
    let out = describe(&report);
    assert!(out.contains("10 error(s), 25 warning(s)"), "{out}");
    assert!(
        out.contains(
            "  error ×10 on /teams, /teams/7: [PP-ERROR] Template Expression Failed: \
             \"team.name\" TypeError: x\n      at src/app/teams/page.rs:42\n      \
             at team.name (/_rahti/client.js:373:6)\n"
        ),
        "{out}"
    );
    assert_eq!(
        out.matches("Template Expression Failed").count(),
        1,
        "{out}"
    );
    assert!(!out.contains("pp-reactive-v2"), "{out}");
    assert!(
        out.find("error ×10").unwrap() < out.find("warn on").unwrap(),
        "{out}"
    );
    assert!(
        out.contains("  not listed: 0 older error(s), 5 older warning(s); see .rahti/dev.log"),
        "{out}"
    );
    let _ = fs::remove_dir_all(root);
}

/// One failure in several instances of a block says each instance.
#[test]
fn a_problem_from_several_instances_names_them() {
    let problem = json!({
        "level": "warn", "count": 4, "routes": ["/lab"], "message": "duplicate key",
        "blockAt": "src/app/lab/page.rs:61", "components": ["page_1_1", "page_1_2"],
    });
    assert_eq!(
        describe_problem(&problem),
        "  warn ×4 on /lab: duplicate key
      in the block at src/app/lab/page.rs:61
     \
         reported by page_1_1, page_1_2\n"
    );
}

/// A place the server could not pin to one file is said as a choice, with
/// how many more there are, and a script line names the binding that called
/// it; an unresolved error reported several times is one line.
#[test]
fn an_uncertain_place_is_said_as_one() {
    let problem = json!({
        "level": "error", "count": 1, "routes": ["/lab"], "message": "tick is not defined",
        "at": ["src/app/a/page.rs:1", "src/app/b/page.rs:2"],
        "atAmbiguous": true, "atOthers": 3,
        "calledFrom": ["src/app/a/page.rs:7"],
    });
    assert_eq!(
        describe_problem(&problem),
        "  error on /lab: tick is not defined\n      \
         at one of: src/app/a/page.rs:1, src/app/b/page.rs:2 and 3 more\n     \
         called from src/app/a/page.rs:7\n"
    );

    let root = served_project("unresolved-counted", FUTURE);
    write_log(
        &root,
        &[json!({
            "kind": "carried", "boot": "boot-1", "fromBoot": "boot-0", "route": "/todo",
            "level": "uncaught", "message": "boom", "count": 4,
        })],
    );
    let out = describe(&status_report(&root));
    assert!(out.contains("      uncaught ×4: boom\n"), "{out}");
    let _ = fs::remove_dir_all(root);
}

/// A report with no load under this boot is `ok` for the server and says
/// that no page is verified, in the verdict itself.
#[test]
fn a_verdict_with_no_load_says_no_page_is_verified() {
    let mut report = json!({
        "ok": true,
        "browser": { "coverage": { "pages": 3, "loaded": 0, "untested": ["/a", "/b", "/c"] } },
    });
    assert_eq!(
        describe_verdict(&report),
        "Result: ok for the server; none of the 3 page route(s) was loaded under this boot, \
         so no page is verified\n"
    );
    report["browser"]["coverage"]["loaded"] = json!(2);
    assert_eq!(
        describe_verdict(&report),
        "Result: ok, for the 2 of 3 page route(s) loaded under this boot\n"
    );
}

/// A route that reported an error before the last restart and has not been
/// loaded since exits `1`; loading it under this boot answers it.
#[test]
fn an_error_no_load_has_answered_since_the_restart_exits_one() {
    let root = served_project("unresolved", FUTURE);
    let carried = json!({
        "kind": "carried", "boot": "boot-1", "fromBoot": "boot-0", "route": "/todo",
        "level": "uncaught", "message": "boom", "at": ["src/app/todo/page.rs:9"],
    });
    write_log(&root, std::slice::from_ref(&carried));

    let report = status_report(&root);
    assert_eq!(report["failures"][0]["code"], "unresolved", "{report}");
    assert_eq!(exit_code(&report), 1);
    let out = describe(&report);
    assert!(
        out.contains(
            "  unresolved /todo: reported before the last restart, not loaded since\n      \
             uncaught: boom at src/app/todo/page.rs:9\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "Result: FAILED: 1 route(s) reported an error before the last restart and have \
             not been loaded since: /todo"
        ),
        "{out}"
    );

    write_log(
        &root,
        &[
            carried,
            json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/todo"}),
        ],
    );
    assert_eq!(exit_code(&status_report(&root)), 0);
    let _ = fs::remove_dir_all(root);
}

/// An `ok` says what it covers, and the pages nothing loaded are a note
/// that exits `0`.
#[test]
fn pages_nothing_loaded_are_a_note_and_the_verdict_says_what_it_covers() {
    let root = served_project("untested", FUTURE);
    fs::write(
        root.join(".rahti/manifest.json"),
        json!({ "routes": [
            { "url": "/", "kind": "page" },
            { "url": "/todo", "kind": "page" },
            { "url": "/customers/{id}", "kind": "page" },
        ]})
        .to_string(),
    )
    .unwrap();
    write_log(
        &root,
        &[
            json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/customers/7","visibility":"visible"}),
            json!({"kind":"browser","boot":"boot-1","level":"frame","url":"http://x/customers/7"}),
        ],
    );

    let report = status_report(&root);
    assert_eq!(exit_code(&report), 0, "{report}");
    assert_eq!(
        report["browser"]["coverage"]["untested"],
        json!(["/", "/todo"])
    );
    let out = describe(&report);
    assert!(
        out.contains(
            "note[untested] 2 of 3 page route(s) were not loaded under this boot, so nothing \
             is known about them: /, /todo\n"
        ),
        "{out}"
    );
    assert!(
        out.contains("Result: ok, for the 1 of 3 page route(s) loaded under this boot\n"),
        "{out}"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_failed_job_store_exits_one() {
    let mut report = json!({
        "running": true,
        "stale": false,
        "jobs": { "storeError": "no such table: jobs" },
    });
    dev_server::judge(&mut report);
    assert_eq!(report["failures"][0]["code"], "jobs");
    assert_eq!(exit_code(&report), 1);
}

#[test]
fn no_server_exits_one() {
    let root = std::env::temp_dir().join(format!("rahti-status-none-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let report = status_report(&root);
    assert_eq!(report["failures"][0]["code"], "not-running");
    assert_eq!(exit_code(&report), 1);
    let _ = fs::remove_dir_all(root);
}

/// A lock file written after the last sweep is an upgrade to sweep after.
#[test]
fn a_lock_file_newer_than_the_last_sweep_asks_for_another() {
    let root = std::env::temp_dir().join(format!("rahti-status-lock-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    assert!(!lock_written_since(&root, &json!({ "measuredAtMs": 0 })));
    fs::write(root.join("Cargo.lock"), "").unwrap();
    assert!(lock_written_since(&root, &json!({ "measuredAtMs": 1 })));
    assert!(!lock_written_since(
        &root,
        &json!({ "measuredAtMs": FUTURE })
    ));
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_sweep_that_found_no_cargo_directory_says_so_rather_than_0_b() {
    let unmarked = json!({
        "status": "measured",
        "bytes": 0,
        "directories": [],
        "unrecognized": ["target"],
    });
    let line = describe_sweep(&unmarked);
    assert!(!line.contains("0 B"), "{line}");
    assert!(
        line.contains("target carries neither CACHEDIR.TAG nor .rustc_info.json"),
        "{line}"
    );
    let status = describe_build_output(&unmarked);
    assert!(
        status.starts_with("Build output: not measured."),
        "{status}"
    );
    assert!(status.ends_with('\n'), "{status}");

    let none = describe_sweep(&json!({ "bytes": 0, "directories": [], "unrecognized": [] }));
    assert_eq!(none, "Build output: no cargo build directory here yet.");
}

/// What a failed build hands to a page is text: the terminal's colours are
/// taken out, and everything else is kept.
#[test]
fn a_diagnostic_is_shown_without_the_terminals_colours() {
    let coloured = "\u{1b}[1m\u{1b}[38;5;9merror[E0425]\u{1b}[0m: cannot find value `x`";
    assert_eq!(plain(coloured), "error[E0425]: cannot find value `x`");
    assert_eq!(
        plain("  --> src/app/page.rs:4:9"),
        "  --> src/app/page.rs:4:9"
    );
    assert_eq!(plain("a [slice] of text"), "a [slice] of text");
}

/// `cargo rahti dev` watches the source of every package of the workspace.
#[test]
fn every_package_of_the_workspace_has_its_directory_read() {
    let metadata = json!({
        "packages": [
            { "manifest_path": "/work/app/Cargo.toml" },
            { "manifest_path": "/work/app/crates/kit/Cargo.toml" },
        ]
    });
    assert_eq!(
        package_directories(&metadata),
        [
            PathBuf::from("/work/app"),
            PathBuf::from("/work/app/crates/kit")
        ]
    );
    assert!(package_directories(&json!({})).is_empty());
}

/// A crate beside the project is compiled into its server like the project's
/// own source, and so is what that crate is built from by path. A crate of
/// the tests is not.
#[test]
fn a_package_depended_on_by_path_has_its_directory_read() {
    let package = |directory: &str, dependencies: Value| json!({ "manifest_path": format!("{directory}/Cargo.toml"), "dependencies": dependencies });
    let app = json!({ "packages": [package("/work/app", json!([
        { "name": "serde", "kind": null },
        { "name": "kit", "kind": null, "path": "/work/shared/kit" },
        { "name": "codegen", "kind": "build", "path": "/work/shared/codegen" },
        { "name": "fixtures", "kind": "dev", "path": "/work/shared/fixtures" },
    ]))] });
    let shared = json!({ "packages": [
        package("/work/shared/kit", json!([{ "kind": null, "path": "/work/shared/base" }])),
        package("/work/shared/codegen", json!([{ "kind": null, "path": "/work/shared/base" }])),
        package("/work/shared/base", json!([{ "kind": null, "path": "/work/app" }])),
        package("/work/shared/unused", json!([])),
    ] });
    let asked = std::cell::Cell::new(0);
    let mut found = local_packages(&app, |_| {
        asked.set(asked.get() + 1);
        Some(shared.clone())
    });
    found.sort();
    assert_eq!(
        found,
        ["app", "shared/base", "shared/codegen", "shared/kit"]
            .map(|name| PathBuf::from(format!("/work/{name}")))
    );
    assert_eq!(asked.get(), 1, "one workspace is read once");

    let alone = json!({ "packages": [package("/work/app", json!([{ "kind": null }]))] });
    let found = local_packages(&alone, |_| panic!("there is no other workspace to read"));
    assert_eq!(found, [PathBuf::from("/work/app")]);
}

/// A status report names the files the server runs through a template patch.
#[test]
fn a_status_report_names_patched_files() {
    let out = describe(&json!({
        "running": true,
        "url": "http://localhost:3000",
        "pid": 7,
        "boot": "boot-1",
        "changedFiles": [],
        "patchedFiles": ["src/app/page.rs"],
        "next": "Load the routes.",
    }));
    assert!(
        out.contains("Source: current, with template edits applied since boot: src/app/page.rs"),
        "{out}"
    );
}

/// A status report prints what the compiler said of source that does not
/// compile.
#[test]
fn a_status_report_prints_a_failed_build() {
    let out = describe(&json!({
        "running": true,
        "url": "http://localhost:3000",
        "pid": 7,
        "boot": "boot-1",
        "changedFiles": ["src/app/page.rs"],
        "build": { "state": "failed", "output": "error: rahti[RAHTI_UNKNOWN_NAME]: x\n --> src/app/page.rs:9" },
        "next": "Fix it.",
    }));
    assert!(
        out.contains("Build: FAILED, the source does not compile:"),
        "{out}"
    );
    assert!(
        out.contains("    error: rahti[RAHTI_UNKNOWN_NAME]: x"),
        "{out}"
    );
    assert!(out.contains("     --> src/app/page.rs:9"), "{out}");
}

#[test]
fn a_duration_with_no_phases_is_only_the_total() {
    let took = Phases::default().describe(Duration::from_millis(3200));
    assert_eq!(took, "3.2s.");
}

/// A watcher is another process that is still running.
#[test]
fn a_watcher_is_a_live_process_other_than_this_one() {
    let root = std::env::temp_dir().join(format!("rahti-watcher-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".rahti")).unwrap();
    assert_eq!(watcher(&root), None);
    let write = |pid: u64| fs::write(root.join(WATCHER), json!({ "pid": pid }).to_string());
    write(u64::from(std::process::id())).unwrap();
    assert_eq!(watcher(&root), None, "this process is not its own watcher");
    // No process has this id.
    write(4_000_000_000).unwrap();
    assert_eq!(watcher(&root), None);
}

/// A template `html!` refuses fails before anything is built, in file and
/// line order, and a project whose templates are right is let through.
#[test]
fn a_refused_template_fails_before_a_build() {
    let root = std::env::temp_dir().join(format!("rahti-refused-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/app")).unwrap();
    fs::write(
        root.join("rahti.config.json"),
        r#"{"css":{"engine":"plain"}}"#,
    )
    .unwrap();
    let page = |binding: &str| {
        format!(
            "pub fn page() -> Html {{\n    html! {{\n        <div>\n            <p>{{{binding}}}</p>\n            \
             <script>r##\"const [count] = pp.state(0);\"##</script>\n        </div>\n    }}\n}}\n"
        )
    };
    let sources: HashMap<PathBuf, String> = [
        (root.join("src/app/b.rs"), page("cuont")),
        (root.join("src/app/a.rs"), page("twMerge(count)")),
        (root.join("src/app/c.rs"), page("count")),
    ]
    .into();

    let found = refused(&root, sources.iter());
    let places: Vec<_> = found.iter().map(|r| (r.file.as_str(), r.line)).collect();
    assert_eq!(places, [("src/app/a.rs", 4), ("src/app/b.rs", 4)]);
    assert!(describe_refusals(&found).contains("  --> src/app/b.rs:4:"));

    let error = refuse_before_building(&root, sources.iter()).unwrap_err();
    assert!(error.contains("`html!` refuses 2 template(s)"), "{error}");
    assert!(error.contains("nothing was built or applied"), "{error}");

    let right = sources.iter().filter(|(path, _)| path.ends_with("c.rs"));
    assert_eq!(refuse_before_building(&root, right), Ok(()));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn status_reads_visit_and_its_paths() {
    let options = |args: &[&str]| status_options(args);
    assert_eq!(options(&[]).unwrap(), StatusOptions::default());
    let visit = options(&["--visit", "/teams/1", "/", "--json"]).unwrap();
    assert!(visit.visit && visit.json);
    assert_eq!(visit.paths, ["/teams/1", "/"]);
    let unknown = options(&["--visits"]).unwrap_err();
    assert!(unknown.contains("--visits"), "{unknown}");
    let loose = options(&["/teams/1"]).unwrap_err();
    assert!(loose.contains("after `--visit`"), "{loose}");
}

/// A page middleware answered for painted, and is not the page: the visit
/// says who answered, and judges it as it does an HTTP status.
#[test]
fn a_page_middleware_answered_is_not_called_painted() {
    use crate::visit::Outcome;
    let mut visit = visit_report(
        &[
            ("/".to_string(), Outcome::Painted),
            ("/replay/1?x=2".to_string(), Outcome::Painted),
            ("/away".to_string(), Outcome::Redirected("/".into())),
        ],
        &[],
    );
    visit["pages"][1]["authenticatedPaint"] = json!(true);
    let mut report = json!({ "ok": true, "browser": { "coverage": { "answeredEarly": [
        { "route": "/replay/{*moves}", "path": "/replay/1", "status": 200 },
        { "route": "/away", "path": "/away", "status": 200 },
    ] } } });
    mark_answered(&mut visit, &report);
    assert_eq!(
        visit["pages"][0],
        json!({ "path": "/", "outcome": "painted" })
    );
    assert_eq!(
        visit["pages"][1],
        json!({ "path": "/replay/1?x=2", "outcome": "answered-early", "status": 200 })
    );
    assert_eq!(visit["pages"][2]["outcome"], "redirected");
    let text = describe_visit(&visit);
    assert!(
        text.contains(
            "/replay/1?x=2: answered HTTP 200 by application middleware, so this page was not \
             loaded"
        ),
        "{text}"
    );
    judge_visit(&mut report, &json!({ "pages": [visit["pages"][1]] }), true);
    assert_eq!(report["ok"], true);
}

#[test]
fn a_visit_says_what_each_page_did_and_what_needs_a_url() {
    use crate::visit::Outcome;
    let mut visit = visit_report(
        &[
            ("/".to_string(), Outcome::Painted),
            (
                "/admin".to_string(),
                Outcome::Redirected("/signin?next=%2Fadmin".into()),
            ),
            ("/teams/0".to_string(), Outcome::Status(404)),
            ("/slow".to_string(), Outcome::NoFrame),
            (
                "/gone".to_string(),
                Outcome::Failed("net::ERR_CONNECTION_REFUSED".into()),
            ),
        ],
        &["/teams/{id}".to_string()],
    );
    count_errors(
        &mut visit,
        &json!({ "browser": { "routes": [
            { "route": "/", "errors": 2, "warnings": 0 },
            { "route": "/slow", "errors": 0, "warnings": 1 },
        ] } }),
    );
    assert_eq!(visit["pages"][4]["outcome"], "failed");
    let text = describe_visit(&visit);
    assert!(text.contains("opened 5 page(s)"), "{text}");
    assert!(
        text.contains("/teams/0: answered HTTP 404, so the page asked for was not rendered"),
        "{text}"
    );
    assert!(
        text.contains("  /: painted, and reported 2 error(s), listed below"),
        "{text}"
    );
    assert!(
        text.contains("/admin: redirected to /signin?next=%2Fadmin, so this page was not loaded"),
        "{text}"
    );
    assert!(
        text.contains("/slow: loaded, but no animation frame ran, and reported 1 warning(s)"),
        "{text}"
    );
    assert!(
        text.contains("/gone: failed: net::ERR_CONNECTION_REFUSED"),
        "{text}"
    );
    assert!(
        text.contains("name a real one, as `cargo rahti status --visit /teams/<id>`"),
        "{text}"
    );
    let nothing = describe_visit(&visit_report(&[], &[]));
    assert!(nothing.contains("nothing to open"), "{nothing}");
}

/// A visit is not `ok` when it reached none of the pages it opened, or when
/// a path named on the command line was sent elsewhere or failed to load: a
/// page that was never loaded verifies nothing.
#[test]
fn a_visit_that_reaches_nothing_asked_for_fails() {
    use crate::visit::Outcome;
    let ok = || json!({ "ok": true, "failures": [] });
    let signin = |path: &str| {
        (
            path.to_string(),
            Outcome::Redirected(format!("/signin?next={path}")),
        )
    };

    // The pages the report chose, every one redirected.
    let mut report = ok();
    judge_visit(
        &mut report,
        &visit_report(&[signin("/a"), signin("/b")], &[]),
        false,
    );
    assert_eq!(report["ok"], false, "{report}");
    let message = report["failures"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert_eq!(report["failures"][0]["code"], "visit", "{report}");
    assert!(message.contains("none of the 2 page(s)"), "{message}");

    // Some reached: the rest are reported, not failed.
    let mut report = ok();
    judge_visit(
        &mut report,
        &visit_report(&[("/".to_string(), Outcome::Painted), signin("/a")], &[]),
        false,
    );
    assert_eq!(report["ok"], true, "{report}");

    // A named path that did not load fails, whatever else did.
    let mut report = ok();
    judge_visit(
        &mut report,
        &visit_report(
            &[
                ("/".to_string(), Outcome::Painted),
                signin("/a"),
                ("/b".to_string(), Outcome::Failed("net::ERR_ABORTED".into())),
            ],
            &[],
        ),
        true,
    );
    assert_eq!(report["ok"], false, "{report}");
    let message = report["failures"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains("/a, /b"), "{message}");

    // Nor does one that answered with an error status: what was painted is
    // the error page, not the page named.
    let refused = [
        ("/".to_string(), Outcome::Painted),
        ("/x".to_string(), Outcome::Status(404)),
        ("/y".to_string(), Outcome::Status(403)),
    ];
    let mut report = ok();
    judge_visit(&mut report, &visit_report(&refused, &[]), true);
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(report["failures"].as_array().map(Vec::len), Some(1));
    assert_eq!(report["failures"][0]["code"], "visit", "{report}");
    let message = report["failures"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains("/x (404), /y (403)"), "{message}");
    assert!(message.contains("may open it"), "{message}");

    // A page nobody named is reported with its status, and is no failure.
    let mut report = ok();
    judge_visit(&mut report, &visit_report(&refused, &[]), false);
    assert_eq!(report["ok"], true, "{report}");

    // A 404 says nothing about accounts, and a 5xx is one failure, not two.
    let mut report = ok();
    judge_visit(
        &mut report,
        &visit_report(
            &[
                ("/x".to_string(), Outcome::Status(404)),
                ("/z".to_string(), Outcome::Status(500)),
            ],
            &[],
        ),
        true,
    );
    let messages: Vec<&str> = report["failures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|failure| failure["message"].as_str())
        .collect();
    assert_eq!(messages.len(), 2, "{report}");
    assert!(
        messages
            .iter()
            .all(|message| !message.contains("may open it"))
    );
    assert_eq!(messages.iter().filter(|m| m.contains("/z")).count(), 1);
}

#[test]
fn status_reads_sign_in_without_echoing_its_values() {
    let options = status_options(&[
        "--visit",
        "/a",
        "--sign-in",
        "/signin",
        "sign_in",
        r#"{"login":"ada"}"#,
    ])
    .unwrap();
    assert_eq!(options.paths, ["/a"]);
    assert_eq!(options.sign_in.len(), 1);
    assert_eq!(options.sign_in[0].rpc, "sign_in");

    for args in [
        &["--visit", "--sign-in", "/signin", "sign_in"][..],
        &[
            "--visit",
            "--sign-in",
            "/signin",
            "sign_in",
            "password-secret",
        ],
        &[
            "--visit",
            "--sign-in",
            "/signin",
            "sign_in",
            r#"["password-secret"]"#,
        ],
        &[
            "--visit",
            "--sign-in",
            "signin",
            "sign_in",
            r#"{"p":"password-secret"}"#,
        ],
    ] {
        let refused = status_options(args).unwrap_err();
        assert!(refused.contains("takes three values"), "{refused}");
        assert!(!refused.contains("password-secret"), "{refused}");
    }
    let alone = status_options(&["--sign-in", "/signin", "sign_in", "{}"]).unwrap_err();
    assert!(alone.contains("with `--visit`"), "{alone}");
}

#[test]
fn a_visit_sent_to_sign_in_says_how_to_sign_in() {
    use crate::visit::Outcome;
    let redirected = visit_report(
        &[("/a".to_string(), Outcome::Redirected("/signin".into()))],
        &[],
    );
    let mut report = json!({ "ok": true, "failures": [] });
    judge_visit(&mut report, &redirected, false);
    let message = report["failures"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains("--sign-in <path> <rpc>"), "{message}");

    let mut signed = redirected.clone();
    signed["signedIn"] = json!([{ "path": "/signin", "rpc": "sign_in" }]);
    let mut report = json!({ "ok": true, "failures": [] });
    judge_visit(&mut report, &signed, false);
    let message = report["failures"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(!message.contains("--sign-in"), "{message}");
    assert!(describe_visit(&signed).contains("signed in through `sign_in` on /signin"));
}

#[test]
fn visit_distinguishes_authenticated_paint_from_sign_in_alone() {
    let mut v = json!({"pages":[{"path":"/private","outcome":"painted"}],"signedIn":[{"path":"/signin","rpc":"login"}]});
    assert!(!describe_visit(&v).contains("authenticated session"));
    v["pages"][0]["authenticatedPaint"] = json!(true);
    assert!(describe_visit(&v).contains("painted with an authenticated session"));
}

#[test]
fn status_options_parses_browser_session_screenshot_and_viewport() {
    let parsed = status_options(&[
        "--visit",
        "/chat",
        "--browser-session",
        "--wait",
        "15",
        "--screenshot",
        "--full-page",
        "--viewport",
        "390x844",
    ])
    .unwrap();
    assert!(parsed.visit);
    assert_eq!(parsed.paths, ["/chat"]);
    assert!(parsed.browser_session);
    assert_eq!(parsed.wait_secs, 15);
    assert!(parsed.screenshot);
    assert!(parsed.full_page);
    assert_eq!(parsed.viewport, Some((390, 844)));

    let revoke = status_options(&["--revoke-session", "--json"]).unwrap();
    assert!(revoke.revoke_session);
    assert!(revoke.json);

    // Invalid combinations are refused with clear errors.
    assert!(status_options(&["--browser-session"]).is_err());
    assert!(
        status_options(&["--visit", "--browser-session", "--sign-in", "/s", "f", "{}"]).is_err()
    );
    assert!(status_options(&["--visit", "--wait", "10"]).is_err());
    assert!(status_options(&["--screenshot"]).is_err());
    assert!(status_options(&["--visit", "--full-page"]).is_err());
    assert!(status_options(&["--viewport", "1280x800"]).is_err());
    assert!(status_options(&["--visit", "--viewport", "100x100"]).is_err());
    assert!(status_options(&["--revoke-session", "--visit"]).is_err());
}

#[test]
fn redirected_page_with_screenshots_says_no_screenshot_captured_and_suggests_browser_session() {
    use crate::visit::Outcome;
    let mut redirected = visit_report(
        &[(
            "/chat".to_string(),
            Outcome::Redirected("/signin?next=%2Fchat".into()),
        )],
        &[],
    );
    redirected["screenshotsRequested"] = json!(true);

    let mut report = json!({ "ok": true, "failures": [] });
    judge_visit(&mut report, &redirected, true);
    let message = report["failures"][0]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(message.contains("--browser-session"), "{message}");
    assert!(message.contains("--sign-in"), "{message}");

    let text = describe_visit(&redirected);
    assert!(text.contains("(no screenshot captured)"), "{text}");

    let mut painted = visit_report(&[("/chat".to_string(), Outcome::Painted)], &[]);
    painted["browserSession"] = json!(true);
    painted["screenshotsRequested"] = json!(true);
    painted["pages"][0]["screenshot"] = json!(".rahti/screenshots/chat.png");
    let ok_text = describe_visit(&painted);
    assert!(
        ok_text.contains("using approved browser session"),
        "{ok_text}"
    );
    assert!(
        ok_text.contains("painted, screenshot .rahti/screenshots/chat.png"),
        "{ok_text}"
    );
}

/// Field report: `cargo rahti stop` stopped the server and left the
/// `cargo rahti dev` that started it watching, so the next save built the
/// project and started the server again. `stop` asks the watcher to end
/// through the record it keeps, and the watcher reads that on every poll.
#[test]
fn stop_asks_the_watching_dev_command_to_end() {
    let root = std::env::temp_dir().join(format!("rahti-stop-watcher-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".rahti")).unwrap();

    // Nothing is watching: nothing to ask, and nothing was asked.
    assert_eq!(ask_watcher_to_stop(&root), None);
    assert!(!stop_asked(&root, 4242));

    fs::write(root.join(WATCHER), json!({ "pid": 4242 }).to_string()).unwrap();
    assert!(!stop_asked(&root, 4242));

    assert_eq!(ask_watcher_to_stop(&root), Some(4242));
    assert!(stop_asked(&root, 4242));
    // The request names the process it was made to: another watch, started
    // since, is not the one asked.
    assert!(!stop_asked(&root, 7));

    let _ = fs::remove_dir_all(&root);
}

/// The API lines name each endpoint that answered and the ones nothing
/// called; an application with no API route has no such line.
#[test]
fn the_report_says_which_endpoints_were_called() {
    let uncalled: Vec<String> = (0..10).map(|n| format!("GET /api/{n}")).collect();
    let said = describe_api(&json!({
        "endpoints": 11, "called": 1, "uncalled": uncalled,
        "calls": [{ "route": "/icons", "method": "GET", "requests": 4,
            "lastStatus": 200, "serverErrors": 1 }],
    }));
    assert!(
        said.starts_with(
            "API: 1 of 11 endpoint(s) called under this boot\n  \
             GET /icons requests=4 last=200 5xx=1\n  not called: GET /api/0, "
        ),
        "{said}"
    );
    assert!(said.ends_with("GET /api/7, and 2 more\n"), "{said}");
    assert_eq!(describe_api(&json!({ "endpoints": 0 })), "");
    assert_eq!(describe_api(&Value::Null), "");
}

/// Each distinct backend error is listed once with how often it happened, the
/// latest last, and only so many of them.
#[test]
fn the_report_lists_the_backend_errors() {
    let error = |target: &str, said: &str| json!({"target": target, "message": said});
    let said = describe_server_errors(&json!([
        error("page", "rahti: 500 — one"),
        error("rpc", "two"),
        error("page", "rahti: 500 — one"),
    ]));
    assert_eq!(
        said,
        "Backend: 3 error(s) under this boot\n  rpc: two\n  page: 500 — one ×2\n"
    );
    let many: Vec<Value> = (0..7).map(|n| error("page", &format!("no {n}"))).collect();
    let said = describe_server_errors(&json!(many));
    assert!(
        said.contains("  page: no 6\n  and 2 earlier one(s)"),
        "{said}"
    );
    assert!(!said.contains("no 1"), "{said}");
    assert_eq!(describe_server_errors(&json!([])), "");
}

/// An entry page that redirects to a page that painted works as written. One
/// sent to sign in, to a page that did not paint, or named by hand does not.
#[test]
fn a_redirect_to_a_painted_page_is_not_a_page_unreached() {
    use crate::visit::Outcome;
    let manifest = json!({ "routes": [
        { "url": "/", "kind": "page" }, { "url": "/{locale}", "kind": "page" },
        { "url": "/signin", "kind": "page" }, { "url": "/blank", "kind": "page" },
    ] });
    let judged = |to: &str, named: bool| {
        let mut report = json!({
            "ok": true, "failures": [], "running": true, "stale": false,
            "pagePolicies": [
                { "pattern": "/{locale}", "policy": "public" },
                { "pattern": "/signin", "policy": "sign-in" },
                { "pattern": "/blank", "policy": "public" },
            ],
            "browser": { "routes": [
                { "route": "/en", "animationFrame": true },
                { "route": "/signin", "animationFrame": true },
                { "route": "/blank", "animationFrame": false },
            ] },
        });
        let mut visit = visit_report(&[("/".to_string(), Outcome::Redirected(to.into()))], &[]);
        mark_landings(&mut visit, &report, &manifest);
        judge_visit(&mut report, &visit, named);
        report
    };
    assert_eq!(judged("/en", false)["ok"], true);
    for to in ["/signin", "/en?next=/", "/blank", "/nowhere"] {
        let report = judged(to, false);
        assert_eq!(report["ok"], false, "{to}");
        assert!(report.to_string().contains("--sign-in"), "{to}: {report}");
    }
    let named = judged("/en", true);
    assert_eq!(named["ok"], false);
    assert!(!named.to_string().contains("--sign-in"), "{named}");
}
