use super::*;
use std::net::TcpListener;

fn project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rahti-dev-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join(".rahti")).unwrap();
    fs::create_dir_all(root.join("src/app")).unwrap();
    root
}

fn info_json(address: &str) -> String {
    json!({
        "pid": 7,
        "url": "http://localhost:3000",
        "address": address,
        "boot": "boot-1",
        "token": "secret-token",
        "startedAtMs": 1,
    })
    .to_string()
}

/// A server that answers one request with `body`, and hands back what it read.
fn answer_once(body: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 1024];
        let read = stream.read(&mut request).unwrap();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        String::from_utf8_lossy(&request[..read]).into_owned()
    });
    (address, handle)
}

#[test]
fn a_live_server_is_asked_with_its_token() {
    let root = project("live");
    let (address, server) = answer_once(r#"{"boot":"boot-1","jobs":null}"#);
    fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();

    let info = read_info(&root).expect("the file");
    assert_eq!(info.boot, "boot-1");
    assert!(live_status(&info).is_some());
    let request = server.join().unwrap();
    assert!(
        request.ends_with("\r\n\r\n") && !request.replace("\r\n", "").contains('\n'),
        "every line of a request ends in CRLF: {request:?}"
    );
    assert!(request.contains("x-rahti-dev-token: secret-token"));
}

#[test]
fn another_boot_on_the_same_port_is_not_this_server() {
    let root = project("other-boot");
    let (address, server) = answer_once(r#"{"boot":"someone-else"}"#);
    fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();

    assert!(live_status(&read_info(&root).unwrap()).is_none());
    server.join().unwrap();
}

#[test]
fn a_file_from_a_crash_reads_as_not_running() {
    let root = project("crashed");
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);
    fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();

    let asked = std::time::Instant::now();
    let report = status(&root);
    assert!(
        asked.elapsed() < std::time::Duration::from_millis(1500),
        "a port nobody listens on costs every report {:?}",
        asked.elapsed()
    );
    assert_eq!(report["running"], false);
    assert!(
        report["next"]
            .as_str()
            .unwrap()
            .contains("cargo rahti restart")
    );
}

/// A process that aborted says so in its log and nowhere else, and the next
/// start overwrites that log.
#[test]
fn a_server_that_crashed_is_told_from_one_that_was_stopped() {
    let root = project("aborted");
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap().to_string();
    drop(free);
    let log = root.join(SERVER_LOG_PATH);
    fs::write(
        &log,
        "Ready\nthread 'main' panicked at src/x.rs:1:1:\n\nthread 'tokio-rt-worker' (7) has overflowed its stack\n",
    )
    .unwrap();
    // Stopped: nothing announces a server.
    assert_eq!(status(&root)["failures"][0]["code"], "not-running");

    fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();
    let report = status(&root);
    assert_eq!(report["failures"][0]["code"], "crashed", "{report}");
    assert_eq!(
        report["crash"],
        "thread 'tokio-rt-worker' (7) has overflowed its stack"
    );
    assert_eq!(report["failures"].as_array().unwrap().len(), 1);

    fs::write(&log, "Ready\nmemory allocation of 99 bytes failed\n").unwrap();
    assert_eq!(
        crash(&root).unwrap(),
        "memory allocation of 99 bytes failed"
    );
    // A panic a handler was caught in ends no process.
    fs::write(&log, "Ready\nthread 'main' panicked at src/x.rs:1:1:\n").unwrap();
    assert_eq!(crash(&root), None);
}

#[test]
fn no_status_output_carries_the_token() {
    let root = project("secret");
    let (address, server) = answer_once(r#"{"boot":"boot-1","jobs":null}"#);
    fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();

    let report = status(&root).to_string();
    server.join().unwrap();
    assert!(report.contains("boot-1"), "{report}");
    assert!(!report.contains("secret-token"), "{report}");
}

#[test]
fn edits_after_the_boot_are_reported_and_public_files_are_not() {
    let root = project("stale");
    fs::create_dir_all(root.join("public")).unwrap();
    fs::write(root.join("src/app/page.rs"), "").unwrap();
    fs::write(root.join("public/site.css"), "").unwrap();

    let changed = changed_since(&root, 0);
    assert_eq!(changed, vec!["src/app/page.rs".to_string()]);
    assert!(changed_since(&root, u64::MAX).is_empty());
}

/// The test suite is compiled into no server, so an edit to it leaves the
/// running one current. A `tests` directory under the application directory
/// is a route, and counts.
#[test]
fn an_edit_to_the_test_suite_does_not_make_the_server_stale() {
    let root = project("stale-tests");
    fs::create_dir_all(root.join("src/tests")).unwrap();
    fs::write(root.join("src/tests/mod.rs"), "").unwrap();
    fs::write(root.join("src/tests/browser.rs"), "").unwrap();
    fs::write(root.join("src/tests.rs"), "").unwrap();
    assert!(changed_since(&root, 0).is_empty());

    fs::create_dir_all(root.join("src/app/tests")).unwrap();
    fs::write(root.join("src/app/tests/page.rs"), "").unwrap();
    assert_eq!(changed_since(&root, 0), ["src/app/tests/page.rs"]);
}

/// A server is built from more than its own `src/`: the packages its start
/// recorded make it stale too, and one outside the project is named whole.
#[test]
fn an_edit_to_another_package_of_the_server_makes_it_stale() {
    let root = project("stale-packages");
    let beside = project("stale-beside");
    for (package, file) in [(&root.join("kit"), "src/lib.rs"), (&beside, "src/lib.rs")] {
        fs::create_dir_all(package.join("src/tests")).unwrap();
        fs::write(package.join(file), "").unwrap();
        fs::write(package.join("src/tests/mod.rs"), "").unwrap();
    }
    assert!(changed_since(&root, 0).is_empty(), "nothing recorded them");

    let packages = [root.join("kit"), beside.clone()];
    let record = json!({ "boot": "boot-1", "packages": packages });
    fs::write(root.join(COMPILED_PATH), record.to_string()).unwrap();
    let mut changed = changed_since(&root, 0);
    changed.sort();
    let outside = beside.join("src/lib.rs");
    let outside = outside.to_string_lossy().replace('\\', "/");
    let mut expected = [outside, "kit/src/lib.rs".to_string()];
    expected.sort();
    assert_eq!(changed, expected);
}

#[test]
fn the_browser_report_counts_this_boot_only() {
    let root = project("browser");
    let lines = [
        json!({"kind":"browser","boot":"old","level":"error","url":"http://x/old","message":"stale"}),
        json!({"kind":"browser","boot":"new","level":"load","url":"http://x/todo?a=1#b","receivedAtMs":5}),
        json!({"kind":"browser","boot":"new","level":"error","url":"http://x/todo","message":"broken"}),
        json!({"kind":"browser","boot":"new","level":"warn","url":"http://x/","message":"odd"}),
        json!({"kind":"server","boot":"new","level":"error","message":"not a browser"}),
    ];
    let log = lines.map(|line| line.to_string()).join("\n");
    fs::write(root.join(LOG_PATH), log).unwrap();

    let report = browser_report(&root, Some("new"));
    assert_eq!(report["errors"], 1);
    assert_eq!(report["warnings"], 1);
    let routes = report["routes"].as_array().unwrap();
    let todo = routes.iter().find(|r| r["route"] == "/todo").unwrap();
    assert_eq!(todo["loads"], 1);
    assert_eq!(todo["lastLoadAtMs"], 5);
    assert_eq!(todo["errors"], 1);
    assert_eq!(report["problems"][0]["message"], "broken");
    assert!(!report.to_string().contains("stale"));
}

/// A call through the simulated native bridge is evidence of what a page
/// asked for, not a failure.
#[test]
fn simulated_native_calls_are_listed_and_not_counted_as_errors() {
    let root = project("native");
    let lines = [
        json!({"kind":"browser","boot":"new","level":"load","url":"http://x/android","receivedAtMs":1}),
        json!({"kind":"browser","boot":"new","level":"native","url":"http://x/android?rahti-native=android","message":"invoke notify {\"title\":\"Ready\"}","receivedAtMs":2}),
        json!({"kind":"browser","boot":"old","level":"native","url":"http://x/android","message":"stale"}),
    ];
    let log = lines.map(|line| line.to_string()).join(
        "
",
    );
    fs::write(root.join(LOG_PATH), log).unwrap();

    let report = browser_report(&root, Some("new"));
    assert_eq!(report["errors"], 0);
    assert_eq!(report["problems"].as_array().unwrap().len(), 0);
    let native = report["native"].as_array().unwrap();
    assert_eq!(native.len(), 1);
    assert_eq!(native[0]["routes"], json!(["/android"]));
    assert_eq!(native[0]["message"], "invoke notify {\"title\":\"Ready\"}");
}

#[test]
fn an_empty_project_reports_no_routes_rather_than_failing() {
    let root = project("empty");
    let report = browser_report(&root, None);
    assert_eq!(report["errors"], 0);
    assert_eq!(report["routes"].as_array().unwrap().len(), 0);
}

/// A page that loaded hidden and has had no animation frame was never
/// painted: the route is listed with a note, and the note fails nothing.
#[test]
fn a_page_loaded_hidden_is_noted_until_a_frame_runs() {
    let root = project("hidden");
    let load = |url: &str, visibility: &str| json!({"kind":"browser","boot":"b","level":"load","url":url,"visibility":visibility});
    let frame = |url: &str| json!({"kind":"browser","boot":"b","level":"frame","url":url});
    let lines = [
        load("http://x/hidden", "hidden"),
        load("http://x/shown", "visible"),
        frame("http://x/shown"),
        load("http://x/shown-later", "hidden"),
        frame("http://x/shown-later"),
        load("http://x/occluded", "visible"),
        // A second load asks again: the first load's frame does not cover it.
        load("http://x/reloaded", "visible"),
        frame("http://x/reloaded"),
        load("http://x/reloaded", "hidden"),
        // Left soon, before its first frame: the leaving is the cause.
        load("http://x/left", "visible"),
        json!({"kind":"browser","boot":"b","level":"left","url":"http://x/left","afterMs":120}),
        // Left long after its load with no frame: it was not being painted.
        load("http://x/sat", "visible"),
        json!({"kind":"browser","boot":"b","level":"left","url":"http://x/sat","afterMs":25000}),
        // Left, then loaded again and painted: answered.
        load("http://x/back", "visible"),
        json!({"kind":"browser","boot":"b","level":"left","url":"http://x/back","afterMs":40}),
        load("http://x/back", "visible"),
        frame("http://x/back"),
        // A load that did not say is not judged.
        json!({"kind":"browser","boot":"b","level":"load","url":"http://x/unknown"}),
    ];
    fs::write(
        root.join(LOG_PATH),
        lines.map(|line| line.to_string()).join("\n"),
    )
    .unwrap();

    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 0);
    assert_eq!(report["problems"].as_array().unwrap().len(), 0);
    let route = |path: &str| {
        report["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|route| route["route"] == path)
            .unwrap()
            .clone()
    };
    assert_eq!(route("/hidden")["visibility"], "hidden");
    assert_eq!(route("/hidden")["animationFrame"], false);
    assert_eq!(route("/shown")["animationFrame"], true);
    assert_eq!(route("/unknown")["visibility"], Value::Null);
    assert_eq!(route("/unknown")["animationFrame"], Value::Null);

    // One note per cause, each naming its routes: `no-frame` is the fact,
    // and what the page said about itself is the cause.
    let notes = report["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert_eq!(notes[1]["cause"], "left");
    assert_eq!(notes[1]["routes"], json!(["/left"]));
    assert!(
        notes[1]["next"].as_str().unwrap().contains("stay on it"),
        "{}",
        notes[1]["next"]
    );
    let notes = [notes[0].clone(), notes[2].clone()];
    assert_eq!(notes[0]["code"], "no-frame");
    assert_eq!(notes[0]["cause"], "hidden");
    assert_eq!(notes[0]["routes"], json!(["/hidden", "/reloaded"]));
    assert_eq!(
        notes[0]["next"],
        "run `cargo rahti status --visit` to load them where they are painted, or show the \
         page, reload it, and test again"
    );
    assert_eq!(notes[1]["code"], "no-frame");
    assert_eq!(notes[1]["cause"], "visible");
    assert_eq!(notes[1]["routes"], json!(["/occluded", "/sat"]));
    let message = notes[1]["message"].as_str().unwrap();
    assert!(
        message.contains("said it was visible, which a tab behind another tab says too"),
        "{message}"
    );
    assert!(
        notes[1]["next"]
            .as_str()
            .unwrap()
            .contains("bring the page's own tab to the front"),
    );
}

/// A server that answers every request with `body` until the test ends.
fn answer_always(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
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

/// The exit-code contract of `cargo rahti status`: `ok` exactly when
/// `failures` is empty, and a note is never a failure.
#[test]
fn a_clean_server_is_ok_whatever_its_notes_say() {
    let root = project("verdict-clean");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();
    // The boot is far in the future, so nothing reads as changed since.
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    // A build output far past the limit, and a page that loaded hidden.
    fs::write(
        root.join(crate::build_output::REPORT_PATH),
        json!({
            "status": "measured",
            "bytes": 400_u64 * 1024 * 1024 * 1024,
            "keepDays": 3,
            "directories": [{ "path": "target" }],
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join(LOG_PATH),
        json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/a","visibility":"hidden"})
            .to_string(),
    )
    .unwrap();

    let report = status(&root);
    assert_eq!(report["running"], true, "{report}");
    assert_eq!(report["stale"], false, "{report}");
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["failures"].as_array().unwrap().len(), 0);
    let codes: Vec<&str> = report["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|note| note["code"].as_str())
        .collect();
    assert_eq!(codes, ["build-output", "no-frame"]);
}

/// A 5xx given with `Error::public` is a note, once per message; any other
/// backend error beside it still fails.
#[test]
fn a_deliberate_answer_is_a_note_and_a_failure_beside_it_fails() {
    let root = project("verdict-deliberate");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    let answer = json!({"kind":"server","boot":"boot-1","level":"error","deliberate":true,
        "message":"rahti: 503 Service Unavailable — the board is busy"});
    let mut log = format!("{answer}\n{answer}\n");
    fs::write(root.join(LOG_PATH), &log).unwrap();

    let report = status(&root);
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["serverErrors"], json!([]));
    let note = &report["serverNotes"][0];
    assert_eq!(note["code"], "public-error");
    let message = note["message"].as_str().unwrap();
    assert!(
        message.ends_with("503 Service Unavailable — the board is busy ×2"),
        "{message}"
    );
    assert!(
        report["notes"].as_array().unwrap().contains(note),
        "{report}"
    );

    // Another boot's answer is not this one's.
    log = log.replace("boot-1", "boot-0");
    log += &json!({"kind":"server","boot":"boot-1","level":"error","message":"rahti: 500"})
        .to_string();
    fs::write(root.join(LOG_PATH), &log).unwrap();
    let report = status(&root);
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(report["failures"][0]["code"], "server");
    assert_eq!(report["serverNotes"], json!([]));
}

/// The note says where the value left the server; it fails nothing.
#[test]
fn an_integer_a_browser_rounds_is_a_note_with_its_type_and_field() {
    let root = project("rounded-integer");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    let place = |boot: &str, sent: &str, rust_type: &str, field: &str| {
        json!({"kind":"rounded-integer","boot":boot,"sent":sent,"rustType":rust_type,
            "field":field,"number":"9007199254740993"})
        .to_string()
            + "\n"
    };
    fs::write(
        root.join(LOG_PATH),
        place("boot-0", "an rpc answers", "u64", "")
            + &place(
                "boot-1",
                "an rpc answers",
                "alloc::vec::Vec<shop::orders::Order>",
                "[].id",
            )
            + &place("boot-1", "a script reads", "i64", ""),
    )
    .unwrap();

    let report = status(&root);
    assert_eq!(report["ok"], true, "{report}");
    let note = &report["serverNotes"][0];
    assert_eq!(note["code"], "rounded-integer");
    assert_eq!(note["places"].as_array().unwrap().len(), 2, "{note}");
    let message = note["message"].as_str().unwrap();
    assert!(
        message.contains("an rpc answers `[].id` of `Vec<Order>`, 9007199254740993"),
        "{message}"
    );
    assert!(message.contains("; a script reads `i64`, "), "{message}");
    assert_eq!(
        note["places"][0]["rustType"],
        "alloc::vec::Vec<shop::orders::Order>"
    );
}

#[test]
fn a_page_production_would_refuse_is_a_note() {
    let root = project("over-budget");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    let page = |boot: &str, url: &str| {
        json!({"kind":"over-budget","boot":boot,"url":url,"budget":200}).to_string() + "\n"
    };
    fs::write(
        root.join(LOG_PATH),
        page("boot-0", "/old") + &page("boot-1", "/tally"),
    )
    .unwrap();

    let report = status(&root);
    assert_eq!(report["ok"], true, "{report}");
    let note = &report["serverNotes"][0];
    assert_eq!(note["code"], "over-budget");
    assert_eq!(note["routes"], json!(["/tally"]));
    let message = note["message"].as_str().unwrap();
    assert!(
        message.contains("more than 200 times in a minute"),
        "{message}"
    );
}

#[test]
fn streams_that_take_every_connection_are_a_note() {
    let root = project("open-streams");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    let page = |url: &str, held: u32| {
        json!({"kind":"open-streams","boot":"boot-1","url":url,"held":held}).to_string() + "\n"
    };
    fs::write(root.join(LOG_PATH), page("/watch", 4) + &page("/chat", 1)).unwrap();

    let report = status(&root);
    assert_eq!(report["ok"], true, "{report}");
    let note = &report["serverNotes"][0];
    assert_eq!(note["code"], "open-streams");
    assert_eq!(note["routes"], json!(["/watch", "/chat"]));
    let message = note["message"].as_str().unwrap();
    assert!(
        message.ends_with("/watch holds 4; /chat holds 1"),
        "{message}"
    );
}

#[test]
fn no_server_is_a_failure() {
    let root = project("verdict-stopped");
    let report = status(&root);
    assert_eq!(report["ok"], false);
    assert_eq!(report["failures"][0]["code"], "not-running");
}

#[test]
fn each_failure_is_named_and_makes_the_report_not_ok() {
    let clean = || {
        json!({
            "running": true,
            "stale": false,
            "scripts": { "status": "passed" },
            "browser": { "errors": 0 },
            "jobs": { "storeError": null },
        })
    };
    let codes = |mut report: Value| {
        judge(&mut report);
        let codes: Vec<String> = report["failures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|failure| failure["code"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(report["ok"], codes.is_empty());
        codes
    };
    assert!(codes(clean()).is_empty());

    let mut stale = clean();
    stale["stale"] = json!(true);
    assert_eq!(codes(stale), ["stale"]);

    let mut scripts = clean();
    scripts["scripts"] = json!({ "status": "failed", "errorCount": 2 });
    assert_eq!(codes(scripts), ["scripts"]);

    let mut browser = clean();
    browser["browser"]["errors"] = json!(1);
    assert_eq!(codes(browser), ["browser"]);

    let mut unresolved = clean();
    unresolved["browser"]["unresolved"] = json!([{ "route": "/todo", "problems": [] }]);
    assert_eq!(codes(unresolved), ["unresolved"]);

    let mut jobs = clean();
    jobs["jobs"]["storeError"] = json!("no such table: jobs");
    assert_eq!(codes(jobs), ["jobs"]);

    // A warning, a script check that did not run, and a server with no job
    // queue are not failures.
    let mut quiet = clean();
    quiet["browser"]["warnings"] = json!(4);
    quiet["browser"]["unresolved"] = json!([]);
    quiet["browser"]["coverage"] = json!({ "pages": 3, "loaded": 0, "untested": ["/a"] });
    quiet["scripts"] = json!({ "status": "skipped" });
    quiet["jobs"] = Value::Null;
    assert!(codes(quiet).is_empty());
}

fn write_log(root: &Path, lines: &[Value]) {
    let log: Vec<String> = lines.iter().map(Value::to_string).collect();
    fs::write(root.join(LOG_PATH), log.join("\n")).unwrap();
}

/// The errors are listed first and whole, however many warnings there are:
/// what the list holds and what it leaves out add up to the count.
#[test]
fn every_counted_error_is_listed_ahead_of_the_warnings() {
    let root = project("errors-first");
    let mut lines = Vec::new();
    // Distinct words: messages that differ only by a number are one problem.
    let word = |index: u8| char::from(b'a' + index).to_string().repeat(3);
    for index in 0..5 {
        lines.push(json!({"kind":"browser","boot":"b","level":"error","url":"http://x/a","message":format!("error {}", word(index))}));
    }
    for index in 0..30 {
        lines.push(json!({"kind":"browser","boot":"b","level":"warn","url":"http://x/a","message":format!("warning {}", word(index % 26).repeat(1 + usize::from(index / 26)))}));
    }
    write_log(&root, &lines);

    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 5);
    assert_eq!(report["warnings"], 30);
    let problems = report["problems"].as_array().unwrap();
    let listed = |warning: bool| -> u64 {
        problems
            .iter()
            .filter(|problem| (problem["level"] == "warn") == warning)
            .map(|problem| problem["count"].as_u64().unwrap())
            .sum()
    };
    assert!(
        problems[..5]
            .iter()
            .all(|problem| problem["level"] == "error"),
        "{problems:?}"
    );
    assert_eq!(
        listed(false) + report["omitted"]["errors"].as_u64().unwrap(),
        5
    );
    assert_eq!(report["omitted"]["errors"], 0);
    assert_eq!(listed(true), 20);
    assert_eq!(report["omitted"]["warnings"], 10);
    // The warnings kept are the most recent ones.
    assert_eq!(problems.last().unwrap()["message"], "warning dddddd");
}

/// A message that quotes a value is one problem however the value changes,
/// said in its latest words; a different place keeps it apart.
#[test]
fn reports_that_differ_only_by_a_number_are_one_problem() {
    let root = project("shapes");
    let probe = |value: u8, at: &str| {
        json!({"kind":"browser","boot":"b","level":"error","url":"http://x/lab",
               "message": format!("probe {value} failed after {value}0ms"), "at": [at]})
    };
    write_log(
        &root,
        &[
            probe(0, "src/app/lab/page.rs:9"),
            probe(1, "src/app/lab/page.rs:9"),
            probe(12, "src/app/lab/page.rs:9"),
            probe(3, "src/app/lab/page.rs:40"),
        ],
    );
    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 4);
    let problems = report["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert_eq!(problems[0]["count"], 3);
    assert_eq!(problems[0]["message"], "probe 12 failed after 120ms");
    assert_eq!(problems[1]["count"], 1);
}

/// One failure in two instances of a block is one problem, and it names
/// every instance that reported it, not only the latest.
#[test]
fn one_failure_in_several_instances_names_each() {
    let root = project("instances");
    let warn = |component: &str| {
        json!({"kind":"browser","boot":"b","level":"warn","url":"http://x/lab",
               "message": format!("[PP-WARN] duplicate key in {component}"),
               "component": component, "blockAt": "src/app/lab/page.rs:61"})
    };
    write_log(
        &root,
        &[warn("page_1_1"), warn("page_1_2"), warn("page_1_1")],
    );
    let problems = browser_report(&root, Some("b"))["problems"].clone();
    assert_eq!(problems.as_array().unwrap().len(), 1, "{problems:?}");
    assert_eq!(problems[0]["count"], 3);
    assert_eq!(problems[0]["components"], json!(["page_1_1", "page_1_2"]));
}

/// What the server says about a place it could not pin down reaches the
/// report: several files wrote the code, and a script line names its caller.
#[test]
fn an_ambiguous_place_and_a_caller_reach_the_report() {
    let root = project("ambiguous");
    write_log(
        &root,
        &[json!({
            "kind":"browser","boot":"b","level":"error","url":"http://x/lab","message":"x",
            "at": ["src/app/a/page.rs:1", "src/app/b/page.rs:2"],
            "atAmbiguous": true, "atOthers": 4, "calledFrom": ["src/app/a/page.rs:7"],
        })],
    );
    let problem = &browser_report(&root, Some("b"))["problems"][0];
    assert_eq!(problem["atAmbiguous"], true);
    assert_eq!(problem["atOthers"], 4);
    assert_eq!(problem["calledFrom"], json!(["src/app/a/page.rs:7"]));
}

/// One entry per distinct error, with how often and where it happened, its
/// message without the stack, and the frames that are the application's.
#[test]
fn a_repeated_error_is_listed_once_with_its_count_and_routes() {
    let root = project("grouped");
    let failed = |port: u16, route: &str| {
        json!({
            "kind": "browser", "boot": "b", "level": "error",
            "url": format!("http://localhost:{port}{route}"),
            "receivedAtMs": u64::from(port),
            "message": format!("[PP-ERROR] Template Expression Failed: \"team.name\" TypeError: Cannot read properties of undefined (reading 'name')\nTypeError: Cannot read properties of undefined (reading 'name')\n    at team.name (http://localhost:{port}/_rahti/client.js:373:6)\n    at Array.t (http://localhost:{port}/js/pp-reactive-v2.min.js:2:28653)\n    at e.renderParts (http://localhost:{port}/js/pp-reactive-v2.min.js:5:27737)"),
            "stack": format!("Error: console.error\n    at console.<computed> [as error] (http://localhost:{port}/__rahti/dev.js:93:21)\n    at Array.t (http://localhost:{port}/js/pp-reactive-v2.min.js:2:28692)"),
            "at": ["src/app/teams/page.rs:42"],
            "expression": "team.name",
            "file": "src/app/teams/page.rs",
        })
    };
    let mut lines: Vec<Value> = (0..9).map(|_| failed(3000, "/teams")).collect();
    lines.push(failed(3001, "/teams/7"));
    lines.push(json!({"kind":"browser","boot":"b","level":"uncaught","url":"http://x/teams","message":"other"}));
    write_log(&root, &lines);

    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 11);
    let problems = report["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 2, "{problems:?}");
    let first = &problems[0];
    assert_eq!(first["count"], 10);
    assert_eq!(first["routes"], json!(["/teams", "/teams/7"]));
    assert_eq!(
        first["message"],
        "[PP-ERROR] Template Expression Failed: \"team.name\" TypeError: Cannot read properties of undefined (reading 'name')"
    );
    assert_eq!(first["at"], json!(["src/app/teams/page.rs:42"]));
    assert_eq!(first["expression"], "team.name");
    assert_eq!(
        first["frames"],
        json!(["at team.name (/_rahti/client.js:373:6)"])
    );
    assert_eq!(first["lastAtMs"], 3001);
    assert_eq!(problems[1]["count"], 1);
}

fn manifest(root: &Path, pages: &[&str]) {
    let mut routes: Vec<Value> = pages
        .iter()
        .map(|url| json!({ "url": url, "kind": "page" }))
        .collect();
    routes.push(json!({ "url": "/api/ping", "kind": "route" }));
    fs::write(
        root.join(".rahti/manifest.json"),
        json!({ "routes": routes }).to_string(),
    )
    .unwrap();
}

/// The report says what it covers: every page of the manifest no load
/// reached under this boot, a dynamic route by any of its URLs.
#[test]
fn the_pages_nothing_loaded_are_listed_as_untested() {
    let root = project("coverage");
    manifest(&root, &["/", "/todo", "/customers/{id}", "/docs/{*slug}"]);
    write_log(
        &root,
        &[
            json!({"kind":"browser","boot":"b","level":"load","url":"http://x/customers/7"}),
            json!({"kind":"browser","boot":"old","level":"load","url":"http://x/todo"}),
            // An error with no load proves no route loaded.
            json!({"kind":"browser","boot":"b","level":"warn","url":"http://x/","message":"odd"}),
        ],
    );

    let report = browser_report(&root, Some("b"));
    assert_eq!(
        report["coverage"],
        json!({ "pages": 4, "loaded": 1, "redirected": [], "answeredEarly": [], "untested": ["/", "/todo", "/docs/{*slug}"] })
    );
    let note = &report["notes"][0];
    assert_eq!(note["code"], "untested");
    assert_eq!(note["routes"], json!(["/", "/todo", "/docs/{*slug}"]));
    assert!(
        note["message"]
            .as_str()
            .unwrap()
            .starts_with("3 of 4 page route(s) were not loaded under this boot"),
        "{note}"
    );

    // With every page loaded there is nothing to say, and without a
    // manifest nothing is known.
    manifest(&root, &["/customers/{id}"]);
    let whole = browser_report(&root, Some("b"));
    assert_eq!(whole["coverage"]["untested"], json!([]));
    assert!(whole["notes"].as_array().unwrap().is_empty());
    fs::remove_file(root.join(".rahti/manifest.json")).unwrap();
    assert_eq!(browser_report(&root, Some("b"))["coverage"], Value::Null);
}

/// A path is the page the router serves it with: `/editor` loaded proves
/// the page `/editor`, not `/{locale}`, which it also fits. A path that is
/// no page now and reported nothing, a route since deleted, is not listed.
#[test]
fn a_load_covers_the_page_that_serves_it() {
    let root = project("best-page");
    manifest(&root, &["/{locale}", "/editor", "/{locale}/docs/{*path}"]);
    write_log(
        &root,
        &[
            json!({"kind":"browser","boot":"b","level":"load","url":"http://x/editor"}),
            json!({"kind":"browser","boot":"b","level":"load","url":"http://x/en/docs/intro"}),
            json!({"kind":"browser","boot":"b","level":"load","url":"http://x/scratch/deleted/page"}),
        ],
    );
    let report = browser_report(&root, Some("b"));
    assert_eq!(report["coverage"]["untested"], json!(["/{locale}"]));
    let listed: Vec<&str> = report["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|route| route["route"].as_str())
        .collect();
    assert_eq!(listed, ["/editor", "/en/docs/intro"]);
}

/// A page the server only ever answered with a redirect is not `untested`:
/// no browser can load it. It is `redirected`, with where it went, until a
/// load reaches it.
#[test]
fn a_page_that_only_redirects_is_redirected_and_not_untested() {
    let root = project("redirected");
    manifest(&root, &["/", "/signin", "/board/{id}", "/about"]);
    write_log(
        &root,
        &[
            json!({"kind":"redirect","boot":"b","url":"/","to":"/en"}),
            json!({"kind":"redirect","boot":"b","url":"/board/7","to":"/signin"}),
            json!({"kind":"redirect","boot":"old","url":"/about","to":"/"}),
            json!({"kind":"redirect","boot":"b","url":"/signin","to":"/board"}),
            json!({"kind":"browser","boot":"b","level":"load","url":"http://x/signin"}),
        ],
    );
    let report = browser_report(&root, Some("b"));
    assert_eq!(
        report["coverage"],
        json!({
            "pages": 4,
            "loaded": 1,
            "redirected": [
                { "route": "/", "to": "/en" },
                { "route": "/board/{id}", "to": "/signin" },
            ],
            "answeredEarly": [],
            "untested": ["/about"],
        })
    );
    let notes = report["notes"].as_array().unwrap();
    assert_eq!(notes[0]["code"], "untested");
    assert_eq!(notes[0]["routes"], json!(["/about"]));
    assert_eq!(notes[1]["code"], "redirected");
    assert_eq!(notes[1]["routes"], json!(["/", "/board/{id}"]));
    assert!(
        notes[1]["message"]
            .as_str()
            .unwrap()
            .ends_with("never loaded: / → /en, /board/{id} → /signin"),
        "{}",
        notes[1]
    );
    // A redirect is a note: it fails nothing.
    let mut verdict = json!({ "running": true, "browser": report });
    judge(&mut verdict);
    assert_eq!(verdict["ok"], true);
}

/// A page whose URL middleware answered was never sent, so it is neither
/// `untested` nor loaded, until a load reaches it. An API's URL is no page's,
/// though a page that takes the rest of a path fits it.
#[test]
fn a_page_middleware_answered_is_told_apart() {
    let root = project("answered");
    let routes = json!({ "routes": [
        { "url": "/", "kind": "page" },
        { "url": "/replay/{*moves}", "kind": "page" },
        { "url": "/docs/{*rest}", "kind": "page" },
        { "url": "/docs/feed", "kind": "api" },
    ] });
    fs::write(root.join(".rahti/manifest.json"), routes.to_string()).unwrap();
    let answered = |url: &str| json!({"kind":"answered","boot":"b","url":url,"status":200});
    write_log(
        &root,
        &[
            answered("/"),
            answered("/replay/1/2"),
            answered("/docs/feed"),
        ],
    );
    let report = browser_report(&root, Some("b"));
    assert_eq!(report["coverage"]["loaded"], 0);
    assert_eq!(report["coverage"]["untested"], json!(["/docs/{*rest}"]));
    let notes = report["notes"].as_array().unwrap();
    assert_eq!(notes[1]["code"], "answered-early");
    assert_eq!(notes[1]["routes"], json!(["/", "/replay/{*moves}"]));
    assert!(
        notes[1]["message"]
            .as_str()
            .unwrap()
            .ends_with("never loaded: / (HTTP 200), /replay/1/2 (HTTP 200)"),
        "{}",
        notes[1]
    );
    write_log(
        &root,
        &[
            answered("/"),
            json!({"kind":"browser","boot":"b","level":"load","url":"http://x/"}),
        ],
    );
    let coverage = &browser_report(&root, Some("b"))["coverage"];
    assert_eq!(coverage["loaded"], 1);
    assert_eq!(coverage["answeredEarly"], json!([]));
}

/// An error the server carried across a restart is unresolved until its
/// route loads under this boot, and then the route answers for itself.
#[test]
fn a_carried_error_is_unresolved_until_its_route_loads() {
    let root = project("carried");
    let carried = json!({
        "kind": "carried", "boot": "b", "fromBoot": "a", "route": "/todo", "level": "error",
        "message": "broken\n    at x (http://x/_rahti/client.js:1:1)",
        "at": ["src/app/todo/page.rs:3"],
        "calledFrom": ["src/app/todo/page.rs:9"],
    });
    write_log(&root, std::slice::from_ref(&carried));

    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 0);
    assert_eq!(
        report["unresolved"],
        json!([{
            "route": "/todo",
            "problems": [{
                "level": "error",
                "message": "broken",
                "count": 1,
                "at": ["src/app/todo/page.rs:3"],
                "atAmbiguous": null,
                "expression": null,
                "calledFrom": ["src/app/todo/page.rs:9"],
                "fromBoot": "a",
            }],
        }])
    );

    // The same error carried several times is one line with a count, and a
    // value its message quotes does not make it another.
    let again = |message: &str| {
        let mut record = carried.clone();
        record["message"] = json!(message);
        record
    };
    write_log(
        &root,
        &[
            carried.clone(),
            carried.clone(),
            again("broken"),
            again("other 1"),
            again("other 2"),
        ],
    );
    let problems = browser_report(&root, Some("b"))["unresolved"][0]["problems"].clone();
    assert_eq!(problems.as_array().unwrap().len(), 2, "{problems}");
    assert_eq!(problems[0]["count"], 3);
    assert_eq!(problems[1]["count"], 2);

    write_log(
        &root,
        &[
            carried,
            json!({"kind":"browser","boot":"b","level":"load","url":"http://x/todo"}),
        ],
    );
    let report = browser_report(&root, Some("b"));
    assert_eq!(report["unresolved"], json!([]));
    assert_eq!(report["errors"], 0);
}

/// An error a page reported is one of that route's, with the `file.rs:line`
/// it names, even when no load of the page was recorded: the status fails
/// on it, and the same error twice is one problem counted twice.
#[test]
fn a_reported_error_is_the_routes_without_a_load() {
    let root = project("rendered");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    let found = json!({
        "kind": "browser", "boot": "boot-1", "level": "error", "url": "/orders",
        "receivedAtMs": 7, "at": ["src/app/orders/page.rs:12"], "expression": "tick",
        "message": "rahti[RAHTI_UNKNOWN_NAME]: `tick`, read at src/app/orders/page.rs:12",
    });
    write_log(&root, &[found.clone(), found]);

    let report = status(&root);
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(report["failures"][0]["code"], "browser");
    let browser = &report["browser"];
    assert_eq!(browser["errors"], 2);
    assert_eq!(browser["routes"][0]["route"], "/orders");
    assert_eq!(browser["routes"][0]["loads"], 0);
    let problems = browser["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0]["count"], 2);
    assert_eq!(problems[0]["routes"], json!(["/orders"]));
    assert_eq!(problems[0]["at"], json!(["src/app/orders/page.rs:12"]));
    assert_eq!(problems[0]["expression"], "tick");
    assert!(
        problems[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("rahti[RAHTI_UNKNOWN_NAME]: `tick`, read at src/app/orders/page.rs:12"),
        "{problems:?}"
    );
}

/// The exit-code contract of the two conditions above: a carried error no
/// load has answered fails, and pages nothing loaded are a note.
#[test]
fn an_unresolved_route_fails_and_untested_pages_do_not() {
    let root = project("verdict-unresolved");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    manifest(&root, &["/", "/todo"]);

    let report = status(&root);
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["notes"][0]["code"], "untested");

    write_log(
        &root,
        &[
            json!({"kind":"carried","boot":"boot-1","fromBoot":"a","route":"/todo","level":"error","message":"broken"}),
        ],
    );
    let report = status(&root);
    assert_eq!(report["ok"], false, "{report}");
    assert_eq!(report["failures"][0]["code"], "unresolved");
    assert_eq!(
        report["failures"][0]["message"],
        "1 route(s) reported an error before the last restart and have not been loaded since: /todo"
    );
    assert!(
        report["next"]
            .as_str()
            .unwrap()
            .contains("Load each such route")
    );

    write_log(
        &root,
        &[
            json!({"kind":"carried","boot":"boot-1","fromBoot":"a","route":"/todo","level":"error","message":"broken"}),
            json!({"kind":"browser","boot":"boot-1","level":"load","url":"http://x/todo"}),
        ],
    );
    assert_eq!(status(&root)["ok"], true);
}

/// A build report is one request: the token, a length, and the state with
/// the compiler's output as JSON.
#[test]
fn a_build_report_is_sent_with_the_token_and_its_output() {
    let root = project("build-report");
    let (address, server) = answer_once("");
    fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();
    let info = read_info(&root).unwrap();

    let output = "error[E0425]: cannot find value `x`\n --> src/app/page.rs:4:9";
    assert_eq!(report_build(&info, BuildState::Failed, output), Ok(200));
    let request = server.join().unwrap();
    assert!(
        request.starts_with("POST /__rahti/dev/build HTTP/1.1\r\n"),
        "{request}"
    );
    assert!(request.contains("x-rahti-dev-token: secret-token"));
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    assert!(
        head.contains(&format!("Content-Length: {}", body.len())),
        "{head}"
    );
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body, json!({ "state": "failed", "message": output }));
}

#[test]
fn each_build_state_has_the_word_the_server_reads() {
    for (state, word) in [
        (BuildState::Building, "building"),
        (BuildState::Finished, "ok"),
    ] {
        let root = project(&format!("build-state-{word}"));
        let (address, server) = answer_once("");
        fs::write(root.join(INFO_PATH), info_json(&address)).unwrap();
        report_build(&read_info(&root).unwrap(), state, "").unwrap();
        let request = server.join().unwrap();
        assert!(
            request.contains(&format!(r#""state":"{word}""#)),
            "{request}"
        );
    }
}

/// A file the server took a template patch for is current exactly while it
/// reads as the patch was made from and that edit has compiled.
#[test]
fn a_patched_file_is_current_until_it_is_edited_again() {
    let root = project("patched");
    fs::write(root.join("src/app/page.rs"), "fn page() {}").unwrap();
    fs::write(root.join("src/app/other.rs"), "fn other() {}").unwrap();
    let changed = || {
        vec![
            "src/app/page.rs".to_string(),
            "src/app/other.rs".to_string(),
        ]
    };
    let mark = crate::hot::source_mark("fn page() {}");
    let live = |build: Value| json!({ "build": build, "patched": { "src/app/page.rs": mark } });

    let (stale, patched) = unpatched(&root, changed(), &live(Value::Null));
    assert_eq!(stale, ["src/app/other.rs"]);
    assert_eq!(patched, ["src/app/page.rs"]);

    // An edit that does not compile, or is still being compiled, is not
    // source the server can be said to run.
    for build in ["failed", "checking", "building"] {
        let (stale, patched) = unpatched(&root, changed(), &live(json!(build)));
        assert_eq!(stale.len(), 2, "{build}");
        assert!(patched.is_empty(), "{build}");
    }

    fs::write(root.join("src/app/page.rs"), "fn page() { }").unwrap();
    let (stale, patched) = unpatched(&root, changed(), &live(Value::Null));
    assert_eq!(stale.len(), 2);
    assert!(patched.is_empty());

    // A server that reports no patches is as it always was.
    let (stale, _) = unpatched(&root, changed(), &json!({ "boot": "boot-1" }));
    assert_eq!(stale.len(), 2);

    // A file edited and put back as it was built is neither stale nor
    // patched: the server renders it as it reads.
    let restored = crate::hot::source_mark("fn page() { }");
    let (stale, patched) = unpatched(
        &root,
        changed(),
        &json!({ "build": null, "patched": {}, "restored": { "src/app/page.rs": restored } }),
    );
    assert_eq!(stale, ["src/app/other.rs"]);
    assert!(patched.is_empty());
}

/// Status exits `0` for patched source and not for source nothing runs.
#[test]
fn patched_files_do_not_fail_the_verdict() {
    let mut current = json!({ "running": true, "stale": false, "changedFiles": [],
        "patchedFiles": ["src/app/page.rs"] });
    judge(&mut current);
    assert_eq!(current["ok"], true);
    let mut stale = json!({ "running": true, "stale": true,
        "changedFiles": ["src/app/page.rs"], "patchedFiles": [] });
    judge(&mut stale);
    assert_eq!(stale["failures"][0]["code"], "stale");
}

/// Source that does not compile fails the verdict as itself, ahead of the
/// stale source that comes with it.
#[test]
fn a_failed_build_fails_the_verdict_with_its_own_code() {
    let build = failed_build(&json!({ "build": "failed", "buildOutput": "error: x" }));
    assert_eq!(build["output"], "error: x");
    assert!(failed_build(&json!({ "build": "checking" })).is_null());
    assert!(failed_build(&json!({ "boot": "boot-1" })).is_null());

    let mut report = json!({ "running": true, "stale": true, "build": build });
    judge(&mut report);
    assert_eq!(report["ok"], false);
    assert_eq!(report["failures"][0]["code"], "build");
    assert_eq!(report["failures"].as_array().unwrap().len(), 1);
}

fn log(root: &Path, lines: &[Value]) {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    fs::write(root.join(LOG_PATH), text).unwrap();
}

/// A template patch changes what the server renders, so the evidence starts
/// again at it: a load made before proves nothing, and an error reported
/// before stays owed until its route loads again.
#[test]
fn a_patch_is_where_the_browser_evidence_starts_again() {
    let root = project("patch-evidence");
    let entry = |level: &str, url: &str, at: u64| {
        json!({ "kind": "browser", "boot": "boot-1", "level": level, "url": url,
                "receivedAtMs": at, "message": "boom" })
    };
    let patch = json!({ "kind": "patch", "boot": "boot-1", "receivedAtMs": 50,
                        "file": "src/app/page.rs" });
    log(
        &root,
        &[
            entry("load", "http://localhost:3000/todo", 10),
            entry("load", "http://localhost:3000/cart", 11),
            entry("error", "http://localhost:3000/cart", 12),
            patch.clone(),
            entry("load", "http://localhost:3000/todo", 60),
        ],
    );
    let report = browser_report(&root, Some("boot-1"));
    let routes: Vec<&str> = report["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|route| route["route"].as_str().unwrap())
        .collect();
    assert_eq!(routes, ["/todo"]);
    assert_eq!(report["routes"][0]["loads"], 1);
    assert_eq!(report["errors"], 0);
    assert_eq!(report["unresolved"][0]["route"], "/cart");
    assert_eq!(report["unresolved"][0]["problems"][0]["message"], "boom");

    // The route loads again with no error: nothing is owed.
    log(
        &root,
        &[
            entry("load", "http://localhost:3000/cart", 11),
            entry("error", "http://localhost:3000/cart", 12),
            patch.clone(),
            entry("load", "http://localhost:3000/cart", 60),
        ],
    );
    let report = browser_report(&root, Some("boot-1"));
    assert!(report["unresolved"].as_array().unwrap().is_empty());
    assert_eq!(report["errors"], 0);

    // A patch another server took says nothing about this one.
    let mut other = patch;
    other["boot"] = json!("boot-0");
    log(
        &root,
        &[entry("load", "http://localhost:3000/todo", 10), other],
    );
    let report = browser_report(&root, Some("boot-1"));
    assert_eq!(report["routes"].as_array().unwrap().len(), 1);
}

/// A patch that names the routes its file renders on starts the evidence
/// again for those routes only.
#[test]
fn a_patch_that_names_its_routes_leaves_the_others_proved() {
    let root = project("patch-routes");
    let entry = |level: &str, path: &str, at: u64| {
        json!({ "kind": "browser", "boot": "boot-1", "level": level,
                "url": format!("http://localhost:3000{path}"),
                "receivedAtMs": at, "message": "boom" })
    };
    log(
        &root,
        &[
            entry("load", "/todo", 10),
            entry("load", "/cart", 11),
            entry("error", "/cart", 12),
            entry("load", "/about", 13),
            entry("error", "/about", 14),
            json!({ "kind": "patch", "boot": "boot-1", "receivedAtMs": 50,
                    "file": "src/app/cart/page.rs", "routes": ["/cart", "/never-loaded"] }),
        ],
    );
    let report = browser_report(&root, Some("boot-1"));
    let routes: Vec<&str> = report["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|route| route["route"].as_str().unwrap())
        .collect();
    assert_eq!(routes, ["/about", "/todo"]);
    // The error both routes reported is still a problem of the one the
    // patch did not reach, and owed by the one it did.
    assert_eq!(report["errors"], 1);
    assert_eq!(report["problems"][0]["routes"], json!(["/about"]));
    assert_eq!(report["unresolved"].as_array().unwrap().len(), 1);
    assert_eq!(report["unresolved"][0]["route"], "/cart");
}

#[test]
fn route_timings_are_actionable_notes_without_claiming_a_browser_visit() {
    let root = project("performance-notes");
    let address = answer_always(
        r#"{"boot":"boot-1","database":{"samples":[{"route":"/a","mode":"rpc:list",
        "last":{"acquisition":{"slowestMs":100},"transactions":{"slowestMs":500},"queries":8,"failures":1,"slowestMs":100,"duplicateReads":1,"maxDistinctReads":5}}]},"performance":[
        {"route":"/a","mode":"document","medianMs":300,"lastBytes":524288},
        {"route":"/a","mode":"navigation","baselineMs":80,"medianMs":180},
        {"route":"/b","mode":"navigation","baselineMs":1,"medianMs":10},
        {"route":"/c","mode":"navigation","baselineMs":150,"medianMs":260}
    ]}"#,
    );
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    let report = status(&root);
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(report["browser"]["routes"], json!([]));
    let notes = report["performanceNotes"].as_array().unwrap();
    assert_eq!(notes.len(), 9);
    assert_eq!(notes[3]["code"], "db-pool-wait");
    assert_eq!(notes[4]["code"], "db-long-transaction");
    assert_eq!(notes[5]["code"], "db-failure");
    assert_eq!(notes[6]["code"], "db-slow-query");
    assert_eq!(notes[7]["code"], "db-duplicate");
    assert_eq!(notes[8]["code"], "db-n-plus-one");
    assert_eq!(notes[0]["code"], "slow-route");
    assert_eq!(notes[1]["code"], "large-page");
    assert_eq!(notes[2]["code"], "route-regression");
    assert!(performance_notes(&Value::Null).is_empty());
}

/// An element closed over its content is a note that names the route, the
/// element and the cause. It is no error, and the route's next load answers
/// for it.
#[test]
fn collapsed_content_is_noted_until_the_route_loads_again() {
    let root = project("collapsed");
    let load = |url: &str| json!({"kind":"browser","boot":"b","level":"load","url":url,"visibility":"visible"});
    let frame = |url: &str| json!({"kind":"browser","boot":"b","level":"frame","url":url});
    let closed = |url: &str, element: &str, cause: &str| {
        json!({"kind":"browser","boot":"b","level":"collapsed","url":url,"message":"m",
            "element":element,"height":0,"contentHeight":212,"count":2,"cause":cause,
            "viewport":"1280x800"})
    };
    let mut lines = vec![
        load("http://x/docs"),
        frame("http://x/docs"),
        closed("http://x/docs", "section.card", "flex-shrink"),
        load("http://x/fixed"),
        frame("http://x/fixed"),
        closed("http://x/fixed", "main#pane", ""),
        load("http://x/fixed"),
        frame("http://x/fixed"),
    ];
    let write = |lines: &[Value]| {
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        fs::write(root.join(LOG_PATH), text.join("\n")).unwrap();
    };
    write(&lines);

    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 0);
    assert_eq!(report["warnings"], 0);
    let notes = report["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["code"], "collapsed");
    assert_eq!(notes[0]["routes"], json!(["/docs"]));
    assert_eq!(notes[0]["elements"][0]["element"], "section.card");
    let message = notes[0]["message"].as_str().unwrap();
    assert!(
        message.ends_with(
            "/docs at 1280x800: `section.card` ×2 is 0px tall over 212px of content, \
             shrunk by its flex column"
        ),
        "{message}"
    );

    lines.push(load("http://x/docs"));
    lines.push(frame("http://x/docs"));
    write(&lines);
    let report = browser_report(&root, Some("b"));
    assert_eq!(report["notes"], json!([]));
}

/// Text nobody can read is a note with the scheme, the colours and the
/// element that paints the one behind it. A layout's text is said once, a
/// scheme measured twice is one finding, and the next load answers for it.
#[test]
fn unreadable_text_is_a_note_until_the_route_loads_again() {
    let root = project("unreadable");
    let load = |url: &str| json!({"kind":"browser","boot":"b","level":"load","url":url,"visibility":"visible"});
    let frame = |url: &str| json!({"kind":"browser","boot":"b","level":"frame","url":url});
    let text = |url: &str, element: &str, surface: &str, count: u64| {
        json!({"kind":"browser","boot":"b","level":"unreadable","url":url,"message":"m",
            "element":element,"surface":surface,"color":"#ededed","background":"#ffffff",
            "ratio":1.17,"scheme":"dark","count":count,"viewport":"1280x800"})
    };
    let mut lines = vec![
        load("http://x/a"),
        frame("http://x/a"),
        text("http://x/a", "a.brand", "header.bg-white", 1),
        text("http://x/a", "a.brand", "header.bg-white", 1),
        load("http://x/b"),
        frame("http://x/b"),
        text("http://x/b", "a.brand", "header.bg-white", 1),
        text("http://x/b", "h3", "", 24),
    ];
    let write = |lines: &[Value]| {
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        fs::write(root.join(LOG_PATH), text.join("\n")).unwrap();
    };
    write(&lines);

    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 0);
    assert_eq!(report["warnings"], 0);
    let notes = report["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["code"], "unreadable");
    assert_eq!(notes[0]["routes"], json!(["/a", "/b"]));
    assert_eq!(notes[0]["elements"].as_array().unwrap().len(), 3);
    let message = notes[0]["message"].as_str().unwrap();
    assert!(
        message.ends_with(
            "/a and 1 more route(s) in the dark scheme: `a.brand` is #ededed on the #ffffff of \
             `header.bg-white`; /b in the dark scheme: `h3` ×24 is #ededed on the #ffffff of the \
             page"
        ),
        "{message}"
    );

    for url in ["http://x/a", "http://x/b"] {
        lines.push(load(url));
        lines.push(frame(url));
    }
    write(&lines);
    assert_eq!(browser_report(&root, Some("b"))["notes"], json!([]));
}

/// A component's tag laid out in place of its root is a note with the route,
/// the effect, and the rule to write; it fails nothing, and the route's next
/// load answers for it.
#[test]
fn a_component_tag_laid_out_in_place_of_its_root_is_a_note() {
    let root = project("component-box");
    let boxed = |tag: &str, rest: Value| {
        let mut entry = json!({"kind":"browser","boot":"b","level":"component-box",
            "url":"http://x/chat","message":"m","tag":tag,"count":1,"viewport":"1280x800"});
        for (name, value) in rest.as_object().unwrap() {
            entry[name] = value.clone();
        }
        entry
    };
    let load = json!({"kind":"browser","boot":"b","level":"load","url":"http://x/chat","visibility":"visible"});
    let frame = json!({"kind":"browser","boot":"b","level":"frame","url":"http://x/chat"});
    let mut lines = vec![
        load.clone(),
        frame.clone(),
        boxed(
            "x-sidebar",
            json!({"container":"div.grid","element":"div.list","cause":"grew","height":7437,
                "containerHeight":300}),
        ),
        boxed(
            "pulse-route-1",
            json!({"container":"body.flex","element":"main.flex-1","cause":"property",
                "property":"flex-grow","count":2}),
        ),
    ];
    let write = |lines: &[Value]| {
        let text: Vec<String> = lines.iter().map(Value::to_string).collect();
        fs::write(root.join(LOG_PATH), text.join("\n")).unwrap();
    };
    write(&lines);

    let report = browser_report(&root, Some("b"));
    assert_eq!(report["errors"], 0);
    assert_eq!(report["warnings"], 0);
    let notes = report["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0]["code"], "component-box");
    assert_eq!(notes[0]["routes"], json!(["/chat"]));
    assert_eq!(notes[0]["elements"][0]["tag"], "x-sidebar");
    let message = notes[0]["message"].as_str().unwrap();
    assert!(
        message.ends_with(
            "/chat at 1280x800: `<x-sidebar>` in `div.grid`: `div.list` inside it grew to 7437px \
             in a 300px container and never scrolls; /chat at 1280x800: `<pulse-route-1>` ×2 in \
             `body.flex`: `flex-grow` on `main.flex-1` inside it does nothing"
        ),
        "{message}"
    );
    let next = notes[0]["next"].as_str().unwrap();
    assert!(next.contains("x-sidebar { display: contents; }"), "{next}");
    assert!(next.contains("[&>*]:contents"), "{next}");

    // A layout's tag is one finding, however many routes stand below it.
    for path in ["/a", "/b", "/c"] {
        let mut entry = lines[3].clone();
        entry["url"] = json!(format!("http://x{path}"));
        lines.push(entry);
    }
    write(&lines);
    let report = browser_report(&root, Some("b"));
    let message = report["notes"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("/a, /b, /c and 1 more route(s) at 1280x800: `<pulse-route-1>`"),
        "{message}"
    );
    assert_eq!(message.matches("pulse-route-1").count(), 1, "{message}");
    lines.truncate(4);

    lines.extend([load, frame]);
    write(&lines);
    assert_eq!(browser_report(&root, Some("b"))["notes"], json!([]));
}

/// A backend error is named in the verdict: what recorded it and the first line
/// of what it said.
#[test]
fn a_backend_error_is_named_in_the_verdict() {
    let report = |errors: Value| {
        let mut report = json!({"running":true,"stale":false,"serverErrors":errors,
            "browser":{"errors":0},"scripts":{},"jobs":null});
        judge(&mut report);
        report["failures"][0]["message"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = json!({"target":"page","message":"rahti: 500 — first"});
    let last = json!({"target":"rpc",
        "message":"rahti: 503 Service Unavailable — no credential for the beacon agent\nat ask"});
    assert_eq!(
        report(json!([last])),
        "1 backend error recorded under this boot: rpc: 503 Service Unavailable — no \
         credential for the beacon agent"
    );
    assert!(
        report(json!([first, last]))
            .starts_with("2 backend error(s) recorded under this boot, the latest: rpc: 503")
    );
    let long = json!({"target":"","message":"é".repeat(400)});
    assert_eq!(server_error_line(&long), format!("{}…", "é".repeat(300)));
}

/// Every endpoint the manifest declares is called or listed as uncalled. A
/// server that does not count calls says nothing about them.
#[test]
fn api_routes_nothing_called_are_listed() {
    let manifest = json!({"routes":[
        {"kind":"page","url":"/"},
        {"kind":"route","url":"/icons","methods":["GET"]},
        {"kind":"route","url":"/api/items/{id}","methods":["GET","DELETE"]},
    ]});
    let call = json!({"route":"/api/items/{id}","method":"GET","requests":2,"lastStatus":200});
    let api = api_coverage(&manifest, &json!({"apis":[call]}));
    assert_eq!(api["endpoints"], 3);
    assert_eq!(api["called"], 1);
    assert_eq!(
        api["uncalled"],
        json!(["GET /icons", "DELETE /api/items/{id}"])
    );
    assert_eq!(api["calls"], json!([call]));
    assert_eq!(api_coverage(&manifest, &json!({})), Value::Null);
    assert_eq!(api_coverage(&Value::Null, &json!({"apis":[]})), Value::Null);
}
