use super::*;

#[test]
fn a_stopped_server_says_what_to_do_next() {
    let out = describe(&json!({
        "running": false,
        "next": "Start the server with `cargo rahti restart`.",
    }));
    assert!(out.contains("Server: not running"), "{out}");
    assert!(out.contains("cargo rahti restart"), "{out}");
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
            "problems": [{ "level": "uncaught", "route": "/todo", "message": "boom" }],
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

    let staged = stage(&root, &built).unwrap();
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
        "large": false,
    }));
    assert_eq!(
        out,
        "Build output: 9.0 GiB at the last sweep, which removed 2.0 GiB.\n"
    );

    let large = describe_build_output(&json!({
        "status": "measured",
        "bytes": 333 * gib,
        "removedBytes": 0,
        "large": true,
    }));
    assert!(large.contains("333.0 GiB"), "{large}");
    assert!(large.contains("cargo rahti clean --all"), "{large}");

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
        "large": false,
    }));
    assert_eq!(
        out,
        "Build output: 700.0 MiB after removing 300.0 MiB in 12 build directories nothing \
         had written for 3 days, 5.0 MiB of it in 1 stale build directories."
    );
    let quiet = describe_sweep(&json!({ "bytes": 700 * mib, "large": false }));
    assert_eq!(quiet, "Build output: 700.0 MiB.");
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
