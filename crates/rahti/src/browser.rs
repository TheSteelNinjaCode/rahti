//! Browser tests: the application in a real, headless browser.
//!
//! `cargo test` drives the router in-process, which proves what the server
//! sends. What PulsePoint then does with it — state, bindings, effects, the
//! DOM a library builds, what a click or a key press changes — happens in a
//! browser, and this module is how a test reaches one. It speaks the Chrome
//! DevTools Protocol to a headless Chrome or Edge it launches itself, so it
//! needs no WebDriver, no Node, and no browser download: it uses the one
//! already installed, and [`Browser::launch`] answers `None` when there is
//! none, so a suite can skip rather than fail on a machine without one.
//!
//! ```ignore
//! #[tokio::test]
//! async fn the_counter_counts() {
//!     let addr = rahti::browser::serve(crate::routes::router()).await;
//!     let Some(mut browser) = rahti::browser::Browser::launch().await.unwrap() else {
//!         return; // no Chrome or Edge on this machine
//!     };
//!     browser.goto(&format!("http://{addr}/")).await.unwrap();
//!     browser.click("button").await.unwrap();
//!     browser.wait_for("document.querySelector('p').textContent === '1'").await.unwrap();
//!     assert!(browser.errors().is_empty(), "{:?}", browser.errors());
//! }
//! ```
//!
//! Input goes through the protocol's input domain, so a click or a key press
//! is a trusted event — the same kind a person produces — and handlers that
//! check `event.isTrusted`, pointer capture, or `movementX` see the real thing.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

#[cfg(test)]
#[path = "tests/browser.rs"]
mod tests;

/// How long one protocol command, or one [`Browser::wait_for`], may take.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// How long a loaded page may go without an animation frame before
/// [`Browser::goto`] takes it for a page that is not being painted.
pub const FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// The environment variable naming a browser executable to use instead of
/// searching for Chrome and Edge.
pub const BROWSER_ENV: &str = "RAHTI_BROWSER";

/// Set (to anything but `0` or nothing) to make a missing browser an error
/// rather than a skipped test, so a machine that is meant to run the browser
/// suite cannot pass it without a browser.
pub const BROWSER_REQUIRED_ENV: &str = "RAHTI_BROWSER_REQUIRED";

/// What went wrong talking to the browser, in words a test failure can show.
#[derive(Debug, Clone)]
pub struct BrowserError(pub String);

impl std::fmt::Display for BrowserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BrowserError {}

pub type BrowserResult<T> = Result<T, BrowserError>;

/// How many of a selector's matches a failed click describes.
const DESCRIBED: usize = 3;

/// Finds where to click `__SELECTOR__`: `{ point: [x, y] }`, or
/// `{ matched, waited, refused: [{ element, why }] }` for the first
/// [`DESCRIBED`] matches, where a `why` of `null` is a match that could have
/// been clicked.
const CENTER_OF: &str = r#"(async () => {
    const selector = __SELECTOR__;
    const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
    const show = (el) => el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const describe = (el) => {
        const tag = el.cloneNode(false).outerHTML.split('>')[0];
        const text = (el.textContent || '').trim().replace(/\s+/g, ' ');
        return (tag.length > 80 ? tag.slice(0, 79) + '…' : tag) + '>'
            + (text ? ' "' + (text.length > 40 ? text.slice(0, 39) + '…' : text) + '"' : '');
    };
    const hidden = (el) => {
        if (!el.isConnected) return 'it is no longer in the document';
        for (let node = el; node; node = node.parentElement) {
            if (getComputedStyle(node).display !== 'none') continue;
            const what = node.hidden ? 'the `hidden` attribute' : '`display: none`';
            return 'it is not displayed: '
                + (node === el ? 'it has ' : 'its ancestor ' + describe(node) + ' has ') + what;
        }
        const style = getComputedStyle(el);
        if (style.visibility !== 'visible') return 'it has `visibility: ' + style.visibility + '`';
        const box = el.getBoundingClientRect();
        if (!box.width || !box.height) {
            return 'it has no size: ' + Math.round(box.width) + ' by ' + Math.round(box.height) + ' pixels';
        }
        return null;
    };
    const covered = (el) => {
        const box = el.getBoundingClientRect();
        const x = box.left + box.width / 2;
        const y = box.top + box.height / 2;
        const hit = document.elementFromPoint(x, y);
        if (hit && el.contains(hit)) return null;
        const at = 'its centre (' + Math.round(x) + ', ' + Math.round(y) + ')';
        if (!hit) return at + ' is outside the viewport after scrolling to it';
        if (getComputedStyle(el).pointerEvents === 'none') {
            return 'it has `pointer-events: none`, so a click at ' + at + ' lands on ' + describe(hit);
        }
        return at + ' is covered by ' + describe(hit);
    };
    const refused = (waited, unsettled) => {
        const all = [...document.querySelectorAll(selector)];
        return {
            matched: all.length,
            waited,
            refused: all.slice(0, __DESCRIBED__).map((el, index) => {
                let why = hidden(el) || (index === 0 ? unsettled : null);
                if (!why) {
                    show(el);
                    why = covered(el);
                }
                return { element: describe(el), why };
            }),
        };
    };
    let unsettled = null;
    const deadline = performance.now() + __TIMEOUT__;
    while (performance.now() < deadline) {
        const el = document.querySelector(selector);
        if (!el) return refused(false, null);
        show(el);
        const before = el.getBoundingClientRect();
        if (!before.width || !before.height) return refused(false, null);
        await frame();
        await frame();
        if (!el.isConnected || document.querySelector(selector) !== el) {
            unsettled = 'the page kept replacing it: two animation frames later the first match was another element';
            continue;
        }
        const after = el.getBoundingClientRect();
        if (['x', 'y', 'width', 'height'].some(key => Math.abs(before[key] - after[key]) > 0.5)) {
            unsettled = 'it kept moving or changing size from one animation frame to the next';
            continue;
        }
        unsettled = null;
        const x = after.left + after.width / 2;
        const y = after.top + after.height / 2;
        const hit = document.elementFromPoint(x, y);
        if (hit && el.contains(hit)) return { point: [x, y] };
    }
    return refused(true, unsettled);
})()"#;

/// Why `selector` could not be clicked, from what [`CENTER_OF`] found: how
/// many elements it matches, and for the first of them what was wrong, so
/// that the selector can be corrected from the message.
fn refusal(selector: &str, found: &Value, waited: Duration) -> String {
    let matched = found["matched"].as_u64().unwrap_or_default();
    let refused = found["refused"].as_array().map_or(&[][..], Vec::as_slice);
    if matched == 0 || refused.is_empty() {
        return format!("no element matches `{selector}`");
    }
    let why = |entry: &Value| entry["why"].as_str().map(str::to_string);
    let within = if found["waited"] == true {
        format!(" after waiting {waited:?}")
    } else {
        String::new()
    };
    let mut message = if matched == 1 {
        format!("`{selector}` matches 1 element, which cannot be clicked{within}:")
    } else {
        format!(
            "`{selector}` matches {matched} elements; the first is the one clicked, and it \
             cannot be clicked{within}:"
        )
    };
    for (index, entry) in refused.iter().enumerate() {
        message.push_str(&format!(
            "\n  {}. {}: {}",
            index + 1,
            entry["element"].as_str().unwrap_or("an element"),
            why(entry).unwrap_or_else(|| "visible and not covered".to_string()),
        ));
    }
    let more = matched as usize - refused.len();
    if more > 0 {
        message.push_str(&format!("\n  and {more} more"));
    }
    if why(&refused[0]).is_none() {
        // Nothing is wrong with it now: it settled as the wait ran out.
        message
            .push_str("\n  the first match was not ready in time; wait for the page, then click");
    } else if let Some(usable) = refused
        .iter()
        .skip(1)
        .position(|entry| why(entry).is_none())
    {
        message.push_str(&format!(
            "\n  match {} can be clicked: write a selector that matches it and not match 1",
            usable + 2
        ));
    }
    message
}

fn fail<T>(message: impl Into<String>) -> BrowserResult<T> {
    Err(BrowserError(message.into()))
}

/// A console message or uncaught error the page produced.
#[derive(Debug, Clone, PartialEq)]
pub struct ConsoleEntry {
    /// `log`, `info`, `warning`, `error`, … as the console reports it, or
    /// `exception` for an uncaught error or rejected promise.
    pub level: String,
    pub text: String,
}

type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// One headless browser with one page, closed when dropped.
pub struct Browser {
    child: Child,
    profile: PathBuf,
    socket: Socket,
    session: String,
    next_id: u64,
    console: Vec<ConsoleEntry>,
    pointer: (f64, f64),
    /// The `fetch` and XHR requests the page has sent and not yet had an
    /// answer to, as `(request id, what request_name says)`.
    pending: Vec<(String, String)>,
}

/// Serve a router on a free loopback port for a browser to load, the way the
/// binary serves it — with connection info, so rate limiting sees a client.
pub async fn serve(router: axum::Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let addr = listener.local_addr().expect("a bound address");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    addr
}

/// Whether [`BROWSER_REQUIRED_ENV`] asks for a missing browser to fail.
pub fn browser_required() -> bool {
    required_by(std::env::var(BROWSER_REQUIRED_ENV).ok().as_deref())
}

fn required_by(value: Option<&str>) -> bool {
    value.is_some_and(|value| !value.is_empty() && value != "0")
}

/// The browser to drive: [`BROWSER_ENV`], else an installed Chrome, Chromium
/// or Edge.
pub fn find_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(BROWSER_ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        for base in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
            if let Some(root) = std::env::var_os(base) {
                let root = PathBuf::from(root);
                candidates.push(root.join(r"Google\Chrome\Application\chrome.exe"));
                candidates.push(root.join(r"Chromium\Application\chrome.exe"));
                candidates.push(root.join(r"Microsoft\Edge\Application\msedge.exe"));
            }
        }
    } else if cfg!(target_os = "macos") {
        for app in [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ] {
            candidates.push(PathBuf::from(app));
        }
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for dir in std::env::split_paths(&path) {
            for name in [
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
                "microsoft-edge",
            ] {
                candidates.push(dir.join(name));
            }
        }
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}

impl Browser {
    /// Launch a headless browser with a fresh profile and open a blank page.
    ///
    /// `Ok(None)` when no browser is installed: skip the test rather than
    /// fail it, and say so. With [`BROWSER_REQUIRED_ENV`] set, a missing
    /// browser is an error instead.
    pub async fn launch() -> BrowserResult<Option<Browser>> {
        let Some(executable) = find_browser() else {
            if browser_required() {
                return Err(BrowserError(format!(
                    "no Chrome, Chromium or Edge found, and {BROWSER_REQUIRED_ENV} is set. \
                     Install one, or set {BROWSER_ENV} to a browser executable."
                )));
            }
            eprintln!(
                "rahti browser test skipped: no Chrome, Chromium or Edge found \
                 (set {BROWSER_ENV} to a browser executable, and \
                 {BROWSER_REQUIRED_ENV}=1 to fail instead of skipping)"
            );
            return Ok(None);
        };
        Browser::launch_with(&executable).await.map(Some)
    }

    /// Launch a particular executable.
    pub async fn launch_with(executable: &Path) -> BrowserResult<Browser> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let profile = std::env::temp_dir().join(format!(
            "rahti-browser-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile)
            .map_err(|e| BrowserError(format!("cannot create a browser profile: {e}")))?;

        let child = Command::new(executable)
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-background-networking",
                "--disable-renderer-backgrounding",
                "--disable-background-timer-throttling",
                "--mute-audio",
                // WebGL in a headless browser, for pages that draw with it.
                "--use-angle=swiftshader",
                "--enable-unsafe-swiftshader",
                "--window-size=1280,800",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| BrowserError(format!("cannot start {}: {e}", executable.display())))?;

        // The browser writes its debugging port and path here once it listens.
        let port_file = profile.join("DevToolsActivePort");
        let started = Instant::now();
        let endpoint = loop {
            if let Ok(text) = std::fs::read_to_string(&port_file) {
                let mut lines = text.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    break format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
                }
            }
            if started.elapsed() > TIMEOUT {
                let mut child = child;
                let _ = child.kill();
                return fail(format!(
                    "{} did not open its debugging port within {TIMEOUT:?}",
                    executable.display()
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };

        let (socket, _) = connect_async(endpoint.as_str())
            .await
            .map_err(|e| BrowserError(format!("cannot reach the browser: {e}")))?;

        let mut browser = Browser {
            child,
            profile,
            socket,
            session: String::new(),
            next_id: 0,
            console: Vec::new(),
            pointer: (0.0, 0.0),
            pending: Vec::new(),
        };

        let target = browser
            .command(
                "Target.createTarget",
                json!({ "url": "about:blank" }),
                false,
            )
            .await?;
        let target_id = target["targetId"].as_str().unwrap_or_default().to_string();
        let attached = browser
            .command(
                "Target.attachToTarget",
                json!({ "targetId": target_id, "flatten": true }),
                false,
            )
            .await?;
        browser.session = attached["sessionId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        browser.command("Page.enable", json!({}), true).await?;
        browser.command("Runtime.enable", json!({}), true).await?;
        // The browser reports a Content Security Policy violation on this
        // domain rather than the console's, so enable it to see one.
        browser.command("Log.enable", json!({}), true).await?;
        // Requests are followed so that `settle` knows when the page has
        // heard back from the server.
        browser.command("Network.enable", json!({}), true).await?;
        browser
            .command(
                "Emulation.setDeviceMetricsOverride",
                json!({ "width": 1280, "height": 800, "deviceScaleFactor": 1, "mobile": false }),
                true,
            )
            .await?;
        // A page in a headless browser is "visible", so animation frames
        // run; say so explicitly for pages that pause when hidden.
        let _ = browser
            .command(
                "Emulation.setFocusEmulationEnabled",
                json!({ "enabled": true }),
                true,
            )
            .await;
        Ok(browser)
    }

    /// Load a URL and wait until the document has finished loading and an
    /// animation frame has run. A path, `/teams/7`, is one of the server the
    /// page now shown came from.
    ///
    /// A page that gets no frames is not being painted, and a test of it
    /// proves less than it looks like, so that is an `Err` here rather than
    /// a pass or a timeout later; see [`Browser::expect_animation_frame`].
    pub async fn goto(&mut self, url: &str) -> BrowserResult<()> {
        let url = &match url.starts_with('/') {
            true => {
                self.eval::<String>(&format!("location.origin + {}", json!(url)))
                    .await?
            }
            false => url.to_string(),
        };
        let navigated = self
            .command("Page.navigate", json!({ "url": url }), true)
            .await?;
        if let Some(error) = navigated["errorText"].as_str().filter(|e| !e.is_empty()) {
            return fail(format!("cannot load {url}: {error}"));
        }
        // What the page before this one was still waiting for is gone with it.
        self.pending.clear();
        self.wait_for("document.readyState === 'complete'").await?;
        self.expect_animation_frame()
            .await
            .map_err(|error| BrowserError(format!("{url} loaded, but {error}")))
    }

    /// Check that the page is being painted: an animation frame runs within
    /// [`FRAME_TIMEOUT`].
    ///
    /// A hidden page — a background tab, a minimised window — gets none.
    /// Nothing scheduled on a frame runs there: an animation, a library's
    /// draw loop, layout measured on the next frame, and this driver's
    /// [`Browser::click`], which waits for a position that holds across two
    /// frames. [`Browser::goto`] checks this after every load; call it again
    /// after a step that could hide the page.
    pub async fn expect_animation_frame(&mut self) -> BrowserResult<()> {
        self.animation_frame_within(FRAME_TIMEOUT).await
    }

    async fn animation_frame_within(&mut self, timeout: Duration) -> BrowserResult<()> {
        let (ran, visibility): (bool, String) = self
            .eval(&format!(
                "new Promise((resolve) => {{
                    const gaveUp = setTimeout(() => resolve([false, document.visibilityState]), {});
                    requestAnimationFrame(() => {{
                        clearTimeout(gaveUp);
                        resolve([true, document.visibilityState]);
                    }});
                }})",
                timeout.as_millis()
            ))
            .await?;
        if ran {
            return Ok(());
        }
        fail(format!(
            "no animation frame ran within {timeout:?}: the page is not being painted \
             (document.visibilityState is `{visibility}`), so nothing scheduled on a frame \
             runs: an animation, a library's draw loop, and this driver's `click`, which waits \
             for a position that holds across two frames. A test of this page does not show \
             what a visitor sees. Show the page and load it again; a test must not replace \
             `requestAnimationFrame`."
        ))
    }

    /// Evaluate JavaScript in the page and read the result back as `T`.
    /// A promise is awaited; a thrown error is an `Err` carrying its message.
    /// `eval::<()>` runs statements for what they do, whatever they come to.
    pub async fn eval<T: DeserializeOwned>(&mut self, expression: &str) -> BrowserResult<T> {
        let reply = self
            .command(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "awaitPromise": true,
                    "returnByValue": true,
                    "userGesture": true,
                    // DevTools may eval past the page's CSP by default; a
                    // test sees the page as a visitor's browser does.
                    "allowUnsafeEvalBlockedByCSP": false,
                }),
                true,
            )
            .await?;
        if let Some(details) = reply.get("exceptionDetails") {
            return fail(format!(
                "`{}` threw: {}",
                short(expression),
                exception_text(details)
            ));
        }
        // `()` reads only `null`, and the last expression of a statement run
        // for its effect is often something else: `setTimeout` gives a number.
        let ignored = std::any::type_name::<T>() == std::any::type_name::<()>();
        let value = match reply["result"].get("value") {
            Some(value) if !ignored => value.clone(),
            _ => Value::Null,
        };
        serde_json::from_value(value).map_err(|e| {
            BrowserError(format!(
                "`{}` returned an unexpected value: {e}",
                short(expression)
            ))
        })
    }

    /// Wait until a JavaScript condition is truthy, up to [`TIMEOUT`].
    pub async fn wait_for(&mut self, condition: &str) -> BrowserResult<()> {
        self.wait_for_within(condition, TIMEOUT).await
    }

    /// Wait until a JavaScript condition is truthy, up to `timeout`.
    pub async fn wait_for_within(
        &mut self,
        condition: &str,
        timeout: Duration,
    ) -> BrowserResult<()> {
        let started = Instant::now();
        let probe =
            format!("(() => {{ try {{ return !!({condition}); }} catch {{ return false; }} }})()");
        loop {
            if self.eval::<bool>(&probe).await? {
                return Ok(());
            }
            if started.elapsed() > timeout {
                // A page that stopped being painted explains a wait that
                // never ends better than the condition does.
                let unpainted = match self.animation_frame_within(Duration::from_secs(1)).await {
                    Err(error) => format!("; {error}"),
                    Ok(()) => String::new(),
                };
                // The page a guard or a redirect led to, when it is not the
                // one the test means.
                let at = match self
                    .eval::<String>("location.pathname + location.search")
                    .await
                {
                    Ok(at) => format!("; the browser is on {at}"),
                    Err(_) => String::new(),
                };
                return fail(format!(
                    "waited {timeout:?} for `{condition}` and it never became true{at}{unpainted}{}",
                    self.errors_suffix()
                ));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait until the page has heard back from the server: every `fetch` and
    /// XHR it sent has been answered, and the page has had two animation
    /// frames to render what came back.
    ///
    /// This is what a test of an optimistic update waits for. The page shows
    /// its guess at once, so a [`Browser::wait_for`] on that state passes
    /// before the server has answered, and proves nothing about a refusal
    /// that rolls the guess back. Call `settle` after the action, then
    /// assert what the page shows:
    ///
    /// ```no_run
    /// # async fn example(browser: &mut rahti::browser::Browser) {
    /// browser.click("[data-move='done']").await.unwrap();
    /// browser.settle().await.unwrap();
    /// assert_eq!(browser.text("#column-todo .card").await.unwrap(), "Refused card");
    /// # }
    /// ```
    ///
    /// An `rpc` call, a streamed response and an upload are all requests it
    /// waits for; an event stream and a WebSocket stay open and are not.
    /// Fails after [`TIMEOUT`] naming the requests still unanswered.
    pub async fn settle(&mut self) -> BrowserResult<()> {
        self.settle_within(TIMEOUT).await
    }

    /// [`Browser::settle`], up to `timeout`.
    pub async fn settle_within(&mut self, timeout: Duration) -> BrowserResult<()> {
        const FRAMES: &str = "new Promise((resolve) => requestAnimationFrame(() => \
                              requestAnimationFrame(() => setTimeout(() => resolve(true), 0))))";
        let started = Instant::now();
        let mut quiet = false;
        loop {
            // Evaluating reads the events that arrived meanwhile, and the two
            // frames give a response's handler time to render, or to send the
            // request that follows from it.
            self.eval::<bool>(FRAMES).await?;
            if self.pending.is_empty() {
                if quiet {
                    return Ok(());
                }
                quiet = true;
                continue;
            }
            quiet = false;
            if started.elapsed() > timeout {
                let waiting: Vec<&str> =
                    self.pending.iter().map(|(_, what)| what.as_str()).collect();
                return fail(format!(
                    "waited {timeout:?} for the page to settle and {} request(s) had no answer: \
                     {}{}",
                    waiting.len(),
                    waiting.join(", "),
                    self.errors_suffix()
                ));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Wait a fixed time — for animation that has no condition to wait on.
    pub async fn pause(&mut self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }

    /// Scroll the first matching element into view and click its stable,
    /// unobstructed centre after layout and scroll restoration settle. Only
    /// the first match is tried: when it is hidden, has no size, or stays
    /// covered or moving, the failure says how many elements matched and what
    /// was wrong with each of the first few.
    pub async fn click(&mut self, selector: &str) -> BrowserResult<()> {
        let (x, y) = self.center_of(selector).await?;
        self.click_at(x, y, 1).await
    }

    /// Double-click the centre of the first element matching a selector.
    pub async fn double_click(&mut self, selector: &str) -> BrowserResult<()> {
        let (x, y) = self.center_of(selector).await?;
        self.click_at(x, y, 2).await
    }

    /// Click at a point in CSS pixels; `count` 2 is a double click.
    pub async fn click_at(&mut self, x: f64, y: f64, count: u32) -> BrowserResult<()> {
        self.move_mouse(x, y).await?;
        for click in 1..=count {
            for kind in ["mousePressed", "mouseReleased"] {
                self.command(
                    "Input.dispatchMouseEvent",
                    json!({ "type": kind, "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": click }),
                    true,
                )
                .await?;
            }
        }
        Ok(())
    }

    /// Move the mouse to a point. The page sees `movementX`/`movementY` from
    /// where it last was, as with a real mouse.
    pub async fn move_mouse(&mut self, x: f64, y: f64) -> BrowserResult<()> {
        self.pointer = (x, y);
        self.command(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x, "y": y }),
            true,
        )
        .await
        .map(|_| ())
    }

    /// Press and release a key: `"Escape"`, `"Enter"`, `"Tab"`, an arrow
    /// (`"ArrowUp"`), or one character (`"e"`, `"N"`, `"7"`).
    pub async fn press(&mut self, key: &str) -> BrowserResult<()> {
        self.key_down(key).await?;
        self.key_up(key).await
    }

    /// Hold a key down — walking a character, holding Shift — until
    /// [`Browser::key_up`].
    pub async fn key_down(&mut self, key: &str) -> BrowserResult<()> {
        let k = Key::of(key)?;
        let mut params = json!({
            "type": if k.text.is_some() { "keyDown" } else { "rawKeyDown" },
            "key": k.key, "code": k.code, "windowsVirtualKeyCode": k.virtual_key,
        });
        if let Some(text) = &k.text {
            params["text"] = json!(text);
        }
        self.command("Input.dispatchKeyEvent", params, true)
            .await
            .map(|_| ())
    }

    pub async fn key_up(&mut self, key: &str) -> BrowserResult<()> {
        let k = Key::of(key)?;
        self.command(
            "Input.dispatchKeyEvent",
            json!({ "type": "keyUp", "key": k.key, "code": k.code, "windowsVirtualKeyCode": k.virtual_key }),
            true,
        )
        .await
        .map(|_| ())
    }

    /// Type text into whatever has focus, as an input method would.
    pub async fn type_text(&mut self, text: &str) -> BrowserResult<()> {
        self.command("Input.insertText", json!({ "text": text }), true)
            .await
            .map(|_| ())
    }

    /// Click a field, replace what it holds with `text`, typed as an input
    /// method would, so the field's `oninput` handler runs.
    pub async fn fill(&mut self, selector: &str, text: &str) -> BrowserResult<()> {
        self.click(selector).await?;
        let cleared: bool = self
            .eval(&format!(
                "(() => {{ const field = document.querySelector({selector});                  if (!field) return false;                  if (typeof field.select === 'function') field.select();                  else document.getSelection()?.selectAllChildren(field);                  return true; }})()",
                selector = js_string(selector)
            ))
            .await?;
        if !cleared {
            return fail(format!("no element matches `{selector}`"));
        }
        if text.is_empty() {
            return self.press("Backspace").await;
        }
        self.type_text(text).await
    }

    /// The text of the first element matching a selector, as the page shows
    /// it now, trimmed. An `Err` when nothing matches.
    pub async fn text(&mut self, selector: &str) -> BrowserResult<String> {
        let text: Option<String> = self
            .eval(&format!(
                "document.querySelector({})?.textContent?.trim() ?? null",
                js_string(selector)
            ))
            .await?;
        match text {
            Some(text) => Ok(text),
            None => fail(format!("no element matches `{selector}`")),
        }
    }

    /// An attribute of the first element matching a selector: `None` when
    /// the element does not carry it, and an `Err` when nothing matches.
    pub async fn attribute(&mut self, selector: &str, name: &str) -> BrowserResult<Option<String>> {
        let found: Value = self
            .eval(&format!(
                "(() => {{ const el = document.querySelector({});                  return el ? {{ value: el.getAttribute({}) }} : null; }})()",
                js_string(selector),
                js_string(name)
            ))
            .await?;
        match found {
            Value::Null => fail(format!("no element matches `{selector}`")),
            found => Ok(found["value"].as_str().map(str::to_string)),
        }
    }

    /// Wait until the first element matching a selector shows exactly
    /// `text` (trimmed), up to [`TIMEOUT`]. The failure names what it showed
    /// instead.
    pub async fn wait_for_text(&mut self, selector: &str, text: &str) -> BrowserResult<()> {
        let condition = format!(
            "document.querySelector({})?.textContent?.trim() === {}",
            js_string(selector),
            js_string(text)
        );
        match self.wait_for(&condition).await {
            Ok(()) => Ok(()),
            Err(_) => {
                let shown = self.text(selector).await;
                let part = shown
                    .as_ref()
                    .map(|shown| part_of_the_text(selector, text, shown))
                    .unwrap_or_default();
                fail(format!(
                    "waited {TIMEOUT:?} for `{selector}` to show exactly {text:?}; it {}{part}{}",
                    match shown {
                        Ok(shown) => format!("shows {shown:?}"),
                        Err(_) => "matches no element".to_string(),
                    },
                    self.errors_suffix()
                ))
            }
        }
    }

    /// Whether the first element matching a selector is open, as the browser
    /// reports it with `:open`: the picker of a date, time, colour or file
    /// input or of a `<select>`, a `<details>`, a `<dialog>`. An `Err` when
    /// nothing matches, or when this browser has no `:open`.
    pub async fn is_open(&mut self, selector: &str) -> BrowserResult<bool> {
        let found: Value = self
            .eval(&format!(
                "(() => {{ const el = document.querySelector({});
                    if (!el) return 'missing';
                    try {{ return el.matches(':open'); }} catch {{ return 'unsupported'; }} }})()",
                js_string(selector)
            ))
            .await?;
        match found {
            Value::Bool(open) => Ok(open),
            Value::String(why) if why == "unsupported" => fail(
                "this browser does not report `:open`, so whether a picker is open cannot be \
                 read; use a current Chrome or Edge",
            ),
            _ => fail(format!("no element matches `{selector}`")),
        }
    }

    /// Open the native picker of the first element matching a selector —
    /// the calendar of a date input, a colour chooser, the list of a
    /// `<select>` — by calling its `showPicker()` as a user's gesture would
    /// allow. Read the result with [`Browser::is_open`].
    pub async fn show_picker(&mut self, selector: &str) -> BrowserResult<()> {
        let shown: Value = self
            .eval(&format!(
                "(() => {{ const el = document.querySelector({});
                    if (!el) return 'missing';
                    if (typeof el.showPicker !== 'function') return 'none';
                    el.showPicker();
                    return true; }})()",
                js_string(selector)
            ))
            .await?;
        match shown {
            Value::Bool(true) => Ok(()),
            Value::String(why) if why == "none" => {
                fail(format!("`{selector}` has no native picker to show"))
            }
            _ => fail(format!("no element matches `{selector}`")),
        }
    }

    /// Wait for requests and rendering to settle, then fail on anything
    /// [`Browser::errors`] holds since launch. Unlike [`Browser::errors`], this drains browser
    /// events before checking, including errors from deferred rendering.
    pub async fn expect_no_errors(&mut self) -> BrowserResult<()> {
        self.settle().await?;
        let suffix = self.errors_suffix();
        if suffix.is_empty() {
            Ok(())
        } else {
            fail(format!("Browser check failed{suffix}"))
        }
    }

    /// Everything the console said, every uncaught error and every request
    /// the server failed, so far.
    pub fn console(&self) -> &[ConsoleEntry] {
        &self.console
    }

    /// Console errors, uncaught exceptions, security policy violations and
    /// requests answered with 500 or more, whether or not the page caught
    /// them. A 4xx is not one. Collected as replies arrive, so read it after
    /// the step that might have produced one.
    pub fn errors(&self) -> Vec<ConsoleEntry> {
        self.console
            .iter()
            .filter(|entry| entry.level == "error" || entry.level == "exception")
            .cloned()
            .collect()
    }

    /// The centre of the first element matching a selector, once it holds
    /// still and nothing covers it. The failure says how many elements
    /// matched and why the first ones cannot be clicked.
    async fn center_of(&mut self, selector: &str) -> BrowserResult<(f64, f64)> {
        self.center_within(selector, TIMEOUT.saturating_sub(Duration::from_secs(1)))
            .await
    }

    async fn center_within(&mut self, selector: &str, wait: Duration) -> BrowserResult<(f64, f64)> {
        let found: Value = self
            .eval(
                &CENTER_OF
                    .replace("__DESCRIBED__", &DESCRIBED.to_string())
                    .replace("__TIMEOUT__", &wait.as_millis().to_string())
                    .replace("__SELECTOR__", &js_string(selector)),
            )
            .await?;
        if let Some(point) = found.get("point") {
            return Ok((
                point[0].as_f64().unwrap_or_default(),
                point[1].as_f64().unwrap_or_default(),
            ));
        }
        fail(format!(
            "{}{}",
            refusal(selector, &found, wait),
            self.errors_suffix()
        ))
    }

    fn errors_suffix(&self) -> String {
        let errors = self.errors();
        if errors.is_empty() {
            String::new()
        } else {
            let list: Vec<String> = errors
                .iter()
                .map(|e| format!("  [{}] {}", e.level, e.text))
                .collect();
            format!("; the page reported:\n{}", list.join("\n"))
        }
    }

    /// Send one command and wait for its reply, keeping the events that
    /// arrive meanwhile.
    async fn command(
        &mut self,
        method: &str,
        params: Value,
        in_page: bool,
    ) -> BrowserResult<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if in_page {
            message["sessionId"] = json!(self.session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .await
            .map_err(|e| BrowserError(format!("the browser went away: {e}")))?;

        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            let next = tokio::time::timeout_at(deadline, self.socket.next())
                .await
                .map_err(|_| {
                    BrowserError(format!("`{method}` got no answer within {TIMEOUT:?}"))
                })?;
            let frame = match next {
                Some(Ok(frame)) => frame,
                Some(Err(e)) => return fail(format!("the browser went away: {e}")),
                None => return fail("the browser closed the connection"),
            };
            let Message::Text(text) = frame else { continue };
            let Ok(reply) = serde_json::from_str::<Value>(text.as_str()) else {
                continue;
            };
            if reply["id"].as_u64() == Some(id) {
                if let Some(error) = reply.get("error") {
                    return fail(format!(
                        "`{method}` failed: {}",
                        error["message"].as_str().unwrap_or("unknown error")
                    ));
                }
                return Ok(reply["result"].clone());
            }
            self.record_event(&reply);
        }
    }

    fn record_event(&mut self, event: &Value) {
        match event["method"].as_str() {
            Some("Runtime.consoleAPICalled") => {
                let params = &event["params"];
                let text: Vec<String> = params["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|arg| {
                        arg.get("value")
                            .map(|v| match v {
                                Value::String(s) => s.clone(),
                                other => other.to_string(),
                            })
                            .or_else(|| arg["description"].as_str().map(str::to_string))
                            .unwrap_or_default()
                    })
                    .collect();
                self.console.push(ConsoleEntry {
                    level: params["type"].as_str().unwrap_or("log").to_string(),
                    text: text.join(" "),
                });
            }
            Some("Runtime.exceptionThrown") => {
                self.console.push(ConsoleEntry {
                    level: "exception".into(),
                    text: exception_text(&event["params"]["exceptionDetails"]),
                });
            }
            Some("Network.requestWillBeSent") => {
                let params = &event["params"];
                let kind = params["type"].as_str().unwrap_or_default();
                if kind == "Fetch" || kind == "XHR" {
                    let id = params["requestId"].as_str().unwrap_or_default().to_string();
                    let what = request_name(&params["request"]);
                    // A redirect sends the same id again.
                    self.pending.retain(|(pending, _)| *pending != id);
                    self.pending.push((id, what));
                }
            }
            // The server failed. A page that catches it throws nothing, so
            // it is recorded here. A 4xx is an answer a page is written for.
            Some("Network.responseReceived") => {
                let params = &event["params"];
                let status = params["response"]["status"].as_u64().unwrap_or_default();
                if status >= 500 {
                    let id = params["requestId"].as_str().unwrap_or_default();
                    let what = self
                        .pending
                        .iter()
                        .find(|(pending, _)| pending == id)
                        .map(|(_, what)| what.clone())
                        // A page, a script or an image, which nothing waits on.
                        .unwrap_or_else(|| request_name(&params["response"]));
                    self.console.push(ConsoleEntry {
                        level: "error".into(),
                        text: format!("{what} answered {status}"),
                    });
                }
            }
            Some("Network.loadingFinished" | "Network.loadingFailed") => {
                let id = event["params"]["requestId"].as_str().unwrap_or_default();
                self.pending.retain(|(pending, _)| pending != id);
            }
            // A blocked script, `eval`, handler or connection: the page's
            // security policy refused it, which the page cannot catch and
            // which is an error a test must see.
            Some("Log.entryAdded") => {
                let entry = &event["params"]["entry"];
                if entry["source"] == "security" && entry["level"] == "error" {
                    self.console.push(ConsoleEntry {
                        level: "error".into(),
                        text: entry["text"].as_str().unwrap_or_default().to_string(),
                    });
                }
            }
            _ => {}
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // The browser may hold its profile a moment after exiting.
        for _ in 0..10 {
            if std::fs::remove_dir_all(&self.profile).is_ok() || !self.profile.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// A request as a failure names it: its method, its address and, for an rpc,
/// the function it called, since a page's rpcs share one address.
fn request_name(request: &Value) -> String {
    let rpc = request["headers"]
        .as_object()
        .into_iter()
        .flatten()
        .find(|(name, _)| name.eq_ignore_ascii_case("x-pp-function"))
        .and_then(|(_, value)| value.as_str())
        .map(|name| format!(" (rpc `{name}`)"))
        .unwrap_or_default();
    format!(
        "{} {}{rpc}",
        request["method"].as_str().unwrap_or("GET"),
        request["url"].as_str().unwrap_or_default()
    )
}

/// The readable part of a protocol exception: the error's own description
/// (message and stack) when there is one, else the summary line.
fn exception_text(details: &Value) -> String {
    details["exception"]["description"]
        .as_str()
        .or_else(|| details["text"].as_str())
        .unwrap_or("an error")
        .to_string()
}

/// What to write for a test that meant a part of the text, when the element
/// shows it with more around it; nothing otherwise.
fn part_of_the_text(selector: &str, text: &str, shown: &str) -> String {
    if !shown.contains(text) || shown.trim() == text {
        return String::new();
    }
    let condition = format!(
        "document.querySelector({})?.textContent.includes({})",
        js_string(selector),
        js_string(text)
    );
    format!(
        ".\n  This compares the whole text. For a part of it, write \
         `browser.wait_for({condition:?})`"
    )
}

/// A string as the JavaScript literal that spells it.
fn js_string(text: &str) -> String {
    serde_json::to_string(text).expect("a `str` always serialises to a JSON string")
}

fn short(expression: &str) -> String {
    let line = expression.lines().next().unwrap_or_default();
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(80).collect::<String>())
    } else {
        line.to_string()
    }
}

/// What the input domain needs to know about a key.
struct Key {
    key: String,
    code: String,
    virtual_key: u32,
    text: Option<String>,
}

impl Key {
    fn of(name: &str) -> BrowserResult<Key> {
        let named = |key: &str, code: &str, virtual_key: u32, text: Option<&str>| Key {
            key: key.into(),
            code: code.into(),
            virtual_key,
            text: text.map(str::to_string),
        };
        Ok(match name {
            "Escape" => named("Escape", "Escape", 27, None),
            "Enter" => named("Enter", "Enter", 13, Some("\r")),
            "Tab" => named("Tab", "Tab", 9, None),
            "Backspace" => named("Backspace", "Backspace", 8, None),
            " " | "Space" => named(" ", "Space", 32, Some(" ")),
            "Shift" => named("Shift", "ShiftLeft", 16, None),
            "ArrowUp" => named("ArrowUp", "ArrowUp", 38, None),
            "ArrowDown" => named("ArrowDown", "ArrowDown", 40, None),
            "ArrowLeft" => named("ArrowLeft", "ArrowLeft", 37, None),
            "ArrowRight" => named("ArrowRight", "ArrowRight", 39, None),
            other => {
                let mut chars = other.chars();
                let (Some(c), None) = (chars.next(), chars.next()) else {
                    return fail(format!(
                        "unknown key `{other}`: use one character or a key name such as \
                         Escape, Enter, Tab, Space, Shift, ArrowUp"
                    ));
                };
                let upper = c.to_ascii_uppercase();
                let code = if c.is_ascii_alphabetic() {
                    format!("Key{upper}")
                } else if c.is_ascii_digit() {
                    format!("Digit{c}")
                } else {
                    String::new()
                };
                Key {
                    key: c.to_string(),
                    code,
                    virtual_key: upper as u32,
                    text: Some(c.to_string()),
                }
            }
        })
    }
}
