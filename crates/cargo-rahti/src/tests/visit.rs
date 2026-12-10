use super::*;

/// `--visit` opens the untested pages it has a URL for and every unpainted
/// route, once each, and sets aside an untested route with a parameter.
#[test]
fn the_pages_to_visit_come_from_the_report() {
    let report = json!({
        "browser": { "coverage": { "untested": ["/about", "/teams/{id}", "/docs/{*rest}"] } },
        "notes": [
            { "code": "untested", "routes": ["/about", "/teams/{id}", "/docs/{*rest}"] },
            { "code": "no-frame", "cause": "hidden", "routes": ["/", "/teams/7"] },
            { "code": "no-frame", "cause": "left", "routes": ["/about"] },
            { "code": "build-output" },
        ],
    });
    let (open, needs_url) = targets(&report);
    assert_eq!(open, ["/about", "/", "/teams/7"]);
    assert_eq!(needs_url, ["/teams/{id}", "/docs/{*rest}"]);
}

/// A report with nothing untested and nothing unpainted opens nothing; one
/// without coverage (no manifest) opens only what was unpainted.
#[test]
fn a_covered_report_opens_nothing() {
    assert_eq!(targets(&json!({ "notes": [] })), (vec![], vec![]));
    let report = json!({
        "browser": { "coverage": null },
        "notes": [{ "code": "no-frame", "cause": "visible", "routes": ["/x"] }],
    });
    assert_eq!(targets(&report).0, ["/x"]);
}

/// A page that answers is painted; one that redirects says where it went;
/// a server that is not there is a failure
/// with the browser's reason, and the visit goes on past it. Needs Chrome,
/// Chromium or Edge: skipped without one, failed with
/// `RAHTI_BROWSER_REQUIRED` set.
#[test]
fn a_visit_opens_each_page_in_a_real_browser() {
    if find_browser().is_none() {
        let required = std::env::var("RAHTI_BROWSER_REQUIRED")
            .is_ok_and(|value| !value.is_empty() && value != "0");
        assert!(
            !required,
            "no browser found, and RAHTI_BROWSER_REQUIRED is set"
        );
        eprintln!("visit test skipped: no Chrome, Chromium or Edge found");
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            // `/away` sends the browser to `/a`.
            if request.starts_with(b"GET /away ") {
                let _ = write!(
                    stream,
                    "HTTP/1.1 302 Found\r\nLocation: /a\r\nContent-Length: 0\r\n\
                     Connection: close\r\n\r\n"
                );
                continue;
            }
            let status = if request.starts_with(b"GET /missing ") {
                "404 Not Found"
            } else {
                "200 OK"
            };
            let body = "<!doctype html><title>t</title><p>hello</p>";
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });

    let visited = visit(
        &base,
        &[
            "/a".to_string(),
            "/b?x=1".to_string(),
            "/away".to_string(),
            "/missing".to_string(),
        ],
    )
    .unwrap();
    assert_eq!(
        visited,
        [
            ("/a".to_string(), Outcome::Painted),
            ("/b?x=1".to_string(), Outcome::Painted),
            ("/away".to_string(), Outcome::Redirected("/a".to_string())),
            ("/missing".to_string(), Outcome::Status(404)),
        ]
    );

    // Port 9 (discard) is not listened on here, so the browser is refused.
    let refused = visit("http://127.0.0.1:9", &["/".to_string()]).unwrap();
    match &refused[0].1 {
        Outcome::Failed(why) => assert!(why.contains("ERR_"), "{why}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}
