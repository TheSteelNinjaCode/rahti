//! `cargo rahti status --visit`: load pages in a headless browser that is
//! shown, so a route nothing loaded, or loaded where it was not painted, is
//! loaded the way a person sees it.
//!
//! The visit judges nothing. Each page it opens runs the development client
//! like any other, which records the load, its first animation frame and
//! whatever went wrong in `.rahti/dev.log`; `status`, read again afterwards,
//! is the verdict. The browser is Chrome, Chromium or Edge, already
//! installed, driven over the DevTools protocol on a profile of its own that
//! is removed when the visit ends.

#[path = "probe.rs"]
pub(crate) mod probe;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64_STANDARD;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// The environment variable naming a browser executable to use instead of
/// searching for Chrome and Edge; the one `rahti::browser` reads.
const BROWSER_ENV: &str = "RAHTI_BROWSER";

/// How long the browser may take to start and to answer one command.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// How long one page may take to load.
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a loaded page may go without an animation frame.
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a painted page is left open, so that what it does at once —
/// effects, the first calls to the server — runs and is reported.
const SETTLE: Duration = Duration::from_millis(750);

/// How long a page is shown in the other colour scheme: the development
/// client measures its text 300 ms after the change, then reports it.
const OTHER_SCHEME: Duration = Duration::from_millis(500);

/// What one page did when it was visited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Loaded, and an animation frame ran.
    Painted,
    /// Answered with a redirect: the path the browser ended on.
    Redirected(String),
    /// Answered with an HTTP error status: a 404 page or an error boundary
    /// paints, but it is not the page asked for.
    Status(u16),
    /// Loaded, and no animation frame ran within [`FRAME_TIMEOUT`].
    NoFrame,
    /// The browser could not load it: the reason it gave.
    Failed(String),
}

/// One step of signing in before a visit: open `path`, the page whose
/// `#[rpc]` signs in, and call `rpc` there with `args`, a JSON object. The
/// values are a seeded test account's; they go to the local server and are
/// never printed, logged or written to the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SignIn {
    pub path: String,
    pub rpc: String,
    pub args: String,
}

/// Whether `base` is the development server on this machine: the only place
/// a visit sends sign-in values.
pub(crate) fn is_local(base: &str) -> bool {
    let Some((_, rest)) = base.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    let host = host.to_ascii_lowercase();
    host == "127.0.0.1" || host == "::1" || host == "localhost" || host.ends_with(".localhost")
}

/// The pages `status --visit` opens from a status report: every page route
/// nothing loaded whose URL has no parameter, then every route whose last
/// load had no animation frame. The second list holds paths a browser has
/// already opened, so it needs no parameter filled in. Untested routes with
/// a parameter come back apart: there is no URL to open until one is named.
/// A root `{locale}` or `{lang}` is the one parameter the project does name:
/// with `locale`, its default, such a page is opened in that language.
pub(crate) fn targets(report: &Value, locale: Option<&str>) -> (Vec<String>, Vec<String>) {
    let mut open = Vec::new();
    let mut needs_url = Vec::new();
    let untested = report["browser"]["coverage"]["untested"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    for route in untested {
        let url = match locale {
            Some(locale) => in_locale(route, locale),
            None => route.to_string(),
        };
        if url.contains('{') {
            needs_url.push(route.to_string());
        } else if !open.contains(&url) {
            open.push(url);
        }
    }
    let unpainted = report["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|note| note["code"] == "no-frame")
        .flat_map(|note| note["routes"].as_array().into_iter().flatten())
        .filter_map(Value::as_str);
    for path in unpainted {
        if !open.iter().any(|seen| seen == path) {
            open.push(path.to_string());
        }
    }
    (open, needs_url)
}

/// `route` with a root `{locale}` or `{lang}` segment written as `locale`.
fn in_locale(route: &str, locale: &str) -> String {
    ["/{locale}", "/{lang}"]
        .iter()
        .find_map(|root| route.strip_prefix(root))
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        .map_or_else(|| route.to_string(), |rest| format!("/{locale}{rest}"))
}

/// The browser to drive: [`BROWSER_ENV`], else an installed Chrome, Chromium
/// or Edge, looked for where `rahti::browser` looks.
fn find_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(BROWSER_ENV).filter(|path| !path.is_empty()) {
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

/// Options for [`visit_with`]: sign-in steps, an optional single-use dev
/// browser-session redeem path, and optional screenshot capture.
#[derive(Debug, Default)]
pub(crate) struct VisitConfig<'a> {
    pub sign_in: &'a [SignIn],
    pub redeem_path: Option<&'a str>,
    pub screenshot_dir: Option<&'a Path>,
    pub full_page: bool,
    pub viewport: Option<(u32, u32)>,
}

/// What [`visit_with`] observed for one page: its path, outcome, and the
/// relative path of its PNG screenshot when captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageVisit {
    pub path: String,
    pub outcome: Outcome,
    pub screenshot: Option<String>,
    pub direct_success: bool,
}

/// Deterministic `.png` filename for a visited route path, stored under
/// `.rahti/screenshots/`.
pub(crate) fn screenshot_filename(path: &str) -> String {
    let bare = path.split(['?', '#']).next().unwrap_or(path);
    let trimmed = bare.trim_matches('/');
    if trimmed.is_empty() {
        return "index.png".to_string();
    }
    let mut slug = String::with_capacity(trimmed.len() + 4);
    let mut prev_dash = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "page.png".to_string()
    } else {
        format!("{slug}.png")
    }
}

/// Sign in through `config.sign_in` or redeem an approved dev browser session,
/// then open each of `paths` under `base` in turn in one headless browser.
/// Captures a PNG screenshot only for pages whose outcome is [`Outcome::Painted`].
pub(crate) fn visit_with(
    base: &str,
    paths: &[String],
    config: &VisitConfig<'_>,
) -> Result<Vec<PageVisit>, String> {
    if (!config.sign_in.is_empty() || config.redeem_path.is_some()) && !is_local(base) {
        return Err(format!(
            "session sign-in and `--browser-session` are only allowed for a server on this \
             machine, and {base} is not one"
        ));
    }
    let executable = find_browser().ok_or(format!(
        "no Chrome, Chromium or Edge found to visit pages with. Install one, or set \
         {BROWSER_ENV} to a browser executable."
    ))?;
    let mut browser = Browser::launch(&executable)?;
    if let Some((width, height)) = config.viewport {
        browser.set_viewport(width, height)?;
    }
    let base = base.trim_end_matches('/');
    if let Some(redeem_path) = config.redeem_path {
        browser.redeem_session(base, redeem_path)?;
    }
    for step in config.sign_in {
        browser.sign_in(base, step)?;
    }
    let mut visited = Vec::new();
    for path in paths {
        let outcome = browser.open(&format!("{base}{path}"));
        let screenshot = if outcome == Outcome::Painted {
            if let Some(dir) = config.screenshot_dir {
                Some(browser.capture_screenshot(path, dir, config.full_page)?)
            } else {
                None
            }
        } else {
            None
        };
        let direct_success = outcome == Outcome::Painted
            && (!config.sign_in.is_empty() || config.redeem_path.is_some())
            && browser.direct_load(&format!("{base}{path}"));
        if outcome == Outcome::Painted {
            browser.show_other_scheme();
        }
        visited.push(PageVisit {
            direct_success,
            path: path.clone(),
            outcome,
            screenshot,
        });
    }
    // Leaving the last page sends what it has not sent yet.
    let _ = browser.open_blank();
    Ok(visited)
}

#[cfg(test)]
pub(crate) fn visit(
    base: &str,
    paths: &[String],
    sign_in: &[SignIn],
) -> Result<Vec<(String, Outcome)>, String> {
    let config = VisitConfig {
        sign_in,
        ..VisitConfig::default()
    };
    Ok(visit_with(base, paths, &config)?
        .into_iter()
        .map(|entry| (entry.path, entry.outcome))
        .collect())
}

/// A headless browser with one page, closed and its profile removed when it
/// is dropped.
struct Browser {
    child: Child,
    profile: PathBuf,
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    session: String,
    next_id: u64,
}

impl Browser {
    fn launch(executable: &Path) -> Result<Browser, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let profile = std::env::temp_dir().join(format!(
            "rahti-visit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(&profile)
            .map_err(|error| format!("cannot create a browser profile: {error}"))?;
        let child = Command::new(executable)
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-extensions",
                "--disable-background-networking",
                // Each development document holds an EventSource. Retaining
                // old documents can exhaust the local HTTP connection pool.
                "--disable-back-forward-cache",
                "--disable-renderer-backgrounding",
                "--disable-background-timer-throttling",
                "--mute-audio",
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
            .map_err(|error| format!("cannot start {}: {error}", executable.display()))?;

        // From here on, dropping the browser ends the process and removes
        // the profile, whatever fails.
        let mut pending = Pending {
            child: Some(child),
            profile: profile.clone(),
        };
        let port_file = profile.join("DevToolsActivePort");
        let started = Instant::now();
        let endpoint = loop {
            if let Ok(text) = std::fs::read_to_string(&port_file) {
                let mut lines = text.lines();
                if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                    break format!("ws://127.0.0.1:{}{}", port.trim(), path.trim());
                }
            }
            if started.elapsed() > START_TIMEOUT {
                return Err(format!(
                    "{} did not open its debugging port within {}s",
                    executable.display(),
                    START_TIMEOUT.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let (socket, _) = tungstenite::connect(endpoint.as_str())
            .map_err(|error| format!("cannot reach the browser: {error}"))?;
        if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
            stream
                .set_read_timeout(Some(Duration::from_millis(200)))
                .map_err(|error| format!("cannot reach the browser: {error}"))?;
        }
        let mut browser = Browser {
            child: pending.child.take().expect("the browser was started"),
            profile,
            socket,
            session: String::new(),
            next_id: 0,
        };
        let target = browser.command(
            "Target.createTarget",
            json!({ "url": "about:blank" }),
            false,
        )?;
        let attached = browser.command(
            "Target.attachToTarget",
            json!({ "targetId": target["targetId"], "flatten": true }),
            false,
        )?;
        browser.session = attached["sessionId"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        browser.command("Page.enable", json!({}), true)?;
        // Suppress the dev-session floating badge inside headless verification
        // visits so screenshots show only the application's own UI.
        browser.command(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": "window.__rahtiDevVisit = true;" }),
            true,
        )?;
        browser.command(
            "Emulation.setFocusEmulationEnabled",
            json!({ "enabled": true }),
            true,
        )?;
        Ok(browser)
    }

    fn set_viewport(&mut self, width: u32, height: u32) -> Result<(), String> {
        self.command(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": width,
                "height": height,
                "deviceScaleFactor": 1,
                "mobile": width <= 500,
            }),
            true,
        )?;
        Ok(())
    }

    /// Redeem a single-use local dev browser-session token so this ephemeral
    /// browser profile receives the user's approved `HttpOnly` session cookie.
    fn redeem_session(&mut self, base: &str, redeem_path: &str) -> Result<(), String> {
        self.load(&format!("{base}{redeem_path}"))
            .map_err(|why| format!("redeeming browser session failed: {why}"))?;
        let status = self
            .evaluate(
                "performance.getEntriesByType('navigation')[0]?.responseStatus ?? 0",
                Duration::from_secs(5),
            )
            .ok()
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        if status != 200 {
            return Err(format!(
                "redeeming browser session failed with HTTP {status}. Request approval again \
                 with `--browser-session`."
            ));
        }
        Ok(())
    }

    /// Capture a PNG screenshot of the currently painted page and write it
    /// under `dir`, returning the `.rahti/screenshots/<name>.png` path.
    fn capture_screenshot(
        &mut self,
        path: &str,
        dir: &Path,
        full_page: bool,
    ) -> Result<String, String> {
        // A page can refuse capture without blocking a normal paint check.
        let allowed = self.evaluate(
            r#"(() => {
                const blocked = root => !!root.querySelector("[data-rahti-no-screenshot]") ||
                    Array.from(root.querySelectorAll("*")).some(el => el.shadowRoot && blocked(el.shadowRoot));
                return !blocked(document);
            })()"#,
            LOAD_TIMEOUT,
        ).map_err(|_| "Could not verify screenshot permission. No image captured.")?;
        if allowed != true {
            return Err(
                "Page marked data-rahti-no-screenshot. Verify with --visit without --screenshot."
                    .into(),
            );
        }
        let reply = self.command_within(
            "Page.captureScreenshot",
            json!({
                "format": "png",
                "captureBeyondViewport": full_page,
            }),
            true,
            LOAD_TIMEOUT,
        )?;
        let encoded = reply["data"]
            .as_str()
            .ok_or("browser returned no screenshot data")?;
        let bytes = B64_STANDARD
            .decode(encoded)
            .map_err(|error| format!("invalid screenshot base64: {error}"))?;
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
        let filename = screenshot_filename(path);
        let target = dir.join(&filename);
        std::fs::write(&target, bytes)
            .map_err(|error| format!("cannot write {}: {error}", target.display()))?;
        Ok(format!(".rahti/screenshots/{filename}"))
    }

    /// Load `url`, wait for its load event and an animation frame, and leave
    /// it open for [`SETTLE`].
    fn open(&mut self, url: &str) -> Outcome {
        match self.load(url) {
            Ok(()) => {}
            Err(why) => return Outcome::Failed(why),
        }
        let frame = self.frame();
        let landed = self
            .evaluate(
                "location.pathname + location.search",
                Duration::from_secs(5),
            )
            .ok()
            .and_then(|value| value.as_str().map(str::to_string));
        let asked = url
            .split_once("://")
            .and_then(|(_, rest)| rest.find('/').map(|at| &rest[at..]))
            .unwrap_or("/");
        let status = self
            .evaluate(
                "performance.getEntriesByType('navigation')[0]?.responseStatus ?? 0",
                Duration::from_secs(5),
            )
            .ok()
            .and_then(|value| value.as_u64())
            .and_then(|code| u16::try_from(code).ok())
            .unwrap_or(0);
        // A page that sent the browser elsewhere, or answered with an error
        // status, was not the page asked for, whatever was painted.
        let outcome = match (frame, landed) {
            (Err(why), _) => return Outcome::Failed(why),
            (Ok(_), Some(landed)) if landed != asked => Outcome::Redirected(landed),
            (Ok(_), _) if status >= 400 => Outcome::Status(status),
            (Ok(Value::Bool(true)), _) => Outcome::Painted,
            (Ok(_), _) => Outcome::NoFrame,
        };
        let _ = self.evaluate(
            &format!(
                "new Promise((done) => setTimeout(() => done(true), {}))",
                SETTLE.as_millis()
            ),
            SETTLE + Duration::from_secs(5),
        );
        outcome
    }

    /// Whether an animation frame runs on the page within [`FRAME_TIMEOUT`].
    fn frame(&mut self) -> Result<Value, String> {
        self.evaluate(
            &format!(
                "new Promise((done) => {{ \
                   setTimeout(() => done(false), {}); \
                   requestAnimationFrame(() => requestAnimationFrame(() => done(true))); \
                 }})",
                FRAME_TIMEOUT.as_millis()
            ),
            FRAME_TIMEOUT + Duration::from_secs(5),
        )
    }

    /// Show the page in the colour scheme this machine does not use, for the
    /// development client to measure its text there too, and go back. Text
    /// that vanishes in one scheme is otherwise seen only by a reader who
    /// uses it. A browser that refuses has still painted the page.
    fn show_other_scheme(&mut self) {
        let other = match self.evaluate(
            "matchMedia('(prefers-color-scheme: dark)').matches",
            Duration::from_secs(5),
        ) {
            Ok(Value::Bool(true)) => "light",
            Ok(_) => "dark",
            Err(_) => return,
        };
        let shown = self.command(
            "Emulation.setEmulatedMedia",
            json!({ "features": [{ "name": "prefers-color-scheme", "value": other }] }),
            true,
        );
        if shown.is_ok() {
            let _ = self.evaluate(
                &format!(
                    "new Promise((done) => setTimeout(() => done(true), {}))",
                    OTHER_SCHEME.as_millis()
                ),
                OTHER_SCHEME + Duration::from_secs(5),
            );
        }
        let _ = self.command(
            "Emulation.setEmulatedMedia",
            json!({ "features": [] }),
            true,
        );
    }

    // Confirm the final location and the direct response after the page has settled.
    fn direct_load(&mut self, url: &str) -> bool {
        let expected = serde_json::to_string(url).unwrap();
        let expression = format!(
            "(() => {{ const n = performance.getEntriesByType('navigation')[0]; \
             return location.href === new URL({expected}).href && n?.redirectCount === 0 \
             && n.responseStatus >= 200 && n.responseStatus < 300; }})()"
        );
        self.evaluate(&expression, Duration::from_secs(5)).ok() == Some(Value::Bool(true))
    }

    /// Open the sign-in page and call its rpc. Only the rpc's name, the path
    /// and an HTTP status ever leave this function: never the values.
    fn sign_in(&mut self, base: &str, step: &SignIn) -> Result<(), String> {
        let SignIn { path, rpc, args } = step;
        self.load(&format!("{base}{path}"))
            .map_err(|why| format!("signing in: {path} did not load: {why}"))?;
        if self
            .evaluate(
                &format!(
                    "location.origin === new URL({}).origin",
                    serde_json::to_string(base).unwrap()
                ),
                Duration::from_secs(5),
            )
            .ok()
            != Some(Value::Bool(true))
        {
            return Err(
                "Sign-in page did not stay on the local server. No test values were sent.".into(),
            );
        }
        // Left before its first frame, this page would be reported as one
        // nobody saw, by the command that is asked to see it.
        let _ = self.frame();
        let name = serde_json::to_string(rpc).unwrap_or_default();
        // -1: the call threw without an HTTP status, as when the page has no
        // `pp` or no such rpc.
        let expression = format!(
            "(async () => {{ try {{ await pp.rpc({name}, {args}); return 0; }} \
               catch (failure) {{ return typeof failure?.status === 'number' ? failure.status : -1; }} }})()"
        );
        let answered = self
            .evaluate(&expression, LOAD_TIMEOUT)
            .map_err(|_| format!("signing in: `{rpc}` on {path} did not answer"))?;
        match answered.as_i64() {
            Some(0) => Ok(()),
            Some(status) if status > 0 => {
                let next = match status {
                    400 | 422 => {
                        "Inspect the RPC payload schema and required fields with cargo rahti inspect rpc."
                    }
                    401 => {
                        "Verify that the test account is seeded in this server's database. Use --browser-session with approval if no seed is available."
                    }
                    403 => {
                        "Check the test account's access and the sign-in flow. Use --browser-session for approved multi-step access."
                    }
                    429 => "Wait for the rate limit to reset before another test.",
                    500..=599 => "Inspect cargo rahti diagnose for server and database failures.",
                    _ => "Check the local sign-in path and RPC contract.",
                };
                Err(format!(
                    "signing in failed: `{rpc}` on {path} answered HTTP {status}, so no page was visited. {next}"
                ))
            }
            _ => Err(format!(
                "signing in failed: `{rpc}` on {path} could not be called, so no page was \
                 visited. Is `{rpc}` an `#[rpc]` of that page?"
            )),
        }
    }

    fn open_blank(&mut self) -> Result<(), String> {
        self.load("about:blank")
    }

    fn load(&mut self, url: &str) -> Result<(), String> {
        let navigated = self.command("Page.navigate", json!({ "url": url }), true)?;
        if let Some(error) = navigated["errorText"]
            .as_str()
            .filter(|text| !text.is_empty())
        {
            return Err(error.to_string());
        }
        self.wait_for_event("Page.loadEventFired", LOAD_TIMEOUT)
            .map_err(|_| format!("did not finish loading within {}s", LOAD_TIMEOUT.as_secs()))
    }

    fn evaluate(&mut self, expression: &str, timeout: Duration) -> Result<Value, String> {
        let result = self.command_within(
            "Runtime.evaluate",
            json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
            true,
            timeout,
        )?;
        if let Some(details) = result.get("exceptionDetails") {
            return Err(details["text"]
                .as_str()
                .unwrap_or("a script failed")
                .to_string());
        }
        Ok(result["result"]["value"].clone())
    }

    fn command(&mut self, method: &str, params: Value, in_page: bool) -> Result<Value, String> {
        self.command_within(method, params, in_page, START_TIMEOUT)
    }

    fn command_within(
        &mut self,
        method: &str,
        params: Value,
        in_page: bool,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if in_page {
            message["sessionId"] = json!(self.session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .map_err(|error| format!("the browser stopped answering: {error}"))?;
        let deadline = Instant::now() + timeout;
        loop {
            let Some(reply) = self.receive(deadline)? else {
                return Err(format!("the browser did not answer {method}"));
            };
            if reply["id"] == id {
                if let Some(error) = reply.get("error") {
                    return Err(format!("{method}: {}", error["message"]));
                }
                return Ok(reply["result"].clone());
            }
        }
    }

    fn wait_for_event(&mut self, method: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.receive(deadline)? {
                Some(event) if event["method"] == method => return Ok(()),
                Some(_) => {}
                None => return Err(format!("no {method}")),
            }
        }
    }

    /// The next message from the browser, or `None` once `deadline` passes.
    fn receive(&mut self, deadline: Instant) -> Result<Option<Value>, String> {
        loop {
            if Instant::now() > deadline {
                return Ok(None);
            }
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    return Ok(serde_json::from_str(text.as_str()).ok());
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(error) => return Err(format!("the browser stopped answering: {error}")),
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.command("Browser.close", json!({}), false);
        end(&mut self.child, &self.profile);
    }
}

/// A browser started and not yet connected to: ended, and its profile
/// removed, if connecting fails.
struct Pending {
    child: Option<Child>,
    profile: PathBuf,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            end(child, &self.profile);
        }
    }
}

/// End the browser this visit started, and remove its profile.
fn end(child: &mut Child, profile: &Path) {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Ok(None) = child.try_wait() {
        let _ = child.kill();
        let _ = child.wait();
    }
    // The browser lets go of its profile a moment after it exits.
    for _ in 0..20 {
        if std::fs::remove_dir_all(profile).is_ok() || !profile.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
#[path = "tests/visit.rs"]
mod tests;
