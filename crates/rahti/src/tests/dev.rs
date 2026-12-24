//! Live reload: the flag, the client tag, and what counts as a stylesheet.

use super::*;

/// The tag `insert_client` writes, for an assertion to look for.
fn tag() -> String {
    format!("<script {MARKER} src=\"{SCRIPT_PATH}\"></script>")
}

// -------------------------------------------------------------------- flag

#[test]
fn the_flag_reads_the_usual_yes_words() {
    for value in ["1", "true", "on", "yes", " true ", "yes\n"] {
        assert!(flag(value), "{value:?}");
    }
}

/// Anything that is not an "on" word is off, so `RAHTI_DEV=0` in a debug
/// build turns live reload off.
#[test]
fn anything_else_turns_it_off() {
    for value in ["0", "false", "off", "no", "", "TRUE", "maybe"] {
        assert!(!flag(value), "{value:?}");
    }
}

// ------------------------------------------------------------------ client

#[test]
fn the_client_goes_just_before_the_body_closes() {
    let out = insert_client("<html><body><p>x</p></body></html>".to_string());
    assert_eq!(out, format!("<html><body><p>x</p>{}</body></html>", tag()));
}

/// A `</body>` written inside page content must not capture the tag, so the
/// last one wins.
#[test]
fn a_body_tag_in_the_content_does_not_capture_it() {
    let out = insert_client("<html><body><code>&lt;/body&gt;</code></body></html>".to_string());
    let at = out.find(&tag()).expect("the client is inserted");
    assert!(
        out[at..].starts_with(&format!("{}</body></html>", tag())),
        "{out}"
    );
}

/// A document that omits the body close tag still gets one.
#[test]
fn a_document_without_a_body_close_falls_back_to_html() {
    let out = insert_client("<html><p>x</p></html>".to_string());
    assert_eq!(out, format!("<html><p>x</p>{}</html>", tag()));
}

/// A fragment is not a document, and appending is the only thing left.
#[test]
fn a_fragment_gets_the_client_appended() {
    let out = insert_client("<p>x</p>".to_string());
    assert_eq!(out, format!("<p>x</p>{}", tag()));
}

/// `apply_layout` runs once per layout in the chain, so a page with nested
/// layouts passes through injection more than once.
#[test]
fn a_document_that_already_has_the_client_is_left_alone() {
    let once = insert_client("<html><body>x</body></html>".to_string());
    assert_eq!(inject(once.clone()), once, "a second pass adds nothing");
    assert_eq!(once.matches("__rahti/dev.js").count(), 1);
}

// ---------------------------------------------------------------- watching

/// A stylesheet can be swapped in place; anything else needs the page back.
#[cfg(feature = "dev-watch")]
#[test]
fn only_stylesheets_can_be_hot_swapped() {
    assert!(is_css(&PathBuf::from("public/css/styles.css")));
    assert!(
        is_css(&PathBuf::from("public/CSS/STYLES.CSS")),
        "extensions are case-insensitive"
    );
    assert!(!is_css(&PathBuf::from("public/js/main.js")));
    assert!(!is_css(&PathBuf::from("public/index.html")));
    assert!(
        !is_css(&PathBuf::from("public/css")),
        "a directory is not a stylesheet"
    );
}

/// A project directory of its own, with `files` in it.
#[cfg(feature = "dev-watch")]
fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-watch-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (path, contents) in files {
        put(&root, path, contents);
    }
    // As the watcher reads it: a temporary directory may be a link.
    root.canonicalize().unwrap()
}

#[cfg(feature = "dev-watch")]
fn put(root: &Path, path: &str, contents: &str) {
    let full = root.join(path);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, contents).unwrap();
}

/// The folder a new application has for the files it stores.
#[cfg(feature = "dev-watch")]
const UPLOADS: (&str, &str) = ("public/uploads/.gitignore", "*\n!.gitignore\n");

/// What the application stores is data: Git ignores it, and so does the
/// watcher. The rules are Git's own, the nearest file's first.
#[cfg(feature = "dev-watch")]
#[test]
fn a_git_ignored_file_is_no_edit() {
    let root = project(
        "rules",
        &[
            (
                ".gitignore",
                "/public/media\n*.tmp\n!public/keep.tmp\n/public/js/dist\n/public/css/styles.css\n",
            ),
            UPLOADS,
            ("public/js/main.js", ""),
        ],
    );
    let mut ignored = Ignored::new(&root);
    for path in [
        "public/media/7/poster.jpg",
        "public/media",
        "public/uploads/a/b.png",
        "public/uploads/report.html",
        "public/half.tmp",
    ] {
        assert!(ignored.holds(&root.join(path)), "{path} is ignored");
    }
    for path in [
        "public/logo.png",
        "public/js/main.js",
        "public/keep.tmp",
        "public/uploads/.gitignore",
        // A build tool writes these, and projects leave them out of Git.
        "public/css/styles.css",
        "public/js/dist/app.js",
        "public/js/dist/app.mjs",
    ] {
        assert!(!ignored.holds(&root.join(path)), "{path} is an edit");
    }

    // The rules are read as they are now, not as they were at the start.
    std::thread::sleep(Duration::from_millis(20));
    put(
        &root,
        ".gitignore",
        "/public/logo.png\n# longer than it was before this edit, by some way\n",
    );
    assert!(ignored.holds(&root.join("public/logo.png")));
    assert!(!ignored.holds(&root.join("public/media/7/poster.jpg")));
    std::fs::remove_dir_all(root).unwrap();
}

/// An application kept in a larger repository is under that one's rules too,
/// and a directory above the repository has no say.
#[cfg(feature = "dev-watch")]
#[test]
fn the_rules_reach_up_to_the_repository_and_no_further() {
    let root = project(
        "nested",
        &[
            (".gitignore", "*.png\n"),
            ("repo/.git/HEAD", ""),
            ("repo/.gitignore", "media/\n"),
            ("repo/app/public/index.txt", ""),
        ],
    );
    let app = root.join("repo/app");
    let mut ignored = Ignored::new(&app);
    assert!(ignored.holds(&app.join("public/media/a.jpg")));
    assert!(!ignored.holds(&app.join("public/a.png")));
    std::fs::remove_dir_all(root).unwrap();
}

/// The watcher itself: a stored file sends nothing, and an edit made right
/// after it is still heard.
#[cfg(feature = "dev-watch")]
#[test]
fn a_stored_file_reloads_no_page_and_hides_no_edit() {
    let root = project("live", &[UPLOADS, ("public/js/main.js", "1")]);
    let (tx, mut rx) = broadcast::channel::<Signal>(64);
    watch_public(root.join("public"), root.clone(), tx);
    let mut heard = |within: Duration| {
        let end = Instant::now() + within;
        loop {
            match rx.try_recv() {
                Ok(signal) => return Some(signal.name()),
                Err(_) if Instant::now() > end => return None,
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    };

    // The thread is watching once it hears an edit.
    let started = Instant::now();
    while heard(Duration::from_millis(200)).is_none() {
        assert!(started.elapsed() < Duration::from_secs(10), "never watched");
        put(
            &root,
            "public/js/main.js",
            &format!("{:?}", started.elapsed()),
        );
    }
    while heard(DEBOUNCE + Duration::from_millis(400)).is_some() {}

    for n in 0..3 {
        put(&root, &format!("public/uploads/{n}/photo.png"), "bytes");
        std::thread::sleep(DEBOUNCE + Duration::from_millis(20));
    }
    assert_eq!(
        heard(Duration::from_millis(600)),
        None,
        "a stored file reloaded"
    );

    put(&root, "public/uploads/last.png", "bytes");
    put(&root, "public/logo.svg", "<svg/>");
    assert_eq!(heard(Duration::from_secs(5)), Some("reload"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_two_signals_are_named_for_the_client() {
    assert_eq!(Signal::Css.name(), "css");
    assert_eq!(Signal::Reload.name(), "reload");
}

/// Any new value means "you are looking at output from a server that no
/// longer exists", so it has to be stable within a process and unique across
/// one restart.
#[test]
fn the_boot_id_is_fixed_for_the_life_of_the_process() {
    assert_eq!(boot_id(), boot_id());
    assert!(boot_id().contains('-'), "{}", boot_id());
    assert!(!boot_id().is_empty());
}

/// Outside dev mode the router still wires this in, so it has to be safe to
/// build either way.
#[test]
fn the_dev_routes_build() {
    let _ = routes(PathBuf::from("public"));
}

// ------------------------------------------------------------ diagnostics

/// A process that has not announced itself as the project's server — a test
/// binary driving the router — writes nothing into `.rahti/dev.log`, so a test
/// run leaves a running server's diagnostics alone.
#[tokio::test]
async fn a_process_that_never_announced_does_not_write_the_log() {
    let _ = routes(PathBuf::from("public"));
    let marker = format!("not for the server's log {}", std::process::id());
    let body = serde_json::to_vec(&json!([{ "level": "warn", "message": marker }])).unwrap();
    assert_eq!(
        browser_log(Bytes::from(body)).await.status(),
        StatusCode::NO_CONTENT
    );
    record_server("warn", "test", &marker);

    let log = std::fs::read_to_string(LOG_PATH).unwrap_or_default();
    assert!(!log.contains(&marker), "{log}");
}

/// A 5xx answered on purpose stays an error in the log, and says so.
#[test]
fn a_deliberate_server_error_is_marked_in_its_record() {
    let failure = server_entry("error", "rpc", "rahti: 500", false);
    assert_eq!(failure["level"], "error");
    assert!(failure.get("deliberate").is_none(), "{failure}");
    let answer = server_entry("error", "rpc", "rahti: 503", true);
    assert_eq!(answer["level"], "error");
    assert_eq!(answer["deliberate"], true);
}

#[test]
fn browser_diagnostics_are_bounded_and_given_server_context() {
    let oversized = "x".repeat(MAX_LOG_FIELD + 10);
    let body = serde_json::to_vec(&json!([{
        "level": "error",
        "message": oversized,
        "url": "http://127.0.0.1:3000/counter",
        "source": "http://127.0.0.1:3000/counter",
        "line": 12,
        "column": 7,
        "ignored": "not copied"
    }]))
    .unwrap();

    let entries = browser_entries(&body).expect("valid diagnostics");
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry["kind"], "browser");
    assert_eq!(entry["level"], "error");
    assert_eq!(entry["line"], 12);
    assert!(entry["message"].as_str().unwrap().ends_with("…[truncated]"));
    assert!(entry.get("ignored").is_none());
    assert!(entry.get("receivedAtMs").is_some());
    assert_eq!(entry["boot"], boot_id());
}

#[test]
fn malformed_browser_diagnostics_are_refused() {
    assert!(browser_entries(b"not-json").is_err());
    assert!(browser_entries(br#"{"message":"not an array"}"#).is_err());
}

#[test]
fn one_request_cannot_write_an_unbounded_number_of_entries() {
    let values: Vec<Value> = (0..MAX_LOG_ENTRIES + 10)
        .map(|n| json!({ "level": "warn", "message": n.to_string() }))
        .collect();
    let body = serde_json::to_vec(&values).unwrap();
    assert_eq!(browser_entries(&body).unwrap().len(), MAX_LOG_ENTRIES);
}

#[test]
fn a_source_location_reads_like_a_browser_location() {
    let entry = json!({
        "source": "http://127.0.0.1:3000/counter",
        "line": 14,
        "column": 9
    });
    assert_eq!(source_of(&entry), " — http://127.0.0.1:3000/counter:14:9");
}

fn entry(fields: &[(&str, &str)]) -> Map<String, Value> {
    fields
        .iter()
        .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
        .collect()
}

/// A diagnostic that names a component is tied to the file it came from:
/// the runtime names it by its description key after its tag.
#[test]
fn a_named_component_resolves_to_its_file() {
    let from_message = entry(&[(
        "message",
        "[PP-ERROR] An effect of <x-card> (src/components/card.rs#Card) failed",
    )]);
    assert_eq!(
        source_file(&from_message).as_deref(),
        Some("src/components/card.rs")
    );
    let route_file = entry(&[("component", "src/app/page.rs")]);
    assert_eq!(source_file(&route_file).as_deref(), Some("src/app/page.rs"));
    // Text in parentheses that is no key names nothing.
    let other = entry(&[("message", "[PP-ERROR] <x-card> (a button) failed")]);
    assert_eq!(source_file(&other), None);
    assert_eq!(source_file(&entry(&[("component", "card")])), None);
}

/// `status` lists the routes a browser opened, and a client navigation opens
/// one as surely as a page load does: both are recorded as `load`.
#[test]
fn the_client_records_navigations_as_well_as_loads() {
    let script = client_script();
    assert!(script.contains(r#"loaded("page loaded");"#));
    assert!(script.contains(r#"loaded("page navigated");"#));
    // Each load says whether the page was visible, and a frame follows it.
    assert!(script.contains("visibility: document.visibilityState"));
    // The frame answers for each route loaded since the one before it.
    assert!(script.contains(r#"{ level: "frame", message: "animation frame ran", url }"#));
    // A call typed into the console is not the page's, and the focused
    // boundary is never sent as the failing one.
    // A page left before its frame says so.
    assert!(script.contains(r#"level: "left""#));
    assert!(script.contains("if (typedByHand(trace)) return;"));
    assert!(script.contains("...focused(),"));
    assert!(!script.contains("reportedComponent"));
    for hook in ["\"pushState\"", "\"replaceState\"", "\"popstate\""] {
        assert!(script.contains(hook), "{hook}");
    }
}

// ------------------------------------------------------ simulated bridge

/// The simulated bridge is part of the dev client, so it is served exactly
/// when the client is and never in a release build.
#[test]
fn the_client_carries_the_native_command_list() {
    let script = client_script();
    assert!(!script.contains(NATIVE_COMMANDS_SLOT), "the slot is filled");
    for (name, capability, _) in NATIVE_COMMANDS {
        assert!(script.contains(&format!("\"name\":\"{name}\"")), "{name}");
        assert!(
            script.contains(&format!("\"capability\":\"{capability}\"")),
            "{capability}"
        );
    }
    assert!(script.contains("\"only\":\"android\""));
    assert!(script.contains("\"only\":null"));
}

/// A package under `cargo rahti native dev` runs this client too, beside the
/// real bridge, which must win.
#[test]
fn the_simulated_bridge_never_replaces_a_real_one() {
    let script = client_script();
    let guard = script
        .find("if (window.rahtiNative) return;")
        .expect("a guard on an existing bridge");
    let publish = script
        .find("window.rahtiNative = api;")
        .expect("the bridge is published");
    assert!(guard < publish);
}

/// Command names are underscores and capabilities hyphens, as the real
/// bridge's `invoke` and `has` take them.
#[test]
fn the_native_command_list_is_spelled_like_the_bridge() {
    for (name, capability, only) in NATIVE_COMMANDS {
        assert!(!name.contains('-'), "{name}");
        assert_eq!(capability.replace('-', "_"), *name);
        assert!(only.is_none_or(|only| ["android", "windows"].contains(&only)));
    }
}

// ------------------------------------------------- where client code is from

static WRITTEN: [crate::client::ClientOrigin; 12] = {
    use crate::client::{ClientKind, ClientOrigin};
    [
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "team.name",
            file: "src/app/teams/page.rs",
            line: 42,
            component: "src/app/teams/page.rs",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "team.name",
            file: "src/components/team_card.rs",
            line: 9,
            component: "src/components/team_card.rs#TeamCard",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "label(\"a\")",
            file: "src/app/page.rs",
            line: 7,
            component: "src/app/page.rs",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Handler,
            key: "save()",
            file: "src/app/page.rs",
            line: 12,
            component: "src/app/page.rs",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Script,
            key: "page_1",
            file: "src/app/page.rs",
            line: 20,
            component: "src/app/page.rs",
            attribute: "",
        },
        // One source in two blocks of one file.
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "tick",
            file: "src/app/lab/page.rs",
            line: 144,
            component: "src/app/lab/page.rs#Counter",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "tick",
            file: "src/app/lab/page.rs",
            line: 43,
            component: "src/app/lab/page.rs#Frame",
            attribute: "",
        },
        // One source written by a page and handed to a component, and the
        // same source in another block of that component's file.
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "beat",
            file: "src/app/lab/page.rs",
            line: 114,
            component: "src/app/lab/page.rs",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "beat",
            file: "src/components/chip.rs",
            line: 123,
            component: "src/components/chip.rs#Other",
            attribute: "",
        },
        // Rows' keys: one list in the frame, two in the counter.
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "field.id",
            file: "src/app/lab/page.rs",
            line: 49,
            component: "src/app/lab/page.rs#Frame",
            attribute: "key",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "row.id",
            file: "src/app/lab/page.rs",
            line: 150,
            component: "src/app/lab/page.rs#Counter",
            attribute: "key",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "cell.id",
            file: "src/app/lab/page.rs",
            line: 170,
            component: "src/app/lab/page.rs#Counter",
            attribute: "key",
        },
    ]
};

/// The registry those origins belong to. Its module puts `label("a")` on
/// line 6, `team.name` on line 7, `save()` on line 10, and the script on
/// lines 13 to 18, with the script's own first line on 14.
fn origins() -> crate::client::Origins {
    use crate::client::{ClientCode, ClientKind};
    crate::client::Origins::of(
        &[
            ClientCode {
                kind: ClientKind::Expression,
                key: "team.name",
                js: "(__pp_scope) => 1",
                props_only: false,
            },
            ClientCode {
                kind: ClientKind::Expression,
                key: "label(\"a\")",
                js: "(__pp_scope) => 2",
                props_only: false,
            },
            ClientCode {
                kind: ClientKind::Handler,
                key: "save()",
                js: "function (__pp_scope, __pp_event) {}",
                props_only: false,
            },
            ClientCode {
                kind: ClientKind::Script,
                key: "page_1",
                js: "function page_1(pp, __pp_server) {\n\nconst a = 1;\nboom();\nreturn { pp };\n}",
                props_only: false,
            },
        ],
        &WRITTEN,
    )
}

#[test]
fn nested_render_failure_locates_the_writer_and_both_calls() {
    use crate::client::RenderSite;
    inventory::submit! { RenderSite { owner: "form.rs#Form", tag: Some("x-dialog"), expression: None, file: "form.rs", line: 53, column: 7 } }
    inventory::submit! { RenderSite { owner: "page.rs", tag: Some("x-form"), expression: None, file: "page.rs", line: 370, column: 12 } }
    inventory::submit! { RenderSite { owner: "form.rs#Form", tag: None, expression: Some("draft"), file: "form.rs", line: 60, column: 18 } }
    let message = "[PP-ERROR] Component <x-dialog> (dialog.rs#Dialog) was not rendered: its markup holds a <textarea> with {draft} and a value attribute: use one value binding. Parent <x-form> (form.rs#Form). Called from <pulse-route-0> (page.rs). Writer <x-form> (form.rs#Form).";
    let entry = located(json!({"message":message, "expression":"draft"}));
    assert_eq!(entry["at"], json!(["form.rs:60:18"]));
    assert_eq!(entry["file"], "form.rs");
    assert_eq!(
        entry["calledFrom"],
        json!(["form.rs:53:7", "page.rs:370:12"])
    );
    let entry = located(json!({"message":message}));
    assert_eq!(entry["at"], json!(["form.rs:53:7"]));
    assert_eq!(entry["calledFrom"], json!(["page.rs:370:12"]));
}

fn located(entry: Value) -> Value {
    located_in(entry, &Written::default())
}

fn located_in(entry: Value, written: &Written) -> Value {
    let Value::Object(mut entry) = entry else {
        panic!("an object")
    };
    locate(&mut entry, &origins(), written);
    Value::Object(entry)
}

/// The record the runtime writes today: the expression is quoted in the
/// message and the frame that threw is in the client registry.
#[test]
fn a_failed_binding_names_the_lines_it_was_written_on() {
    let entry = located(json!({
        "level": "error",
        "message": "[PP-ERROR] Template Expression Failed: \"team.name\" TypeError: Cannot read properties of undefined (reading 'name')\nTypeError: Cannot read properties of undefined (reading 'name')\n    at team.name (http://localhost:3113/_rahti/client.js:7:6)\n    at Array.t (http://localhost:3113/js/pp-reactive-v2.min.js:2:28653)",
    }));
    assert_eq!(entry["expression"], "team.name");
    assert_eq!(
        entry["at"],
        json!(["src/app/teams/page.rs:42", "src/components/team_card.rs:9"])
    );
    // Two files wrote it and nothing says which ran: neither is named.
    assert_eq!(entry["atAmbiguous"], true);
    assert_eq!(entry.get("file"), None);
}

/// The same source written in several files is narrowed to the block the
/// runtime named, whose instances it numbers, without a manifest: `html!`
/// recorded the block with each place.
#[test]
fn the_block_the_runtime_named_picks_the_place() {
    let entry = located(json!({
        "message": "[PP-ERROR] a binding failed",
        "expression": "team.name",
        "component": "src/components/team_card.rs#TeamCard",
    }));
    assert_eq!(entry["at"], json!(["src/components/team_card.rs:9"]));
    assert_eq!(entry["file"], "src/components/team_card.rs");
    assert_eq!(entry.get("atAmbiguous"), None);

    // A boundary the page renamed says which block the server wrote.
    let renamed = located(json!({
        "message": "[PP-ERROR] a binding failed",
        "expression": "team.name",
        "component": "src/components/team_card.rs#TeamCard",
        "block": "src/components/team_card.rs#TeamCard",
    }));
    assert_eq!(renamed["at"], json!(["src/components/team_card.rs:9"]));
    assert_eq!(renamed.get("atAmbiguous"), None);
}

/// A report that names a block and no code, as one about a list's keys is,
/// is given the line that block starts on: its script, else its first
/// binding.
#[test]
fn a_report_with_no_code_names_where_its_block_starts() {
    let entry = located(json!({
        "level": "warn",
        "message": "[PP-WARN] Duplicate key values detected: 3",
        "component": "src/app/page.rs",
    }));
    assert_eq!(entry.get("at"), None);
    assert_eq!(entry["blockAt"], "src/app/page.rs:20");
    assert_eq!(entry["file"], "src/app/page.rs");

    let scriptless = located(
        json!({ "level": "warn", "message": "[PP-WARN] odd", "component": "src/app/lab/page.rs#Frame" }),
    );
    assert_eq!(scriptless["blockAt"], "src/app/lab/page.rs:43");
}

/// A report about duplicate keys is about the `key={…}` the block's rows are
/// written with: their place is `at`, and with more than one list in the
/// block, every one of them, ambiguous.
#[test]
fn a_duplicate_key_report_names_the_blocks_keys() {
    let one = located(json!({
        "level": "warn",
        "message": "[PP-WARN] Duplicate key values detected: 3",
        "component": "src/app/lab/page.rs#Frame",
    }));
    assert_eq!(one["at"], json!(["src/app/lab/page.rs:49"]));
    assert_eq!(one.get("atAmbiguous"), None);
    assert_eq!(one.get("blockAt"), None);
    assert_eq!(one["file"], "src/app/lab/page.rs");

    let two = located(json!({
        "level": "warn",
        "message": "[PP-WARN] Duplicate key values detected: a, b",
        "component": "src/app/lab/page.rs#Counter",
    }));
    assert_eq!(
        two["at"],
        json!(["src/app/lab/page.rs:150", "src/app/lab/page.rs:170"])
    );
    assert_eq!(two["atAmbiguous"], true);

    // Another report naming only the block is not about keys.
    let other = located(
        json!({ "level": "warn", "message": "[PP-WARN] odd", "component": "src/app/lab/page.rs#Frame" }),
    );
    assert_eq!(other.get("at"), None);
    assert_eq!(other["blockAt"], "src/app/lab/page.rs:43");
}

/// Two blocks of one file wrote the same source: the block the runtime named
/// picks the line, and a report that names no block lists both lines, lowest
/// first, as uncertain.
#[test]
fn the_block_picks_the_line_within_one_file() {
    let entry = located(json!({
        "message": "[PP-ERROR] a binding failed",
        "expression": "tick",
        "component": "src/app/lab/page.rs#Counter",
    }));
    assert_eq!(entry["at"], json!(["src/app/lab/page.rs:144"]));
    assert_eq!(entry.get("atAmbiguous"), None);

    let unnamed =
        located(json!({ "message": "[PP-ERROR] a binding failed", "expression": "tick" }));
    assert_eq!(
        unnamed["at"],
        json!(["src/app/lab/page.rs:43", "src/app/lab/page.rs:144"])
    );
    assert_eq!(unnamed["atAmbiguous"], true);
    // Every place is in the one file, so it is still named.
    assert_eq!(unnamed["file"], "src/app/lab/page.rs");
}

/// A binding a page hands to a component is rendered by that component and
/// written in the page: the block the runtime names has no such code, so the
/// route the page was on picks the place, and never another route's file.
#[test]
fn session_policy_keeps_parameter_exceptions_unknown_and_normalizes_locales() {
    let mut settings = crate::auth::settings().as_ref().clone();
    settings.all_private = false;
    settings.auth_routes = vec!["/signin".into()];
    settings.private_routes = vec!["/orders".into(), "/notes/42".into()];
    assert_eq!(
        uniform_policy(&settings, "/orders/{id}", false),
        Some("private")
    );
    assert_eq!(uniform_policy(&settings, "/notes/{id}", false), None);
    assert_eq!(
        uniform_policy(&settings, "/docs/{*slug}", false),
        Some("public")
    );
    assert_eq!(
        uniform_policy(&settings, "/{lang}/signin", true),
        Some("sign-in")
    );
    assert_eq!(
        uniform_policy(&settings, "/{locale}/orders/{id}", true),
        Some("private")
    );
    settings.all_private = true;
    settings.public_routes = vec!["/api/open".into()];
    assert_eq!(uniform_policy(&settings, "/api/{name}", false), None);
    assert_eq!(
        uniform_policy(&settings, "/api/open", false),
        Some("public")
    );
    let manifest = written_from_manifest(
        r#"{"routes":[{"kind":"route","url":"/api/open","methods":["GET"]}]}"#,
    );
    assert_eq!(
        manifest.apis,
        vec![("/api/open".to_string(), vec!["GET".to_string()])]
    );
    assert!(manifest.routes.is_empty());
}

#[test]
fn the_route_picks_the_place_when_the_block_has_none() {
    let written = written_from_manifest(
        r#"{
          "routes": [
            { "kind": "page", "url": "/teams", "component": "src/app/teams/page.rs", "file": "src/app/teams/page.rs" },
            { "kind": "page", "url": "/teams/{id}", "component": "src/app/teams/[id]/page.rs", "file": "src/app/teams/[id]/page.rs" },
            { "kind": "page", "url": "/", "component": "src/app/page.rs", "file": "src/app/page.rs" }
          ],
          "layouts": [{ "component": "layout_aa", "file": "src/app/layout.rs", "wraps": ["/teams", "/"] }]
        }"#,
    );
    assert_eq!(
        written.files_of_route("/teams"),
        ["src/app/teams/page.rs", "src/app/layout.rs"]
    );
    assert_eq!(
        written.files_of_route("/teams/7"),
        ["src/app/teams/[id]/page.rs"]
    );
    assert!(written.files_of_route("/nowhere").is_empty());

    let entry = located_in(
        json!({
            "url": "http://localhost:3000/teams?tab=2",
            "message": "[PP-ERROR] Template Expression Failed: \"team.name\" ReferenceError: team is not defined",
            "component": "frame_77",
        }),
        &written,
    );
    assert_eq!(entry["at"], json!(["src/app/teams/page.rs:42"]));
    assert_eq!(entry["file"], "src/app/teams/page.rs");
    assert_eq!(entry.get("atAmbiguous"), None);

    // A route that wrote none of the places narrows nothing.
    let elsewhere = located_in(
        json!({ "url": "http://localhost:3000/", "expression": "team.name" }),
        &written,
    );
    assert_eq!(elsewhere["atAmbiguous"], true);
}

/// A binding that calls into its script fails on the script's line; the
/// binding the runtime reported is named beside it.
#[test]
fn a_frame_in_a_script_also_names_the_binding_that_called_it() {
    let entry = located(json!({
        "message": "[PP-ERROR] Template Expression Failed: \"label(\"a\")\" Error: no\n    at label (http://x/_rahti/client.js:16:1)",
        "expression": "label(\"a\")",
    }));
    assert_eq!(entry["at"], json!(["src/app/page.rs:22"]));
    assert_eq!(entry["calledFrom"], json!(["src/app/page.rs:7"]));
    assert_eq!(entry["expression"], "label(\"a\")");
}

/// A name nothing declares fails inside the runtime, with no frame in the
/// registry: the quoted source alone finds the line, quotes of its own
/// included.
#[test]
fn a_quoted_source_finds_the_line_without_a_frame() {
    let entry = located(json!({
        "message": "[PP-ERROR] Template Expression Failed: \"label(\"a\")\" ReferenceError: label is not defined\n    at et (http://x/js/pp-reactive-v2.min.js:2:28246)",
    }));
    assert_eq!(entry["expression"], "label(\"a\")");
    assert_eq!(entry["at"], json!(["src/app/page.rs:7"]));

    // A failed handler carries its source as `expression`.
    let code = located(
        json!({ "message": "[PP-ERROR] Handler failed: save() Error: x", "expression": "save()" }),
    );
    assert_eq!(code["at"], json!(["src/app/page.rs:12"]));

    // Source nothing registered is still said, with no place to name.
    let unknown = located(
        json!({ "message": "[PP-ERROR] Template Expression Failed: \"nope\" ReferenceError" }),
    );
    assert_eq!(unknown["expression"], "nope");
    assert_eq!(unknown.get("at"), None);
}

/// The fields the runtime's structured report arrives in: `expression` is
/// the failing source, and `component` narrows a source written in
/// several templates to the one that failed.
#[test]
fn a_reported_expression_and_component_name_one_line() {
    let entry = located(json!({
        "message": "[PP-ERROR] a binding failed",
        "expression": "team.name",
        "message": "[PP-ERROR] Component <x-team-card> (src/components/team_card.rs#TeamCard) failed",
    }));
    assert_eq!(entry["at"], json!(["src/components/team_card.rs:9"]));
    assert_eq!(entry["file"], "src/components/team_card.rs");

    // A component the message names does the same, and names the file when
    // no code is known.
    let named = located(
        json!({ "message": "[PP-ERROR] An effect of <x-team-card> (src/components/team_card.rs#TeamCard) failed" }),
    );
    assert_eq!(named["file"], "src/components/team_card.rs");
    assert_eq!(named.get("at"), None);
}

/// A frame inside a component script names the line of the script it is on,
/// from the stack of an uncaught error or from its `source` and `line`.
#[test]
fn a_frame_in_a_script_names_the_line_it_threw_on() {
    let entry = located(json!({
        "level": "uncaught",
        "message": "ReferenceError: boom is not defined",
        "stack": "ReferenceError: boom is not defined\n    at page_1 (http://x/_rahti/client.js:16:1)",
    }));
    assert_eq!(entry["at"], json!(["src/app/page.rs:22"]));
    assert_eq!(entry.get("expression"), None);

    let by_source =
        located(json!({ "message": "boom", "source": "http://x/_rahti/client.js", "line": 16 }));
    assert_eq!(by_source["at"], json!(["src/app/page.rs:22"]));

    let handler = located(
        json!({ "message": "[PP-ERROR] Handler failed: save() Error: x\n    at save() (http://x/_rahti/client.js?v=1:10:3)" }),
    );
    assert_eq!(handler["expression"], "save()");
    assert_eq!(handler["at"], json!(["src/app/page.rs:12"]));
}

// ------------------------------------------------ what a restart carries

fn carried_routes(records: &[Value]) -> Vec<&str> {
    records
        .iter()
        .map(|record| record["route"].as_str().unwrap())
        .collect()
}

/// An error a page reported outlives the restart that truncates the log,
/// until the route loads again; a route that loaded since answers for
/// itself.
#[test]
fn a_restart_carries_the_errors_no_load_has_answered() {
    let earlier = [
        json!({"kind":"session","boot":"old"}),
        // Carried into the old boot and never loaded under it: carried on.
        json!({"kind":"carried","boot":"old","fromBoot":"older","route":"/waiting","level":"error","message":"still unknown"}),
        // Carried into the old boot and loaded cleanly under it: answered.
        json!({"kind":"carried","boot":"old","fromBoot":"older","route":"/fixed","level":"error","message":"was broken"}),
        json!({"kind":"browser","boot":"old","level":"load","url":"http://x/fixed"}),
        // Reported under the old boot.
        json!({"kind":"browser","boot":"old","level":"load","url":"http://x/todo?a=1"}),
        json!({"kind":"browser","boot":"old","level":"error","url":"http://x/todo?a=1","message":"broken","stack":"Error\n at x","at":["src/app/todo/page.rs:3"]}),
        json!({"kind":"browser","boot":"old","level":"warn","url":"http://x/quiet","message":"odd"}),
        json!({"kind":"server","boot":"old","level":"error","message":"not a page"}),
    ]
    .map(|line| line.to_string())
    .join("\n");

    let records = carry_over(&served(&earlier), None, "new");
    assert_eq!(carried_routes(&records), ["/waiting", "/todo"]);
    assert_eq!(records[0]["boot"], "new");
    assert_eq!(records[0]["fromBoot"], "older");
    let todo = &records[1];
    assert_eq!(todo["kind"], "carried");
    assert_eq!(todo["boot"], "new");
    assert_eq!(todo["fromBoot"], "old");
    assert_eq!(todo["message"], "broken");
    assert_eq!(todo["at"], json!(["src/app/todo/page.rs:3"]));
    assert_eq!(todo.get("stack"), None);
}

/// A template edit applied without a build sends what its routes reported
/// to wait for a load after it, as `status` reads it live: a clean load
/// after the edit answers, a load from before it does not, and an edit to
/// another route's file leaves a route's errors where they are.
#[test]
fn an_error_answered_after_a_template_edit_is_not_carried() {
    let earlier = [
        json!({"kind":"session","boot":"old"}),
        json!({"kind":"browser","boot":"old","level":"load","url":"http://x/fixed"}),
        json!({"kind":"browser","boot":"old","level":"error","url":"http://x/fixed","message":"broken"}),
        json!({"kind":"browser","boot":"old","level":"load","url":"http://x/waiting"}),
        json!({"kind":"browser","boot":"old","level":"error","url":"http://x/waiting","message":"broken too"}),
        json!({"kind":"browser","boot":"old","level":"load","url":"http://x/other"}),
        json!({"kind":"browser","boot":"old","level":"error","url":"http://x/other","message":"elsewhere"}),
        json!({"kind":"patch","boot":"old","file":"src/app/page.rs","routes":["/fixed","/waiting"]}),
        json!({"kind":"browser","boot":"old","level":"load","url":"http://x/fixed"}),
        json!({"kind":"browser","boot":"old","level":"load","url":"http://x/other"}),
    ]
    .map(|line| line.to_string())
    .join("\n");

    let records = carry_over(&served(&earlier), None, "new");
    assert_eq!(carried_routes(&records), ["/waiting", "/other"]);
    assert_eq!(records[0]["message"], "broken too");
    assert_eq!(records[1]["message"], "elsewhere");
}

/// Reports of one failure differ in their stack, in the value the message
/// quotes and in the instance the runtime numbered: they are one carried
/// record with the latest words, and a distinct error keeps its place.
#[test]
fn reports_that_differ_by_stack_or_value_are_carried_as_one() {
    let error = |message: &str| {
        json!({"kind":"browser","boot":"old","level":"error","url":"http://x/lab","message":message,"at":["src/app/lab/page.rs:3"]}).to_string()
    };
    let mut lines: Vec<String> = (0..17)
        .map(|n| {
            error(&format!(
                "[PP-ERROR] probe {n} failed in card_ab_{n}\n    at t (http://x/js/pp-reactive-v2.min.js:2:{n})"
            ))
        })
        .collect();
    lines.push(error("[PP-ERROR] something else"));
    let records = carry_over(&served(&lines.join("\n")), None, "new");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["count"], 17);
    assert!(
        records[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("[PP-ERROR] probe 16 failed")
    );
    assert_eq!(records[1]["message"], "[PP-ERROR] something else");
}

/// The same error reported several times under a boot is carried once, with
/// how often, so a loop cannot crowd a route's other errors out.
#[test]
fn a_repeated_error_is_carried_once_with_its_count() {
    let error = |message: &str| {
        json!({"kind":"browser","boot":"old","level":"error","url":"http://x/todo","message":message,"at":["src/app/todo/page.rs:3"]}).to_string()
    };
    let earlier = [
        error("broken"),
        error("broken"),
        error("other"),
        error("broken"),
    ]
    .join("\n");
    let records = carry_over(&served(&earlier), None, "new");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["message"], "broken");
    assert_eq!(records[0]["count"], 3);
    assert_eq!(records[1].get("count"), None);

    // Carried again, the count is kept.
    let again = records
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(carry_over(&served(&again), None, "newer")[0]["count"], 3);
}

/// A page that was deleted cannot load again, so its error is not carried;
/// a dynamic route is matched by its pattern, and a route keeps few records.
#[test]
fn a_route_that_is_no_longer_a_page_is_not_carried() {
    let failed = |url: &str, message: &str| {
        json!({"kind":"browser","boot":"old","level":"uncaught","url":url,"message":message})
            .to_string()
    };
    let error = |url: &str| failed(url, "boom");
    let mut lines = vec![error("http://x/repro"), error("http://x/customers/7")];
    lines.extend((0..9).map(|index| failed("http://x/", &"boom".repeat(index + 1))));
    let pages = pages_from_manifest(
        r#"{"routes":[{"url":"/","kind":"page"},{"url":"/customers/{id}","kind":"page"},{"url":"/api","kind":"route"}]}"#,
    )
    .unwrap();
    assert_eq!(pages, ["/", "/customers/{id}"]);

    let records = carry_over(&served(&lines.join("\n")), Some(&pages), "new");
    let routes = carried_routes(&records);
    assert!(!routes.contains(&"/repro"), "{routes:?}");
    assert!(routes.contains(&"/customers/7"), "{routes:?}");
    assert_eq!(
        routes.iter().filter(|route| **route == "/").count(),
        MAX_CARRIED_PER_ROUTE
    );

    assert!(route_matches("/docs/{*slug}", "/docs/a/b"));
    assert!(!route_matches("/docs/{*slug}", "/docs"));
    assert!(!route_matches("/customers/{id}", "/customers/7/edit"));
    assert!(route_matches("/", "/"));
    assert!(pages_from_manifest("not json").is_none());
}

// ------------------------------------------------------------------- build

/// A build that started says so and nothing else: there is no output yet.
#[test]
fn a_build_that_started_is_an_event_with_no_message() {
    let event = build_event(br#"{"state":"building","message":"ignored"}"#).unwrap();
    assert_eq!(event.as_deref(), Some(r#"{"state":"building"}"#));
}

#[test]
fn a_failed_build_carries_the_compilers_output() {
    let event = build_event(br#"{"state":"failed","message":"error[E0425]: x\n --> a.rs:1"}"#)
        .unwrap()
        .unwrap();
    let event: Value = serde_json::from_str(&event).unwrap();
    assert_eq!(event["state"], "failed");
    assert_eq!(event["message"], "error[E0425]: x\n --> a.rs:1");
}

/// A build that finished without replacing the server clears the page.
#[test]
fn a_finished_build_clears_the_page() {
    assert_eq!(build_event(br#"{"state":"ok"}"#), Ok(None));
}

#[test]
fn a_build_report_that_is_not_one_is_refused() {
    assert!(build_event(b"not json").is_err());
    assert!(build_event(br#"{"state":"exploded"}"#).is_err());
    assert!(build_event(br#"{"message":"no state"}"#).is_err());
}

/// The output of a failed build is bounded: it is held for every page that
/// opens while the build is failing.
#[test]
fn a_long_compiler_output_is_cut() {
    let body = json!({ "state": "failed", "message": "e".repeat(MAX_BUILD_MESSAGE * 2) });
    let event = build_event(body.to_string().as_bytes()).unwrap().unwrap();
    assert!(event.len() < MAX_BUILD_MESSAGE + 200, "{}", event.len());
    assert!(event.contains("[truncated]"));
}

/// The client asks the next server for itself, and shows a build's state.
#[test]
fn the_client_asks_for_the_next_server_and_shows_builds() {
    let script = client_script();
    assert!(script.contains(BOOT_PATH), "it asks {BOOT_PATH}");
    assert!(script.contains("build: (data) =>"));
    // Trusted Types is enforced on every page: nothing is written as markup.
    assert!(!script.contains("innerHTML"));
}

/// An event with no data never reaches a page's listener.
#[test]
fn every_signal_carries_data() {
    for signal in [Signal::Css, Signal::Reload, Signal::Build, Signal::Session] {
        assert!(!signal_data(signal).is_empty(), "{}", signal.name());
    }
}

#[test]
fn a_build_report_may_say_a_patch_is_being_checked() {
    let event = build_event(br#"{"state":"checking"}"#).unwrap();
    assert_eq!(event.as_deref(), Some(CHECKING));
    assert!(client_script().contains(r#"state === "checking""#));
}

/// The log of a session the project's server wrote.
fn served(log: &str) -> String {
    format!("{}\n{log}", json!({"kind":"listening","boot":"old"}))
}

/// A test suite that drives the router with no server running writes the
/// log too, and breaks pages on purpose: its errors are not carried into the
/// next server, its loads answer for nothing, and what it inherited goes on.
#[test]
fn a_session_that_was_not_the_server_carries_only_what_it_inherited() {
    let earlier = [
        json!({"kind":"session","boot":"tests"}),
        json!({"kind":"carried","boot":"tests","fromBoot":"older","route":"/waiting","level":"error","message":"still unknown"}),
        json!({"kind":"browser","boot":"tests","level":"load","url":"http://x/waiting"}),
        json!({"kind":"browser","boot":"tests","level":"error","url":"http://x/broken-on-purpose","message":"broken"}),
    ]
    .map(|line| line.to_string())
    .join("\n");

    assert_eq!(
        carried_routes(&carry_over(&earlier, None, "new")),
        ["/waiting"]
    );
    assert_eq!(
        carried_routes(&carry_over(&served(&earlier), None, "new")),
        ["/broken-on-purpose"]
    );
}

static SESSION_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn dev_session_handoff_requires_token_same_origin_and_valid_cookie() {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    let _guard = SESSION_TEST_LOCK.lock().await;
    session::reset_for_tests();
    let secret = "test-dev-session-secret-0123456789abcdef";
    let cookie_name = "rahti_dev_test_session";
    crate::auth::configure(crate::auth::AuthSettings {
        secret: secret.into(),
        cookie: cookie_name.into(),
        ..crate::auth::AuthSettings::from_env()
    });

    // Build a signed cookie through the real auth layer on a tiny sign-in route.
    let auth_app = Router::new()
        .route(
            "/test-signin",
            axum::routing::get(|| async {
                crate::auth::sign_in(&json!({ "id": 1, "name": "Ada" }));
                "ok"
            }),
        )
        .layer(crate::auth::layer());
    let signin_res = auth_app
        .oneshot(Request::get("/test-signin").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let set_cookie = signin_res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    let cookie_pair = set_cookie.split(';').next().unwrap().to_string();

    let app = routes(PathBuf::from("public"));
    let tok = token();

    // Status without dev token is refused.
    let unauth = app
        .clone()
        .oneshot(
            Request::get(session::STATUS_PATH)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Mint before approval returns 409.
    let early_mint = app
        .clone()
        .oneshot(
            Request::post(session::MINT_PATH)
                .header(TOKEN_HEADER, tok)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(early_mint.status(), StatusCode::CONFLICT);

    // Request session handoff.
    let req_res = app
        .clone()
        .oneshot(
            Request::post(session::REQUEST_PATH)
                .header(TOKEN_HEADER, tok)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"paths":["/chat"]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(req_res.status(), StatusCode::OK);
    let req_bytes = axum::body::to_bytes(req_res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let req_json: Value = serde_json::from_slice(&req_bytes).unwrap();
    let id = req_json["id"].as_str().unwrap().to_string();
    assert!(req_json["code"].as_str().unwrap().contains('-'));

    // Cross-origin approval is refused.
    let cross = app
        .clone()
        .oneshot(
            Request::post(session::RESPOND_PATH)
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "https://evil.example")
                .header("sec-fetch-site", "cross-site")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "id": id, "decision": "approve" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross.status(), StatusCode::FORBIDDEN);

    // Same-origin approval without a session cookie returns 400.
    let unsigned = app
        .clone()
        .oneshot(
            Request::post(session::RESPOND_PATH)
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "id": id, "decision": "approve" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unsigned.status(), StatusCode::BAD_REQUEST);

    // Same-origin approval with valid HttpOnly session cookie succeeds.
    let approved = app
        .clone()
        .oneshot(
            Request::post(session::RESPOND_PATH)
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, &cookie_pair)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "id": id, "decision": "approve" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(approved.status(), StatusCode::OK);

    // Session status reports active=true and never leaks the cookie value.
    let status_res = app
        .clone()
        .oneshot(
            Request::get(session::STATUS_PATH)
                .header(TOKEN_HEADER, tok)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status_res.status(), StatusCode::OK);
    let status_text = String::from_utf8(
        axum::body::to_bytes(status_res.into_body(), 16 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let status_json: Value = serde_json::from_str(&status_text).unwrap();
    assert_eq!(status_json["active"], true);
    assert!(!status_text.contains(&cookie_pair));

    // Mint a single-use redeem path.
    let mint_res = app
        .clone()
        .oneshot(
            Request::post(session::MINT_PATH)
                .header(TOKEN_HEADER, tok)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mint_res.status(), StatusCode::OK);
    let mint_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(mint_res.into_body(), 16 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    let redeem_path = mint_json["redeemPath"].as_str().unwrap().to_string();

    // Non-local Host cannot redeem.
    let remote = app
        .clone()
        .oneshot(
            Request::get(&redeem_path)
                .header(header::HOST, "example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(remote.status(), StatusCode::FORBIDDEN);

    // Local Host redeems once and receives HttpOnly Set-Cookie.
    let redeemed = app
        .clone()
        .oneshot(
            Request::get(&redeem_path)
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(redeemed.status(), StatusCode::OK);
    let redeemed_cookie = redeemed
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(redeemed_cookie.starts_with(&format!("{cookie_pair};")));
    assert!(redeemed_cookie.contains("HttpOnly"));

    // Single-use: replaying the same redeem path is refused.
    let replay = app
        .clone()
        .oneshot(
            Request::get(&redeem_path)
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::FORBIDDEN);

    // Revoke clears the active grant.
    let revoked = app
        .clone()
        .oneshot(
            Request::post(session::REVOKE_PATH)
                .header(TOKEN_HEADER, tok)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
    assert_eq!(session::summary()["active"], false);
}

#[tokio::test]
async fn dev_session_denial_clears_pending_and_records_decision() {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    let _guard = SESSION_TEST_LOCK.lock().await;
    session::reset_for_tests();
    let app = routes(PathBuf::from("public"));
    let tok = token();

    let req_res = app
        .clone()
        .oneshot(
            Request::post(session::REQUEST_PATH)
                .header(TOKEN_HEADER, tok)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"paths":["/account"]}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let req_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(req_res.into_body(), 16 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    let id = req_json["id"].as_str().unwrap().to_string();

    let deny = app
        .clone()
        .oneshot(
            Request::post(session::RESPOND_PATH)
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({ "id": id, "decision": "deny" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(deny.status(), StatusCode::OK);

    let status_res = app
        .clone()
        .oneshot(
            Request::get(session::STATUS_PATH)
                .header(TOKEN_HEADER, tok)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status_json: Value = serde_json::from_slice(
        &axum::body::to_bytes(status_res.into_body(), 16 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(status_json["active"], false);
    assert!(status_json["pending"].is_null());
    assert_eq!(status_json["lastDecision"]["decision"], "denied");
    assert!(client_script().contains("session: (data) =>"));
}

#[test]
fn performance_groups_prefer_literals_then_parameters_over_catch_alls() {
    let written = written_from_manifest(
        r#"{"routes":[
        {"kind":"page","url":"/items/{*rest}","file":"deep"},
        {"kind":"page","url":"/items/{id}","file":"item"},
        {"kind":"page","url":"/items/new","file":"new"}
    ]}"#,
    );
    for (path, pattern) in [
        ("/items/new", "/items/new"),
        ("/items/123", "/items/{id}"),
        ("/items/a/b", "/items/{*rest}"),
    ] {
        assert_eq!(written.page(path).unwrap().0, pattern);
    }
    assert!(written.page("/missing").is_none());
}

/// A call counts for the API route the router answers it with, under a method
/// the route declares.
#[test]
fn a_call_is_counted_for_the_endpoint_that_answers_it() {
    let written = written_from_manifest(
        r#"{"routes":[
            {"kind":"route","url":"/api/{*rest}","methods":["GET"]},
            {"kind":"route","url":"/api/items/{id}","methods":["GET","DELETE"]},
            {"kind":"route","url":"/api/items/latest","methods":["GET"]},
            {"kind":"page","url":"/api/docs","file":"src/app/api/docs/page.rs"}
        ]}"#,
    );
    assert_eq!(
        written.api("GET", "/api/items/latest"),
        Some(("/api/items/latest", "GET"))
    );
    assert_eq!(
        written.api("DELETE", "/api/items/7"),
        Some(("/api/items/{id}", "DELETE"))
    );
    assert_eq!(
        written.api("GET", "/api/other/x"),
        Some(("/api/{*rest}", "GET"))
    );
    // A method the route does not declare, a page, and no route at all.
    assert_eq!(written.api("POST", "/api/items/7"), None);
    assert_eq!(written.api("GET", "/api/docs"), None);
    assert_eq!(written.api("GET", "/"), None);
}

/// What the client measured reaches the log, and nothing it did not name.
#[test]
fn a_collapsed_element_keeps_its_measurements() {
    let body = json!([{
        "level":"collapsed","message":"section is 0px tall","url":"http://x/docs",
        "element":"section.card","height":0,"contentHeight":212,"count":3,
        "cause":"flex-shrink","viewport":"1280x800","text":"private words"
    }])
    .to_string();
    let entry = &browser_entries(body.as_bytes()).unwrap()[0];
    assert_eq!(entry["element"], "section.card");
    assert_eq!(entry["contentHeight"], 212);
    assert_eq!(entry["count"], 3);
    assert_eq!(entry["viewport"], "1280x800");
    assert!(entry.get("text").is_none());
}

/// So does what it measured of a text: its colours, and never its words.
#[test]
fn an_unreadable_text_keeps_its_colours() {
    let sent = json!({
        "level":"unreadable","message":"h3 is #ededed on #ffffff","url":"http://x/docs",
        "element":"h3.name","surface":"article.bg-white","color":"#ededed",
        "background":"#ffffff","ratio":1.17,"scheme":"dark","count":2,"viewport":"1280x800"
    });
    let mut body = sent.clone();
    body["text"] = json!("private words");
    let entry = &browser_entries(json!([body]).to_string().as_bytes()).unwrap()[0];
    for (field, value) in sent.as_object().unwrap() {
        assert_eq!(&entry[field], value, "{field}");
    }
    assert!(entry.get("text").is_none());
}

/// A record names its component by a key of the source, not by the handle
/// the runtime holds the boundary under. A key it gave is kept.
#[test]
fn a_component_is_named_by_its_key_and_not_by_a_runtime_handle() {
    let component = |component: &str, message: &str| {
        let body = json!([{"level":"error","component":component,"message":message}]).to_string();
        browser_entries(body.as_bytes()).unwrap()[0]["component"].clone()
    };
    let message = "[PP-ERROR] Failed in <pulse-route-1> (src/app/teams/page.rs): boom";
    assert_eq!(component("native_2", message), "src/app/teams/page.rs");
    assert_eq!(
        component("src/components/card.rs#Card", message),
        "src/components/card.rs#Card"
    );
    assert_eq!(component("native_2", "boom"), "native_2");
}
