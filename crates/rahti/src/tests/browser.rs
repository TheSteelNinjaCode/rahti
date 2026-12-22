//! The browser driver, against a small page served for the purpose.
//!
//! Every test skips (passes, with a note on stderr) when no Chrome, Chromium
//! or Edge is installed, so the suite still runs on a machine without one.

use axum::Router;
use axum::response::Html;
use axum::routing::get;

use super::*;

const PAGE: &str = r#"<!doctype html>
<html><body>
<button id="count" onclick="this.textContent = String(Number(this.textContent) + 1)">0</button>
<p id="key"></p>
<p id="moved">0</p>
<p id="trusted"></p>
<input id="name" value="old" oninput="document.getElementById('echo').textContent = this.value; document.getElementById('echo').setAttribute('data-state', 'typed')">
<p id="echo">  nothing yet  </p>
<script>
  document.addEventListener('keydown', (e) => {
    document.getElementById('key').textContent = e.key + ':' + e.code;
  });
  document.addEventListener('mousemove', (e) => {
    const p = document.getElementById('moved');
    p.textContent = String(Number(p.textContent) + Math.abs(e.movementX));
  });
  document.getElementById('count').addEventListener('click', (e) => {
    document.getElementById('trusted').textContent = String(e.isTrusted);
  });
  console.error('a deliberate error');
</script>
</body></html>"#;

async fn page() -> Option<(Browser, String)> {
    let app = Router::new().route("/", get(|| async { Html(PAGE) }));
    let addr = serve(app).await;
    let browser = Browser::launch().await.expect("the browser starts")?;
    Some((browser, format!("http://{addr}/")))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_is_a_trusted_click_that_changes_the_page() {
    let Some((mut browser, url)) = page().await else {
        return;
    };
    browser.goto(&url).await.unwrap();

    browser.click("#count").await.unwrap();
    browser.click("#count").await.unwrap();
    browser
        .wait_for("document.getElementById('count').textContent === '2'")
        .await
        .unwrap();
    let trusted: String = browser
        .eval("document.getElementById('trusted').textContent")
        .await
        .unwrap();
    assert_eq!(trusted, "true");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_click_retries_when_pending_scroll_restoration_moves_its_target() {
    let app = Router::new().route("/", get(|| async {
        Html(r#"<!doctype html><html><body style="height:2500px">
            <button id="target" style="position:absolute;top:1400px" onclick="this.textContent = 'clicked'">Ready</button>
            <script>
                const target = document.getElementById('target');
                const scroll = target.scrollIntoView.bind(target);
                let pending = true;
                target.scrollIntoView = function(options) {
                    scroll(options);
                    if (pending) {
                        pending = false;
                        // Restore after the immediate coordinate measurement,
                        // before the next protocol input reaches the page.
                        queueMicrotask(() => window.scrollTo(0, 0));
                    }
                };
            </script>
        </body></html>"#)
    }));
    let address = serve(app).await;
    let Some(mut browser) = Browser::launch().await.unwrap() else {
        return;
    };
    browser.goto(&format!("http://{address}/")).await.unwrap();
    browser.click("#target").await.unwrap();
    assert!(
        browser
            .eval::<bool>("document.querySelector('#target').textContent === 'clicked'")
            .await
            .unwrap()
    );
    assert!(browser.errors().is_empty(), "{:?}", browser.errors());
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_and_mouse_movement_reach_the_page() {
    let Some((mut browser, url)) = page().await else {
        return;
    };
    browser.goto(&url).await.unwrap();

    browser.press("Escape").await.unwrap();
    browser
        .wait_for("document.getElementById('key').textContent === 'Escape:Escape'")
        .await
        .unwrap();
    browser.press("e").await.unwrap();
    browser
        .wait_for("document.getElementById('key').textContent === 'e:KeyE'")
        .await
        .unwrap();

    browser.move_mouse(100.0, 100.0).await.unwrap();
    browser.move_mouse(160.0, 100.0).await.unwrap();
    browser
        .wait_for("Number(document.getElementById('moved').textContent) >= 60")
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn console_errors_are_collected() {
    let Some((mut browser, url)) = page().await else {
        return;
    };
    browser.goto(&url).await.unwrap();
    // An evaluation after load, so the error's event has arrived.
    let _: bool = browser.eval("true").await.unwrap();
    assert!(
        browser
            .errors()
            .iter()
            .any(|e| e.text.contains("a deliberate error")),
        "{:?}",
        browser.console()
    );

    let _: Value = browser
        .eval("setTimeout(() => { throw new Error('uncaught here'); }); null")
        .await
        .unwrap();
    let error = browser.expect_no_errors().await.unwrap_err().to_string();
    assert!(error.contains("uncaught here"), "{error}");
    assert!(
        browser
            .errors()
            .iter()
            .any(|e| e.level == "exception" && e.text.contains("uncaught here")),
        "{:?}",
        browser.console()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_say_what_went_wrong() {
    let Some((mut browser, url)) = page().await else {
        return;
    };
    browser.goto(&url).await.unwrap();

    let thrown = browser
        .eval::<Value>("missingFunction()")
        .await
        .unwrap_err();
    assert!(thrown.0.contains("missingFunction"), "{thrown}");

    let missing = browser.click("#nothing-here").await.unwrap_err();
    assert!(missing.0.contains("#nothing-here"), "{missing}");

    let waited = browser
        .wait_for_within("false", Duration::from_millis(200))
        .await
        .unwrap_err();
    assert!(waited.0.contains("never became true"), "{waited}");

    assert!(Key::of("NotAKey").is_err());
}

/// `RAHTI_BROWSER_REQUIRED` turns a missing browser from a skip into a
/// failure; empty and `0` leave it a skip.
#[test]
fn a_required_browser_is_any_value_but_empty_or_zero() {
    assert!(!required_by(None));
    assert!(!required_by(Some("")));
    assert!(!required_by(Some("0")));
    assert!(required_by(Some("1")));
    assert!(required_by(Some("true")));
}

/// A script the page's Content Security Policy blocks is an error a test sees:
/// the browser reports it outside the console, and `errors()` collects it.
#[tokio::test(flavor = "multi_thread")]
async fn a_content_security_policy_violation_is_an_error() {
    let app = Router::new().route(
        "/",
        get(|| async {
            (
                [("content-security-policy", "script-src 'self'")],
                Html(
                    "<button id=b onclick=\"console.log('ran')\">b</button>\
                      <script>console.log('inline ran')</script>",
                ),
            )
        }),
    );
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.expect("the browser starts") else {
        return;
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();
    browser.click("#b").await.unwrap();
    browser.wait_for("true").await.unwrap();

    let errors = browser.errors();
    assert!(
        errors
            .iter()
            .any(|e| e.text.contains("Executing inline script violates")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.text.contains("Executing inline event handler violates")),
        "{errors:?}"
    );
    assert!(
        !browser.console().iter().any(|e| e.text.contains("ran")),
        "a blocked script ran"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_field_is_filled_and_text_and_attributes_are_read() {
    let Some((mut browser, url)) = page().await else {
        return;
    };
    browser.goto(&url).await.unwrap();

    assert_eq!(browser.text("#echo").await.unwrap(), "nothing yet");
    assert_eq!(
        browser.attribute("#echo", "data-state").await.unwrap(),
        None
    );

    // The old value is replaced, not appended to, and `oninput` runs.
    browser.fill("#name", "Ada").await.unwrap();
    browser.wait_for_text("#echo", "Ada").await.unwrap();
    assert_eq!(
        browser.attribute("#echo", "data-state").await.unwrap(),
        Some("typed".to_string())
    );
    assert_eq!(
        browser.attribute("#name", "id").await.unwrap(),
        Some("name".to_string())
    );

    let missing = browser.text("#absent").await.unwrap_err();
    assert!(
        missing.0.contains("no element matches `#absent`"),
        "{missing}"
    );
    let missing = browser.attribute("#absent", "id").await.unwrap_err();
    assert!(
        missing.0.contains("no element matches `#absent`"),
        "{missing}"
    );
}

/// A page that gets no animation frames is not being painted. The driver
/// says so in words, instead of passing or timing out without a reason.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_with_no_animation_frames_fails_with_the_reason() {
    let Some((mut browser, url)) = page().await else {
        return;
    };
    browser.goto(&url).await.unwrap();
    browser.expect_animation_frame().await.unwrap();

    // What a hidden page does: a frame that is asked for never comes.
    browser
        .eval::<bool>("(window.requestAnimationFrame = () => 0, true)")
        .await
        .unwrap();
    let error = browser
        .animation_frame_within(Duration::from_millis(300))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("no animation frame ran"), "{error}");
    assert!(error.contains("not being painted"), "{error}");
    assert!(
        error.contains("document.visibilityState is `visible`"),
        "{error}"
    );

    // A wait that gives up on such a page says why.
    let error = browser
        .wait_for_within("false", Duration::from_millis(100))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("never became true"), "{error}");
    assert!(error.contains("no animation frame ran"), "{error}");
}

const PICKERS: &str = r#"<!doctype html>
<html><body>
<input id="day" type="date" style="width: 200px; height: 30px">
<details id="more"><summary>More</summary><p>Details</p></details>
<p id="plain">text</p>
</body></html>"#;

/// Whether a native picker is open is read from the browser, so a test can
/// hold "open after the first click, closed after the second".
#[tokio::test(flavor = "multi_thread")]
async fn the_state_of_a_native_picker_is_read() {
    let app = Router::new().route("/", get(|| async { Html(PICKERS) }));
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.expect("the browser starts") else {
        return;
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();

    assert!(!browser.is_open("#day").await.unwrap());
    browser.show_picker("#day").await.unwrap();
    assert!(browser.is_open("#day").await.unwrap());
    browser.press("Escape").await.unwrap();
    browser
        .wait_for("!document.querySelector('#day').matches(':open')")
        .await
        .unwrap();

    assert!(!browser.is_open("#more").await.unwrap());
    browser.click("#more summary").await.unwrap();
    assert!(browser.is_open("#more").await.unwrap());

    let missing = browser.is_open("#nothing").await.unwrap_err().to_string();
    assert!(
        missing.contains("no element matches `#nothing`"),
        "{missing}"
    );
    let plain = browser.show_picker("#plain").await.unwrap_err().to_string();
    assert!(plain.contains("has no native picker"), "{plain}");
}

/// A click goes to the first match. When that one cannot be clicked the
/// failure counts the matches and says what is wrong with each of the first
/// few, which is what corrects the selector.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_click_says_how_many_matched_and_why_each_was_refused() {
    let app = Router::new().route(
        "/",
        get(|| async {
            Html(
                r#"<!doctype html><html><body>
                <form hidden><button type="submit">Sign out</button></form>
                <button type="submit" style="display:none">Never</button>
                <button type="submit" id="in" style="position:relative;z-index:1">Sign in</button>
                <button type="submit">Fourth</button>
                <p id="empty"></p>
                <a id="faint" style="visibility:hidden">Faint</a>
                <button id="under" style="position:absolute;top:300px;left:300px">Under</button>
                <div id="veil" style="position:fixed;inset:0">Veil</div>
                <button id="through" style="position:fixed;top:0;left:0;z-index:2;pointer-events:none">Through</button>
                <button id="sliding" style="position:fixed;top:200px;left:0;z-index:2">Sliding</button>
                <script>
                    let left = 0;
                    const slide = () => {
                        left = (left + 7) % 200;
                        document.getElementById('sliding').style.left = left + 'px';
                        requestAnimationFrame(slide);
                    };
                    requestAnimationFrame(slide);
                </script>
                </body></html>"#,
            )
        }),
    );
    let address = serve(app).await;
    let Some(mut browser) = Browser::launch().await.unwrap() else {
        return;
    };
    browser.goto(&format!("http://{address}/")).await.unwrap();

    // The first of four is inside a hidden form: reported at once, with the
    // match that could have been clicked.
    let started = std::time::Instant::now();
    let hidden = browser.click("button[type=submit]").await.unwrap_err().0;
    assert!(started.elapsed() < Duration::from_secs(5), "{hidden}");
    for said in [
        "`button[type=submit]` matches 4 elements; the first is the one clicked",
        "1. <button type=\"submit\"> \"Sign out\": it is not displayed: its ancestor \
         <form hidden=\"\"> \"Sign out\" has the `hidden` attribute",
        "2. <button type=\"submit\" style=\"display:none\"> \"Never\": it is not displayed: \
         it has `display: none`",
        "3. <button type=\"submit\" id=\"in\"",
        "and 1 more",
        "match 3 can be clicked: write a selector that matches it and not match 1",
    ] {
        assert!(hidden.contains(said), "missing {said:?} in:\n{hidden}");
    }
    assert!(!hidden.contains("after waiting"), "{hidden}");

    let empty = browser.click("#empty").await.unwrap_err().0;
    assert!(
        empty.contains("`#empty` matches 1 element, which cannot be clicked:")
            && empty.contains("it has no size:"),
        "{empty}"
    );

    let missing = browser.fill("#nothing-here", "x").await.unwrap_err().0;
    assert_eq!(missing, "no element matches `#nothing-here`");

    // These wait for the page to change, so the failure says how long.
    let wait = Duration::from_millis(400);
    let faint = browser.center_within("#faint", wait).await.unwrap_err().0;
    assert!(
        faint.contains("cannot be clicked after waiting 400ms:")
            && faint.contains("it has `visibility: hidden`"),
        "{faint}"
    );
    let under = browser.center_within("#under", wait).await.unwrap_err().0;
    assert!(
        under.contains("is covered by <div id=\"veil\" style=\"position:fixed;inset:0\"> \"Veil\""),
        "{under}"
    );
    let through = browser.center_within("#through", wait).await.unwrap_err().0;
    assert!(
        through.contains("it has `pointer-events: none`, so a click at its centre")
            && through.contains(") lands on <"),
        "{through}"
    );
    let sliding = browser.center_within("#sliding", wait).await.unwrap_err().0;
    assert!(
        sliding.contains("it kept moving or changing size from one animation frame to the next"),
        "{sliding}"
    );
}

/// The message is built from what the page answered, with no browser.
#[test]
fn a_refusal_reads_as_a_list_of_matches() {
    let wait = Duration::from_secs(29);
    assert_eq!(
        refusal(
            "#x",
            &json!({ "matched": 0, "waited": false, "refused": [] }),
            wait
        ),
        "no element matches `#x`"
    );
    let settled_late = refusal(
        "#x",
        &json!({ "matched": 1, "waited": true,
            "refused": [{ "element": "<p id=\"x\">", "why": null }] }),
        wait,
    );
    assert_eq!(
        settled_late,
        "`#x` matches 1 element, which cannot be clicked after waiting 29s:\n  \
         1. <p id=\"x\">: visible and not covered\n  \
         the first match was not ready in time; wait for the page, then click"
    );
    let none_usable = refusal(
        "a",
        &json!({ "matched": 2, "waited": false, "refused": [
            { "element": "<a>", "why": "it has no size: 0 by 0 pixels" },
            { "element": "<a>", "why": "it has `visibility: hidden`" },
        ] }),
        wait,
    );
    assert!(!none_usable.contains("can be clicked:"), "{none_usable}");
    assert!(!none_usable.contains("more"), "{none_usable}");
}

/// An optimistic page: it shows its guess at once and takes it back when the
/// server, 300 ms later, refuses.
const OPTIMISTIC: &str = r#"<!doctype html>
<html><body>
<p id="where">todo</p>
<button id="move" onclick="
  document.getElementById('where').textContent = 'done';
  fetch('/move', { method: 'POST' }).then((reply) => {
    if (!reply.ok) document.getElementById('where').textContent = 'todo';
  });
">Move</button>
<button id="hang" onclick="fetch('/never')">Hang</button>
</body></html>"#;

#[tokio::test(flavor = "multi_thread")]
async fn settle_waits_for_the_answer_an_optimistic_update_is_still_owed() {
    use axum::http::StatusCode;
    use axum::routing::post;

    let app = Router::new()
        .route("/", get(|| async { Html(OPTIMISTIC) }))
        .route(
            "/move",
            post(|| async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                StatusCode::CONFLICT
            }),
        )
        .route(
            "/never",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(60)).await;
                StatusCode::OK
            }),
        );
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.expect("the browser starts") else {
        return;
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();

    // The guess is on the page at once, which is why a wait on it proves
    // nothing about the refusal.
    browser.click("#move").await.unwrap();
    browser
        .wait_for("document.getElementById('where').textContent === 'done'")
        .await
        .unwrap();

    browser.settle().await.unwrap();
    assert_eq!(browser.text("#where").await.unwrap(), "todo");

    // A page with nothing in flight settles at once.
    browser.settle().await.unwrap();

    // A request that never answers is named.
    browser.click("#hang").await.unwrap();
    let error = browser
        .settle_within(Duration::from_millis(400))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("1 request(s) had no answer"), "{error}");
    assert!(error.contains("GET http://"), "{error}");
    assert!(error.contains("/never"), "{error}");
}

/// The development client reports an element whose box closed over its own
/// content, and none that the page closes itself: a disclosure, a zero
/// height, text for a screen reader.
#[tokio::test(flavor = "multi_thread")]
async fn the_development_client_reports_collapsed_content() {
    const LAYOUT: &str = r#"<!doctype html><html><head><style>
        * { box-sizing: border-box }
        .column { display: flex; flex-direction: column }
        .clip { overflow: hidden }
        .tall { height: 200px; margin: 0 }
    </style><script>DEV_CLIENT</script></head><body>
    <div class="column" style="height:300px;overflow:auto">
        <section class="clip card" style="border:1px solid"><p class="tall">one</p></section>
        <section class="clip card" style="border:1px solid"><p class="tall">two</p></section>
        <section style="flex:none;height:900px">long</section>
    </div>
    <div class="column" style="height:100px">
        <header style="flex:none;height:100px">all of it</header>
        <main id="pane" style="flex:1 1 0%;min-height:0;overflow-y:auto"><p class="tall">none</p></main>
    </div>
    <div class="clip quiet" style="height:0"><p class="tall">closed</p></div>
    <div class="clip quiet" style="max-height:0"><p class="tall">closed</p></div>
    <div style="display:grid;grid-template-rows:0fr">
        <div class="clip quiet" style="min-height:0"><p class="tall">closed</p></div>
    </div>
    <div class="column clip" style="height:0"><div class="clip quiet"><p class="tall">inside</p></div></div>
    <div class="column" style="height:0" aria-hidden="true">
        <div class="clip quiet"><p class="tall">hidden</p></div>
    </div>
    <div style="height:0"><p class="tall">seen, because nothing cuts it</p></div>
    <span class="clip quiet" style="position:absolute;width:1px;height:1px">for a screen reader</span>
    <details class="quiet"><summary>more</summary><p class="tall">closed</p></details>
    <div class="clip"><p class="tall">as tall as its content</p></div>
    </body></html>"#;
    let page = LAYOUT.replace("DEV_CLIENT", include_str!("../dev.js"));
    let (sent, mut received) = tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
    let app = Router::new()
        .route("/", get(move || async { Html(page) }))
        .route(
            "/__rahti/dev/log",
            axum::routing::post(
                move |axum::Json(body): axum::Json<serde_json::Value>| async move {
                    let _ = sent.send(body);
                },
            ),
        );
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.expect("the browser starts") else {
        return;
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();

    let mut reported = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while reported.len() < 2 {
        let batch = tokio::time::timeout_at(deadline, received.recv())
            .await
            .unwrap_or_else(|_| panic!("the page reported only {reported:?}"))
            .unwrap();
        let entries = batch.as_array().unwrap().clone();
        reported.extend(entries.into_iter().filter(|e| e["level"] == "collapsed"));
    }
    // Every element of one load is reported in one batch.
    assert_eq!(reported.len(), 2, "{reported:?}");
    assert_eq!(reported[0]["element"], "section.clip.card");
    assert_eq!(reported[0]["count"], 2);
    assert_eq!(reported[0]["contentHeight"], 200);
    assert_eq!(reported[0]["cause"], "flex-shrink");
    assert_eq!(reported[1]["element"], "main#pane");
    assert_eq!(reported[1]["count"], 1);
}
