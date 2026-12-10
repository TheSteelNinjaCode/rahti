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

    let report = status(&root);
    assert_eq!(report["running"], false);
    assert!(
        report["next"]
            .as_str()
            .unwrap()
            .contains("cargo rahti restart")
    );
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
        // Left before its first frame: the leaving is the cause.
        load("http://x/left", "visible"),
        json!({"kind":"browser","boot":"b","level":"left","url":"http://x/left"}),
        // Left, then loaded again and painted: answered.
        load("http://x/back", "visible"),
        json!({"kind":"browser","boot":"b","level":"left","url":"http://x/back"}),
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
    assert_eq!(notes[0]["next"], "show the page, reload it, and test again");
    assert_eq!(notes[1]["code"], "no-frame");
    assert_eq!(notes[1]["cause"], "visible");
    assert_eq!(notes[1]["routes"], json!(["/occluded"]));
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
        json!({ "pages": 4, "loaded": 1, "redirected": [], "untested": ["/", "/todo", "/docs/{*slug}"] })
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

/// An error the server carried across a restart is unresolved until its
/// route loads under this boot, and then the route answers for itself.
#[test]
fn a_carried_error_is_unresolved_until_its_route_loads() {
    let root = project("carried");
    let carried = json!({
        "kind": "carried", "boot": "b", "fromBoot": "a", "route": "/todo", "level": "error",
        "message": "broken\n    at x (http://x/_rahti/client.js:1:1)",
        "at": ["src/app/todo/page.rs:3"],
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

/// An error Rahti found while it rendered a page is one of that route's,
/// with the `file.rs:line` it names, whether or not a browser loaded the
/// page: the status fails on it as on an error a page reported.
#[test]
fn an_error_found_while_rendering_is_the_routes_without_a_browser() {
    let root = project("rendered");
    let address = answer_always(r#"{"boot":"boot-1","jobs":null}"#);
    let info = info_json(&address).replace("\"startedAtMs\":1", "\"startedAtMs\":99999999999999");
    fs::write(root.join(INFO_PATH), info).unwrap();
    let found = json!({
        "kind": "render", "boot": "boot-1", "level": "error", "url": "/orders",
        "receivedAtMs": 7, "at": ["src/app/orders/page.rs:12"], "expression": "tick",
        "message": "rahti[RAHTI_UNSCOPED_BINDING]: `tick`, read at src/app/orders/page.rs:12, is not declared by the block that renders it: `frame_1`, written at src/components/frame.rs:9.
    run: cargo rahti explain RAHTI_UNSCOPED_BINDING",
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
        problems[0]["message"].as_str().unwrap().starts_with(
            "rahti[RAHTI_UNSCOPED_BINDING]: `tick`, read at src/app/orders/page.rs:12"
        ),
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
