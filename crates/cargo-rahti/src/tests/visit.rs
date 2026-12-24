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
    let (open, needs_url) = targets(&report, None);
    assert_eq!(open, ["/about", "/", "/teams/7"]);
    assert_eq!(needs_url, ["/teams/{id}", "/docs/{*rest}"]);
}

/// A localized page is opened in the default locale, which the project names.
/// Any other parameter still needs a URL, and is shown as the route is.
#[test]
fn a_localized_page_is_visited_in_the_default_locale() {
    let report = json!({
        "browser": { "coverage": { "untested": [
            "/", "/{locale}", "/{locale}/about", "/{lang}/news", "/{locale}/posts/{id}", "/{localeish}"
        ] } },
        "notes": [{ "code": "no-frame", "routes": ["/en"] }],
    });
    let (open, needs_url) = targets(&report, Some("en"));
    assert_eq!(open, ["/", "/en", "/en/about", "/en/news"]);
    assert_eq!(needs_url, ["/{locale}/posts/{id}", "/{localeish}"]);
}

/// A report with nothing untested and nothing unpainted opens nothing; one
/// without coverage (no manifest) opens only what was unpainted.
#[test]
fn a_covered_report_opens_nothing() {
    assert_eq!(targets(&json!({ "notes": [] }), None), (vec![], vec![]));
    let report = json!({
        "browser": { "coverage": null },
        "notes": [{ "code": "no-frame", "cause": "visible", "routes": ["/x"] }],
    });
    assert_eq!(targets(&report, None).0, ["/x"]);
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
            if request.starts_with(b"GET /events ") {
                std::thread::spawn(move || {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
                    let _=stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: open\n\n");
                    let _ = stream.read(&mut [0u8; 1]);
                });
                continue;
            }
            let body = "<!doctype html><title>t</title><p>hello</p><script>window.events=new EventSource('/events')</script>";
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
        &[],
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

    // More full documents than a browser's per-origin HTTP/1 connection pool.
    let paths: Vec<_> = (0..8).map(|n| format!("/live/{n}")).collect();
    for (path, outcome) in visit(&base, &paths, &[]).unwrap() {
        assert_eq!(outcome, Outcome::Painted, "{path}");
    }

    // Port 9 (discard) is not listened on here, so the browser is refused.
    let refused = visit("http://127.0.0.1:9", &["/".to_string()], &[]).unwrap();
    match &refused[0].1 {
        Outcome::Failed(why) => assert!(why.contains("ERR_"), "{why}"),
        other => panic!("expected a failure, got {other:?}"),
    }
}

#[test]
fn sign_in_values_go_only_to_this_machine() {
    for local in [
        "http://127.0.0.1:3121",
        "http://localhost:3000/",
        "http://[::1]:8080",
        "http://app.localhost:3000",
    ] {
        assert!(is_local(local), "{local}");
    }
    for remote in [
        "https://example.com",
        "http://10.0.0.5:3000",
        "http://127.0.0.1.example.com",
        "localhost:3000",
    ] {
        assert!(!is_local(remote), "{remote}");
    }
    let step = SignIn {
        path: "/signin".into(),
        rpc: "sign_in".into(),
        args: r#"{"login":"ada-secret"}"#.into(),
    };
    let refused = visit("https://example.com", &["/".to_string()], &[step]).unwrap_err();
    assert!(refused.contains("not one"), "{refused}");
    assert!(!refused.contains("ada-secret"), "{refused}");
}

/// `--sign-in` calls the page's rpc in the browser that then visits, so a
/// private page is reached, once the sign-in page has been painted; wrong
/// values stop the visit with the rpc's name
/// and status, never the values. Needs a browser, like the test above.
#[test]
fn a_visit_signs_in_through_the_pages_rpc() {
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
            let mut request = [0u8; 8192];
            let read = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..read]).to_string();
            let reply = |stream: &mut std::net::TcpStream, head: &str, body: &str| {
                let _ = write!(
                    stream,
                    "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            };
            if request.starts_with("POST /rpc ") {
                if request.contains(r#""login":"ada""#) {
                    reply(
                        &mut stream,
                        "200 OK\r\nSet-Cookie: s=1; Path=/\r\nContent-Type: application/json",
                        "{}",
                    );
                } else {
                    reply(&mut stream, "422 Unprocessable Entity", "{}");
                }
            } else if request.starts_with("GET /signin ") {
                // The page's `pp.rpc`, as far as this test needs it.
                reply(
                    &mut stream,
                    "200 OK\r\nContent-Type: text/html",
                    "<!doctype html><title>s</title><script>let shown = false; \
                     requestAnimationFrame(() => { shown = true; }); \
                     window.pp = { rpc: (name, args) => !shown ? Promise.reject({ status: 409 }) : \
                     fetch('/rpc', { method: 'POST', body: JSON.stringify({ name, ...args }) }) \
                     .then((r) => { if (!r.ok) throw { status: r.status }; return r.json(); }) };\
                     </script>",
                );
            } else if request.contains("Cookie: s=1") {
                reply(
                    &mut stream,
                    "200 OK\r\nContent-Type: text/html",
                    "<!doctype html><title>p</title><p>private</p>",
                );
            } else {
                reply(&mut stream, "302 Found\r\nLocation: /signin", "");
            }
        }
    });

    let step = |login: &str| SignIn {
        path: "/signin".into(),
        rpc: "sign_in".into(),
        args: format!(r#"{{"login":"{login}"}}"#),
    };
    let private = ["/private".to_string()];
    assert_eq!(
        visit(&base, &private, &[]).unwrap(),
        [(
            "/private".to_string(),
            Outcome::Redirected("/signin".into())
        )]
    );
    assert_eq!(
        visit(&base, &private, &[step("ada")]).unwrap(),
        [("/private".to_string(), Outcome::Painted)]
    );
    let refused = visit(&base, &private, &[step("not-ada-secret")]).unwrap_err();
    assert!(
        refused.contains("`sign_in` on /signin answered HTTP 422"),
        "{refused}"
    );
    assert!(refused.contains("payload schema"));
    assert!(!refused.contains("not-ada-secret"), "{refused}");
}

#[test]
fn screenshot_filename_normalizes_paths() {
    assert_eq!(screenshot_filename("/"), "index.png");
    assert_eq!(screenshot_filename("/chat"), "chat.png");
    assert_eq!(
        screenshot_filename("/teams/7?tab=members#top"),
        "teams-7.png"
    );
}

#[test]
fn visit_with_redeems_session_and_screenshots_only_painted_pages() {
    if find_browser().is_none() {
        let required = std::env::var("RAHTI_BROWSER_REQUIRED")
            .is_ok_and(|value| !value.is_empty() && value != "0");
        assert!(
            !required,
            "no browser found, and RAHTI_BROWSER_REQUIRED is set"
        );
        eprintln!("visit screenshot test skipped: no Chrome, Chromium or Edge found");
        return;
    }

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut request = [0u8; 8192];
            let read = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..read]).to_string();
            let reply = |stream: &mut std::net::TcpStream, head: &str, body: &str| {
                let _ = write!(
                    stream,
                    "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            };
            if request.starts_with("GET /redeem?token=ok ") {
                reply(
                    &mut stream,
                    "200 OK\r\nSet-Cookie: s=1; Path=/; HttpOnly; SameSite=Lax\r\nContent-Type: text/plain",
                    "ok",
                );
            } else if request.starts_with("GET /private ") {
                reply(
                    &mut stream,
                    "200 OK\r\nContent-Type: text/html",
                    "<!doctype html><main><div data-rahti-no-screenshot>private fixture</div></main>",
                );
            } else if request.starts_with("GET /signin ") {
                reply(
                    &mut stream,
                    "200 OK\r\nContent-Type: text/html",
                    "<!doctype html><title>Sign in</title><p>sign in</p>",
                );
            } else if request.contains("Cookie: s=1") {
                reply(
                    &mut stream,
                    "200 OK\r\nContent-Type: text/html",
                    "<!doctype html><title>Chat</title><main>protected chat</main>",
                );
            } else {
                reply(&mut stream, "302 Found\r\nLocation: /signin", "");
            }
        }
    });

    let dir = std::env::temp_dir().join(format!("rahti-visit-shots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    // Without a session, /chat redirects and NO screenshot is captured.
    let unauth = visit_with(
        &base,
        &["/chat".to_string()],
        &VisitConfig {
            screenshot_dir: Some(&dir),
            ..VisitConfig::default()
        },
    )
    .unwrap();
    assert_eq!(unauth[0].outcome, Outcome::Redirected("/signin".into()));
    assert!(!unauth[0].direct_success);
    assert_eq!(unauth[0].screenshot, None);
    assert!(!dir.join("chat.png").exists());

    let paths = ["/private".to_owned()];
    let blocked = visit_with(
        &base,
        &paths,
        &VisitConfig {
            screenshot_dir: Some(&dir),
            full_page: true,
            ..VisitConfig::default()
        },
    )
    .unwrap_err();
    assert!(blocked.contains("data-rahti-no-screenshot"), "{blocked}");
    assert!(!dir.join("private.png").exists());
    assert_eq!(
        visit_with(&base, &paths, &VisitConfig::default()).unwrap()[0].outcome,
        Outcome::Painted
    );

    // With a redeemed session, /chat paints and a valid PNG screenshot is saved.
    let authed = visit_with(
        &base,
        &["/chat".to_string()],
        &VisitConfig {
            redeem_path: Some("/redeem?token=ok"),
            screenshot_dir: Some(&dir),
            viewport: Some((800, 600)),
            ..VisitConfig::default()
        },
    )
    .unwrap();
    assert_eq!(authed[0].outcome, Outcome::Painted);
    assert!(authed[0].direct_success);
    assert_eq!(
        authed[0].screenshot.as_deref(),
        Some(".rahti/screenshots/chat.png")
    );
    let png = std::fs::read(dir.join("chat.png")).unwrap();
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "valid PNG header");

    let _ = std::fs::remove_dir_all(&dir);
}
