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

const MANIFEST: &str = r#"{
  "routes": [{ "url": "/", "component": "page_33bf1147", "file": "src/app/page.rs" }],
  "layouts": [{ "component": "layout_aa", "file": "src/app/layout.rs" }],
  "errors": [],
  "loading": [{ "component": "loading_bb", "file": "src/app/loading.rs" }]
}"#;

fn entry(fields: &[(&str, &str)]) -> Map<String, Value> {
    fields
        .iter()
        .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
        .collect()
}

/// A diagnostic that names a component is tied to the file it came from.
#[test]
fn a_named_component_resolves_to_its_file() {
    let files = written_from_manifest(MANIFEST);
    assert_eq!(files.components.len(), 3);
    let from_field = entry(&[("component", "page_33bf1147 (main)")]);
    assert_eq!(
        source_file(&from_field, &files).as_deref(),
        Some("src/app/page.rs")
    );
    // The runtime numbers the instances of one block.
    let numbered = entry(&[("component", "page_33bf1147_2 (main)")]);
    assert_eq!(
        source_file(&numbered, &files).as_deref(),
        Some("src/app/page.rs")
    );
    let other = entry(&[("component", "page_33bf1147_b (main)")]);
    assert_eq!(source_file(&other, &files), None);
}

/// So does one whose stack runs through a component script in the client
/// registry, whose function is named after the component's boundary.
#[test]
fn a_component_stack_frame_resolves_to_its_file() {
    let files = written_from_manifest(MANIFEST);
    let from_stack = entry(&[(
        "stack",
        "TypeError: x is undefined\n    at walkIn (http://localhost:3000/_rahti/client.js:12:7)\n    at loading_bb (http://localhost:3000/_rahti/client.js:9:3)",
    )]);
    assert_eq!(
        source_file(&from_stack, &files).as_deref(),
        Some("src/app/loading.rs")
    );

    let unknown = entry(&[(
        "stack",
        "at nobody (http://localhost:3000/_rahti/client.js:1:1)",
    )]);
    assert_eq!(source_file(&unknown, &files), None);
    assert!(written_from_manifest("not json").components.is_empty());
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

static WRITTEN: [crate::client::ClientOrigin; 13] = {
    use crate::client::{ClientKind, ClientOrigin};
    [
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "team.name",
            file: "src/app/teams/page.rs",
            line: 42,
            component: "page_teams",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "team.name",
            file: "src/components/team_card.rs",
            line: 9,
            component: "team_card_1",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "label(\"a\")",
            file: "src/app/page.rs",
            line: 7,
            component: "page_1",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Handler,
            key: "save()",
            file: "src/app/page.rs",
            line: 12,
            component: "page_1",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Script,
            key: "page_1",
            file: "src/app/page.rs",
            line: 20,
            component: "page_1",
            attribute: "",
        },
        // One source in two blocks of one file.
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "tick",
            file: "src/app/lab/page.rs",
            line: 144,
            component: "lab_counter_1",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "tick",
            file: "src/app/lab/page.rs",
            line: 43,
            component: "lab_frame_1",
            attribute: "",
        },
        // A scripted child block of the page, written between the tags of
        // a component on line 7: `html!` gives it its own id, and its script
        // comes first.
        ClientOrigin {
            kind: ClientKind::Script,
            key: "page_1_c7",
            file: "src/app/page.rs",
            line: 8,
            component: "page_1_c7",
            attribute: "",
        },
        // One source written by a page and handed to a component, and the
        // same source in another block of that component's file.
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "beat",
            file: "src/app/lab/page.rs",
            line: 114,
            component: "lab_page_1",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "beat",
            file: "src/components/chip.rs",
            line: 123,
            component: "chip_other",
            attribute: "",
        },
        // Rows' keys: one list in the frame, two in the counter.
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "field.id",
            file: "src/app/lab/page.rs",
            line: 49,
            component: "lab_frame_1",
            attribute: "key",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "row.id",
            file: "src/app/lab/page.rs",
            line: 150,
            component: "lab_counter_1",
            attribute: "key",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "cell.id",
            file: "src/app/lab/page.rs",
            line: 170,
            component: "lab_counter_1",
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
            },
            ClientCode {
                kind: ClientKind::Expression,
                key: "label(\"a\")",
                js: "(__pp_scope) => 2",
            },
            ClientCode {
                kind: ClientKind::Handler,
                key: "save()",
                js: "function (__pp_scope, __pp_event) {}",
            },
            ClientCode {
                kind: ClientKind::Script,
                key: "page_1",
                js: "function page_1(pp, __pp_server) {\n\nconst a = 1;\nboom();\nreturn { pp };\n}",
            },
        ],
        &WRITTEN,
    )
}

fn located(entry: Value, files: &[(&str, &str)]) -> Value {
    let written = Written {
        components: files
            .iter()
            .map(|(id, file)| (id.to_string(), file.to_string()))
            .collect(),
        routes: Vec::new(),
    };
    located_in(entry, &written)
}

fn located_in(entry: Value, written: &Written) -> Value {
    located_handed(entry, written, &[])
}

fn located_handed(entry: Value, written: &Written, handed: &[crate::unscoped::Handed]) -> Value {
    let Value::Object(mut entry) = entry else {
        panic!("an object")
    };
    locate(&mut entry, &origins(), written, handed);
    Value::Object(entry)
}

/// The record the runtime writes today: the expression is quoted in the
/// message and the frame that threw is in the client registry.
#[test]
fn a_failed_binding_names_the_lines_it_was_written_on() {
    let entry = located(
        json!({
            "level": "error",
            "message": "[PP-ERROR] Template Expression Failed: \"team.name\" TypeError: Cannot read properties of undefined (reading 'name')\nTypeError: Cannot read properties of undefined (reading 'name')\n    at team.name (http://localhost:3113/_rahti/client.js:7:6)\n    at Array.t (http://localhost:3113/js/pp-reactive-v2.min.js:2:28653)",
        }),
        &[],
    );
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
    let entry = located(
        json!({
            "message": "[PP-ERROR] a binding failed",
            "expression": "team.name",
            "component": "team_card_1_3",
        }),
        &[],
    );
    assert_eq!(entry["at"], json!(["src/components/team_card.rs:9"]));
    assert_eq!(entry["file"], "src/components/team_card.rs");
    assert_eq!(entry.get("atAmbiguous"), None);

    // A boundary the page renamed says which block the server wrote.
    let renamed = located(
        json!({
            "message": "[PP-ERROR] a binding failed",
            "expression": "team.name",
            "component": "team_card_1__pp1x9k2_a",
            "block": "team_card_1",
        }),
        &[],
    );
    assert_eq!(renamed["at"], json!(["src/components/team_card.rs:9"]));
    assert_eq!(renamed.get("atAmbiguous"), None);
}

/// A report that names a block and no code, as one about a list's keys is,
/// is given the line that block starts on: its script, else its first
/// binding.
#[test]
fn a_report_with_no_code_names_where_its_block_starts() {
    let entry = located(
        json!({
            "level": "warn",
            "message": "[PP-WARN] Duplicate key values detected: 3",
            "component": "page_1",
        }),
        &[],
    );
    assert_eq!(entry.get("at"), None);
    assert_eq!(entry["blockAt"], "src/app/page.rs:20");
    assert_eq!(entry["file"], "src/app/page.rs");

    let scriptless = located(
        json!({ "level": "warn", "message": "[PP-WARN] odd", "component": "lab_frame_1_2" }),
        &[],
    );
    assert_eq!(scriptless["blockAt"], "src/app/lab/page.rs:43");
}

/// A report about duplicate keys is about the `key={…}` the block's rows are
/// written with: their place is `at`, and with more than one list in the
/// block, every one of them, ambiguous.
#[test]
fn a_duplicate_key_report_names_the_blocks_keys() {
    let one = located(
        json!({
            "level": "warn",
            "message": "[PP-WARN] Duplicate key values detected: 3",
            "component": "lab_frame_1_2",
        }),
        &[],
    );
    assert_eq!(one["at"], json!(["src/app/lab/page.rs:49"]));
    assert_eq!(one.get("atAmbiguous"), None);
    assert_eq!(one.get("blockAt"), None);
    assert_eq!(one["file"], "src/app/lab/page.rs");

    let two = located(
        json!({
            "level": "warn",
            "message": "[PP-WARN] Duplicate key values detected: a, b",
            "component": "lab_counter_1",
        }),
        &[],
    );
    assert_eq!(
        two["at"],
        json!(["src/app/lab/page.rs:150", "src/app/lab/page.rs:170"])
    );
    assert_eq!(two["atAmbiguous"], true);

    // Another report naming only the block is not about keys.
    let other = located(
        json!({ "level": "warn", "message": "[PP-WARN] odd", "component": "lab_frame_1" }),
        &[],
    );
    assert_eq!(other.get("at"), None);
    assert_eq!(other["blockAt"], "src/app/lab/page.rs:43");
}

/// A scripted child block has an id of its own, and the runtime numbers
/// instances of either: the page's report starts at the page's script, the
/// child's at the child's, each instance at its own block's.
#[test]
fn a_block_is_told_from_a_scripted_child_written_in_it() {
    let block_at = |component: &str| {
        located(
            json!({ "level": "warn", "message": "[PP-WARN] keys", "component": component }),
            &[],
        )["blockAt"]
            .clone()
    };
    assert_eq!(block_at("page_1"), "src/app/page.rs:20");
    assert_eq!(block_at("page_1_2"), "src/app/page.rs:20");
    assert_eq!(block_at("page_1_c7"), "src/app/page.rs:8");
    assert_eq!(block_at("page_1_c7_2"), "src/app/page.rs:8");
}

/// Code a page wrote and a component placed — fragment-rooted children, a
/// template built in a `let` — runs in the component's block. No place is
/// that block's, so the place the page's render handed to it answers, and
/// not the same source written in another block of the component's file.
#[test]
fn code_handed_to_a_block_is_placed_where_it_was_written() {
    let written = Written {
        components: [(
            "chip_main".to_string(),
            "src/components/chip.rs".to_string(),
        )]
        .into_iter()
        .collect(),
        routes: Vec::new(),
    };
    let entry = json!({
        "message": "[PP-ERROR] ReferenceError: beat is not defined",
        "expression": "beat",
        "component": "chip_main",
    });
    let handed = [crate::unscoped::Handed {
        block: "chip_main",
        file: "src/app/lab/page.rs",
        line: 114,
    }];
    let placed = located_handed(entry, &written, &handed);
    assert_eq!(placed["at"], json!(["src/app/lab/page.rs:114"]));
    assert_eq!(placed.get("atAmbiguous"), None);
}

/// Two blocks of one file wrote the same source: the block the runtime named
/// picks the line, and a report that names no block lists both lines, lowest
/// first, as uncertain.
#[test]
fn the_block_picks_the_line_within_one_file() {
    let entry = located(
        json!({
            "message": "[PP-ERROR] a binding failed",
            "expression": "tick",
            "component": "lab_counter_1",
        }),
        &[],
    );
    assert_eq!(entry["at"], json!(["src/app/lab/page.rs:144"]));
    assert_eq!(entry.get("atAmbiguous"), None);

    let unnamed = located(
        json!({ "message": "[PP-ERROR] a binding failed", "expression": "tick" }),
        &[],
    );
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
fn the_route_picks_the_place_when_the_block_has_none() {
    let written = written_from_manifest(
        r#"{
          "routes": [
            { "kind": "page", "url": "/teams", "component": "page_teams", "file": "src/app/teams/page.rs" },
            { "kind": "page", "url": "/teams/{id}", "component": "page_team", "file": "src/app/teams/[id]/page.rs" },
            { "kind": "page", "url": "/", "component": "page_1", "file": "src/app/page.rs" }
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
    let entry = located(
        json!({
            "message": "[PP-ERROR] Template Expression Failed: \"label(\"a\")\" Error: no\n    at label (http://x/_rahti/client.js:16:1)",
            "expression": "label(\"a\")",
        }),
        &[],
    );
    assert_eq!(entry["at"], json!(["src/app/page.rs:22"]));
    assert_eq!(entry["calledFrom"], json!(["src/app/page.rs:7"]));
    assert_eq!(entry["expression"], "label(\"a\")");
}

/// A name nothing declares fails inside the runtime, with no frame in the
/// registry: the quoted source alone finds the line, quotes of its own
/// included.
#[test]
fn a_quoted_source_finds_the_line_without_a_frame() {
    let entry = located(
        json!({
            "message": "[PP-ERROR] Template Expression Failed: \"label(\"a\")\" ReferenceError: label is not defined\n    at et (http://x/js/pp-reactive-v2.min.js:2:28246)",
        }),
        &[],
    );
    assert_eq!(entry["expression"], "label(\"a\")");
    assert_eq!(entry["at"], json!(["src/app/page.rs:7"]));

    // A failed handler carries its source as `expression`.
    let code = located(
        json!({ "message": "[PP-ERROR] Handler failed: save() Error: x", "expression": "save()" }),
        &[],
    );
    assert_eq!(code["at"], json!(["src/app/page.rs:12"]));

    // Source nothing registered is still said, with no place to name.
    let unknown = located(
        json!({ "message": "[PP-ERROR] Template Expression Failed: \"nope\" ReferenceError" }),
        &[],
    );
    assert_eq!(unknown["expression"], "nope");
    assert_eq!(unknown.get("at"), None);
}

/// The fields the runtime's structured report arrives in: `expression` is
/// the failing source, and `component` narrows a source written in
/// several templates to the one that failed.
#[test]
fn a_reported_expression_and_component_name_one_line() {
    let entry = located(
        json!({
            "message": "[PP-ERROR] a binding failed",
            "expression": "team.name",
            "component": "team_card_1 (div)",
        }),
        &[("team_card_1", "src/components/team_card.rs")],
    );
    assert_eq!(entry["at"], json!(["src/components/team_card.rs:9"]));
    assert_eq!(entry["file"], "src/components/team_card.rs");

    // A component the message names does the same, and names the file when
    // no code is known.
    let named = located(
        json!({ "message": "[PP-ERROR] effect failed for component \"team_card_1\"" }),
        &[("team_card_1", "src/components/team_card.rs")],
    );
    assert_eq!(named["file"], "src/components/team_card.rs");
    assert_eq!(named.get("at"), None);
}

/// A frame inside a component script names the line of the script it is on,
/// from the stack of an uncaught error or from its `source` and `line`.
#[test]
fn a_frame_in_a_script_names_the_line_it_threw_on() {
    let entry = located(
        json!({
            "level": "uncaught",
            "message": "ReferenceError: boom is not defined",
            "stack": "ReferenceError: boom is not defined\n    at page_1 (http://x/_rahti/client.js:16:1)",
        }),
        &[],
    );
    assert_eq!(entry["at"], json!(["src/app/page.rs:22"]));
    assert_eq!(entry.get("expression"), None);

    let by_source = located(
        json!({ "message": "boom", "source": "http://x/_rahti/client.js", "line": 16 }),
        &[],
    );
    assert_eq!(by_source["at"], json!(["src/app/page.rs:22"]));

    let handler = located(
        json!({ "message": "[PP-ERROR] Handler failed: save() Error: x\n    at save() (http://x/_rahti/client.js?v=1:10:3)" }),
        &[],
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

/// An error Rahti found while it rendered a page is carried as one a page
/// reported is: the route answers for it once it loads under the new boot.
#[test]
fn a_restart_carries_an_error_found_while_rendering() {
    let earlier = json!({
        "kind": "render", "boot": "old", "level": "error", "url": "/orders",
        "at": ["src/app/orders/page.rs:12"], "expression": "tick",
        "message": "rahti[RAHTI_UNSCOPED_BINDING]: `tick`, read at src/app/orders/page.rs:12",
    })
    .to_string();

    let records = carry_over(&served(&earlier), None, "new");
    assert_eq!(carried_routes(&records), ["/orders"]);
    assert_eq!(records[0]["kind"], "carried");
    assert_eq!(records[0]["fromBoot"], "old");
    assert_eq!(records[0]["at"], json!(["src/app/orders/page.rs:12"]));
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
    assert!(script.contains(r#"addEventListener("build""#));
    // Trusted Types is enforced on every page: nothing is written as markup.
    assert!(!script.contains("innerHTML"));
}

/// An event with no data never reaches a page's listener.
#[test]
fn every_signal_carries_data() {
    for signal in [Signal::Css, Signal::Reload, Signal::Build] {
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
        json!({"kind":"render","boot":"tests","level":"error","route":"/rendered","message":"broken"}),
    ]
    .map(|line| line.to_string())
    .join("\n");

    assert_eq!(
        carried_routes(&carry_over(&earlier, None, "new")),
        ["/waiting"]
    );
    assert_eq!(
        carried_routes(&carry_over(&served(&earlier), None, "new")),
        ["/broken-on-purpose", "/rendered"]
    );
}
