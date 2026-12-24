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
    // A path is of the same server.
    browser.goto("/?again=1").await.unwrap();
    let shown: String = browser.eval("location.href").await.unwrap();
    assert_eq!(shown, format!("http://{address}/?again=1"));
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
    assert!(waited.0.contains("the browser is on "), "{waited}");

    assert!(Key::of("NotAKey").is_err());
}

/// A page that catches a failed request throws nothing and logs nothing. An
/// answer of 500 or more is an error all the same, named by the rpc that got
/// it; an answer the page is written for, such as a 422, is not.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_failure_the_page_caught_is_an_error() {
    let app = Router::new()
        .route("/", get(|| async { Html("<p id=said></p>") }))
        .route("/answers/{status}", get(answer).post(answer));
    async fn answer(
        axum::extract::Path(status): axum::extract::Path<u16>,
    ) -> (axum::http::StatusCode, Html<&'static str>) {
        let status = axum::http::StatusCode::from_u16(status).unwrap();
        (status, Html("<p>the answer</p>"))
    }
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.expect("the browser starts") else {
        return;
    };
    let ask = |status: u16| {
        format!(
            "fetch('/answers/{status}', {{ method: 'POST', headers: {{ 'x-pp-function': 'save' }} }})\
             .then((answer) => answer.status)"
        )
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();
    for expected in [401, 404, 422, 429] {
        assert_eq!(browser.eval::<u16>(&ask(expected)).await.unwrap(), expected);
    }
    browser.expect_no_errors().await.unwrap();

    assert_eq!(browser.eval::<u16>(&ask(500)).await.unwrap(), 500);
    let errors = browser.errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].level, "error");
    assert_eq!(
        errors[0].text,
        format!("POST http://{addr}/answers/500 (rpc `save`) answered 500")
    );
    let failure = browser.expect_no_errors().await.unwrap_err().to_string();
    assert!(failure.contains("(rpc `save`) answered 500"), "{failure}");

    // The page itself, which no script asked for.
    browser.goto("/answers/503").await.unwrap();
    assert_eq!(
        browser.errors().last().unwrap().text,
        format!("GET http://{addr}/answers/503 answered 503")
    );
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
                tokio::time::sleep(Duration::from_millis(2000)).await;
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

/// A component's or a route's tag is an element with a box: in a flex or grid
/// container it is the item, and what its root asked of that container has no
/// effect. The development client reports each place it shows, and none where
/// the tag has no box, the author gave the tag a layout, or nothing is lost.
#[tokio::test(flavor = "multi_thread")]
async fn the_development_client_reports_a_component_tag_laid_out_in_place_of_its_root() {
    const PAGE: &str = r#"<!doctype html><html><head><style>
        * { box-sizing: border-box } body { margin: 0 }
        .flex { display: flex } .column { flex-direction: column } .grid { display: grid }
        .grow { flex: 1 1 0%; min-height: 0 } .wide { grid-column: span 2 }
        .scroll { overflow-y: auto } .rows { height: 4000px }
        .cols { grid-template-columns: 1fr 1fr 1fr }
        .contents { display: contents }
    </style><script>DEV_CLIENT</script></head><body>
    <div id="shell" class="grid" style="height:300px;grid-template-rows:minmax(0,1fr)">
        <x-side-bar><nav class="flex column"><div class="grow scroll list"><p class="rows">1</p></div></nav></x-side-bar>
    </div>
    <div id="row" class="flex" style="width:800px"><b>a</b>
        <x-search-box><x-field><input class="grow" /></x-field></x-search-box></div>
    <div id="cards" class="grid cols"><x-card><p class="wide one">1</p></x-card><x-card><p class="wide one">2</p></x-card></div>
    <div id="page" class="flex column" style="height:400px"><pulse-route-0><main class="grow">page</main></pulse-route-0></div>

    <div class="grid cols"><x-plain class="contents"><p class="wide">placed</p></x-plain></div>
    <div class="grid" style="height:300px"><x-plain class="contents"><nav class="scroll"><p class="rows">1</p></nav></x-plain></div>
    <div class="flex" style="width:800px"><x-plain class="flex" style="flex:1"><p class="grow">fills</p></x-plain></div>
    <div class="flex"><x-plain><p>small</p></x-plain></div>
    <div class="flex" style="width:100px"><b style="flex:none;width:90px">b</b><x-plain><p class="grow" style="width:10px">x</p></x-plain></div>
    <div class="grid" style="height:300px"><x-plain><nav class="scroll" style="height:200px"><p class="rows">1</p></nav></x-plain></div>
    <div class="grid" style="height:300px;overflow-y:auto"><x-plain><div style="overflow-x:auto"><p class="rows">1</p></div></x-plain></div>
    <div><x-plain><p class="grow wide">in a block</p></x-plain></div>
    </body></html>"#;
    let page = PAGE.replace("DEV_CLIENT", include_str!("../dev.js"));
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
    while reported.is_empty() {
        let batch = tokio::time::timeout_at(deadline, received.recv())
            .await
            .expect("the page reports its component tags")
            .unwrap();
        let entries = batch.as_array().unwrap().clone();
        reported.extend(
            entries
                .into_iter()
                .filter(|e| e["level"] == "component-box"),
        );
    }
    // Every element of one load is reported in one batch.
    let told: Vec<String> = reported
        .iter()
        .map(|e| {
            let text = |name: &str| e[name].as_str().unwrap_or("-").to_string();
            format!(
                "{} {} {} {} {} ×{}",
                text("tag"),
                text("container"),
                text("element"),
                text("cause"),
                text("property"),
                e["count"]
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            "x-side-bar div#shell.grid div.grow.scroll.list grew - ×1",
            "x-search-box div#row.flex input.grow property flex-grow ×1",
            "x-card div#cards.grid.cols p.wide.one property grid-column ×2",
            "pulse-route-0 div#page.flex.column main.grow property flex-grow ×1",
        ]
    );
    assert_eq!(reported[0]["containerHeight"], 300);
    assert!(reported[0]["height"].as_u64().unwrap() >= 4000);
}

/// The development client reports text in almost the colour behind it, with
/// the element that paints that colour, in the scheme it is shown in. What it
/// cannot be sure of, and what is faint on purpose, it leaves alone.
#[tokio::test(flavor = "multi_thread")]
async fn the_development_client_reports_text_nobody_can_read() {
    const PAGE: &str = r##"<!doctype html><html><head><script>DEV_CLIENT</script><style>
    body { background: #0a0a0a; color: #ededed; margin: 0 }
    .white { background: #fff } .dark { color: #171717 }
    .hero { position: relative; height: 80px } .hero .art { position: absolute; inset: 0; background: #000 }
    .hero > p { position: relative }
    .glass { background: rgb(255 255 255 / 0.98) }
    .clip { background-image: linear-gradient(red, blue); background-clip: text }
    .sr { position: absolute; width: 1px; height: 1px; overflow: hidden }
    </style></head><body>
    <p>readable on the page</p>
    <article class="white"><h3 class="name">one</h3><h3 class="name">two</h3></article>
    <section class="white" id="modern"><b style="color: oklch(98% 0 0)">an oklch colour</b></section>
    <aside class="glass">nearly opaque white</aside>
    <article class="white dark"><p>its own text colour</p></article>
    <article class="white"><button disabled>a disabled control</button></article>
    <article class="white"><i aria-hidden="true">decoration</i></article>
    <article class="white"><i style="visibility: hidden">hidden</i></article>
    <article class="white"><i class="sr">for a screen reader</i></article>
    <article class="white"><b class="clip">a gradient</b></article>
    <article class="white"><b style="text-shadow: 0 0 2px #000">a shadow</b></article>
    <article class="white hero"><x-art><div class="art"></div></x-art><p>over the art</p></article>
    <article class="white"><b style="color: #d1d5dc">faint and there</b></article>
    <div style="position: absolute; top: 900px">out of the flow</div>
    </body></html>"##;
    let page = PAGE.replace("DEV_CLIENT", include_str!("../dev.js"));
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
    while reported.is_empty() {
        let batch = tokio::time::timeout_at(deadline, received.recv())
            .await
            .expect("the page reports its unreadable text")
            .unwrap();
        let entries = batch.as_array().unwrap().clone();
        reported.extend(entries.into_iter().filter(|e| e["level"] == "unreadable"));
    }
    // Every text of one load is reported in one batch.
    let told: Vec<String> = reported
        .iter()
        .map(|e| {
            let text = |name: &str| e[name].as_str().unwrap_or("-").to_string();
            format!(
                "{} {} {} {} ×{}",
                text("element"),
                text("color"),
                text("surface"),
                text("background"),
                e["count"]
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            "h3.name #ededed article.white #ffffff ×2",
            "b #f8f8f8 section#modern.white #ffffff ×1",
            "aside.glass #ededed body #fafafa ×1",
        ]
    );
    assert_eq!(reported[0]["ratio"], 1.17);
    assert!(["dark", "light"].contains(&reported[0]["scheme"].as_str().unwrap()));
}

#[test]
fn a_wait_for_a_part_of_a_text_is_told_what_to_write() {
    assert_eq!(part_of_the_text("output", "active", "1 idle"), "");
    assert_eq!(part_of_the_text("output", "active", " active "), "");
    let told = part_of_the_text("output", "active", "3 active");
    assert!(told.contains("compares the whole text"), "{told}");
    assert!(
        told.contains(
            r#"browser.wait_for("document.querySelector(\"output\")?.textContent.includes(\"active\")")"#
        ),
        "{told}"
    );
}

/// A browser opens six connections to one address. A stream for each tab took
/// one each, and the seventh tab never loaded. One tab listens for all, and
/// when it goes another takes over. The frames stand for the tabs.
#[tokio::test(flavor = "multi_thread")]
async fn the_development_clients_of_a_browser_share_one_stream() {
    use axum::response::sse::{Event, Sse};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_stream::wrappers::BroadcastStream;

    const TABS: &str = r##"<!doctype html><html><head><title>all</title></head><body><script>
        for (let k = 0; k < 8; k++) {
            const tab = document.createElement("iframe");
            tab.src = "/tab?" + k;
            document.body.append(tab);
        }
        window.each = (read) => [...document.querySelectorAll("iframe")].map((tab) => read(tab.contentWindow));
    </script></body></html>"##;
    let tab = r##"<!doctype html><html><head><link rel="stylesheet" href="/none.css">
        <script>DEV_CLIENT</script></head><body>shown</body></html>"##
        .replace("DEV_CLIENT", include_str!("../dev.js"));

    let opened = Arc::new(AtomicUsize::new(0));
    let boot = Arc::new(AtomicUsize::new(1));
    let (said, _) = tokio::sync::broadcast::channel::<(&'static str, &'static str)>(16);
    let events = {
        let (opened, boot, said) = (opened.clone(), boot.clone(), said.clone());
        move || async move {
            opened.fetch_add(1, Ordering::SeqCst);
            let first = Event::default()
                .event("boot")
                .data(boot.load(Ordering::SeqCst).to_string());
            let rest = BroadcastStream::new(said.subscribe())
                .filter_map(async |said| said.ok())
                .map(|(name, data)| Event::default().event(name).data(data));
            let all = tokio_stream::once(first).chain(rest);
            Sse::new(all.map(Ok::<_, std::convert::Infallible>))
        }
    };
    let app = Router::new()
        .route("/", get(|| async { Html(TABS) }))
        .route("/tab", get(move || async { Html(tab) }))
        .route("/none.css", get(|| async { "" }))
        .route("/__rahti/dev", get(events));
    let addr = serve(app).await;
    let Some(mut browser) = Browser::launch().await.expect("the browser starts") else {
        return;
    };
    browser.goto(&format!("http://{addr}/")).await.unwrap();
    let shown = "each((tab) => tab.document.body?.textContent.includes('shown') && !!tab.document.querySelector('link')).every(Boolean)";
    browser.wait_for(shown).await.unwrap();
    let listening = async |opens: usize| {
        for _ in 0..200 {
            if opened.load(Ordering::SeqCst) == opens && said.receiver_count() == 1 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "{} streams were opened and {} are open",
            opened.load(Ordering::SeqCst),
            said.receiver_count()
        );
    };
    listening(1).await;

    // What one hears, all of them do.
    said.send(("css", "now")).unwrap();
    browser
        .wait_for("each((tab) => tab.document.querySelector('link').href.includes('rahti-dev=')).every(Boolean)")
        .await
        .unwrap();

    // The tab that listens goes, whichever it is, and another takes over.
    browser
        .eval::<()>("void [...document.querySelectorAll('iframe')].slice(0, 7).forEach((tab) => tab.remove())")
        .await
        .unwrap();
    for k in 0..7 {
        browser
            .eval::<()>(&format!("{{ const tab = document.createElement('iframe'); tab.src = '/tab?late{k}'; document.body.append(tab); }}"))
            .await
            .unwrap();
    }
    browser.wait_for(shown).await.unwrap();
    let opens = opened.load(Ordering::SeqCst);
    assert!(opens <= 2, "{opens} streams were opened");
    listening(opens).await;

    // A tab opened while a build is failing is told of it too.
    said.send(("build", r#"{"state":"failed","message":"no such name"}"#))
        .unwrap();
    let failing = "each((tab) => tab.document.querySelector('#rahti-dev-build')?.textContent.includes('no such name')).every(Boolean)";
    browser.wait_for(failing).await.unwrap();
    browser
        .eval::<()>("{ const tab = document.createElement('iframe'); tab.src = '/tab?last'; document.body.append(tab); }")
        .await
        .unwrap();
    browser
        .wait_for(&format!("{shown} && {failing}"))
        .await
        .unwrap();

    // Another server answers: every page is stale, and loads again.
    browser
        .eval::<()>("void each((tab) => { tab.old = true; })")
        .await
        .unwrap();
    boot.store(2, Ordering::SeqCst);
    said.send(("boot", "2")).unwrap();
    browser
        .wait_for(&format!(
            "{shown} && each((tab) => !tab.old).every(Boolean)"
        ))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_statement_run_for_its_effect_may_come_to_anything() {
    let Some((mut browser, url)) = page().await else {
        return;
    };
    browser.goto(&url).await.unwrap();
    for statement in [
        "setTimeout(() => {}, 0)",
        "'text'",
        "({ a: 1 })",
        "undefined",
    ] {
        browser.eval::<()>(statement).await.unwrap();
    }
    assert!(browser.eval::<()>("missing()").await.is_err());
    assert!(browser.eval::<bool>("1").await.is_err());
}
