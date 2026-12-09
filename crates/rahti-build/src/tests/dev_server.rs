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
    assert_eq!(native[0]["route"], "/android");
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

    let notes: Vec<(String, String)> = report["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| {
            (
                note["route"].as_str().unwrap().to_string(),
                note["code"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        notes,
        [
            ("/hidden".to_string(), "hidden".to_string()),
            ("/occluded".to_string(), "no-frame".to_string()),
            ("/reloaded".to_string(), "hidden".to_string()),
        ]
    );
    assert_eq!(
        report["notes"][0]["next"],
        "show the page, reload it, and test again"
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
    assert_eq!(codes, ["build-output", "hidden"]);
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

    let mut jobs = clean();
    jobs["jobs"]["storeError"] = json!("no such table: jobs");
    assert_eq!(codes(jobs), ["jobs"]);

    // A warning, a script check that did not run, and a server with no job
    // queue are not failures.
    let mut quiet = clean();
    quiet["browser"]["warnings"] = json!(4);
    quiet["scripts"] = json!({ "status": "skipped" });
    quiet["jobs"] = Value::Null;
    assert!(codes(quiet).is_empty());
}
