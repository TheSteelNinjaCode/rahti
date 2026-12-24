//! Explicit local exercises in a fresh browser. Never run as part of check.
#[path = "server_memory.rs"]
mod server_memory;
#[path = "trace.rs"]
mod trace;
use super::{Browser, Outcome, SignIn, find_browser};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use trace::Trace;

fn bounded(raw: &str, flag: &str, max: u64) -> Result<u64, String> {
    raw.parse::<u64>()
        .ok()
        .filter(|v| (1..=max).contains(v))
        .ok_or_else(|| format!("{flag} needs a whole number from 1 to {max}"))
}

fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['\\', '#', '?'])
        && !path.chars().any(char::is_control)
}

fn steps(input: &Value) -> Result<(), String> {
    let items = input
        .as_array()
        .filter(|v| v.len() <= 100)
        .ok_or("steps must be an array of at most 100 actions")?;
    for (i, step) in items.iter().enumerate() {
        let fields = step.as_object().map(|obj| obj.len());
        if !(fields == Some(1)
            && (step["click"].as_str().is_some_and(|v| !v.is_empty())
                || step["navigate"].as_str().is_some_and(valid_path)
                || step["waitPath"].as_str().is_some_and(valid_path))
            || fields == Some(2)
                && step["selector"].as_str().is_some_and(|v| !v.is_empty())
                && step["text"].as_str().is_some_and(|v| !v.is_empty()))
        {
            return Err(format!(
                "Step {} needs click, local navigate or waitPath, or selector and text",
                i + 1
            ));
        }
    }
    Ok(())
}

fn parse(command: &str, words: &[&str]) -> Result<Vec<Value>, String> {
    let mut spec = json!({"path":"/","clients":1,"count":1,"replies":1,"args":{},"timeout":10000,"cycles":1,"steps":[]});
    let flags = match (command, words) {
        ("stress", [kind @ ("rpc" | "socket"), name, flags @ ..]) => {
            spec["kind"] = json!(kind);
            spec["name"] = json!(name);
            flags
        }
        ("profile", [path, flags @ ..]) => {
            spec["kind"] = json!("journey");
            spec["path"] = json!(path);
            flags
        }
        ("test", ["--journeys", file, options @ ..]) => {
            let mut seen = std::collections::BTreeSet::new();
            if options.iter().any(|o| {
                !matches!(*o, "--trace" | "--repro" | "--share" | "--minimize") || !seen.insert(*o)
            }) {
                return Err(crate::help_for(command));
            }
            let source =
                std::fs::read(file).map_err(|e| format!("Cannot read journey file: {e}"))?;
            let mut cases: Vec<Value> = serde_json::from_slice(&source)
                .map_err(|e| format!("Invalid journey JSON at {}:{}", e.line(), e.column()))?;
            if cases.is_empty() || cases.len() > 50 {
                return Err("Supply 1 to 50 journeys".into());
            }
            for case in &mut cases {
                if !case["path"].as_str().is_some_and(valid_path)
                    || !case.as_object().is_some_and(|o| o.len() == 2)
                {
                    return Err("Each journey takes path and steps. Use a local /path.".into());
                }
                steps(&case["steps"])?;
                if !case["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["text"].is_string())
                {
                    return Err("Each journey needs a text assertion".into());
                }
                case["trace"] = json!(options.contains(&"--trace"));
                case["share"] = json!(seen.contains("--share"));
                case["minimize"] = json!(seen.contains("--minimize"));
                case["repro"] = json!(seen.contains("--repro") || seen.contains("--minimize"));
                case["kind"] = json!("journey");
                case["cycles"] = json!(1);
                case["timeout"] = json!(10000);
            }
            return Ok(cases);
        }
        _ => return Err(crate::help_for(command)),
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut flags = flags.iter();
    while let Some(&flag) = flags.next() {
        if !seen.insert(flag) && flag != "--sign-in" {
            return Err(format!("Duplicate {flag}"));
        }
        if flag == "--browser-session" && command == "profile" {
            spec["browserSession"] = json!(true);
            continue;
        }
        if flag == "--share" {
            spec["share"] = json!(true);
            continue;
        }
        if flag == "--server" {
            spec["server"] = json!(true);
            continue;
        }
        if flag == "--repro" {
            spec["repro"] = json!(true);
            continue;
        }
        if flag == "--trace" {
            spec["trace"] = json!(true);
            continue;
        }
        if flag == "--sign-in" && command == "profile" {
            let (Some(path), Some(rpc), Some(args)) = (flags.next(), flags.next(), flags.next())
            else {
                return Err("--sign-in needs a path, an rpc and its JSON values".into());
            };
            // Never repeat the values: they are an account's.
            let args: Value = serde_json::from_str(args)
                .ok()
                .filter(Value::is_object)
                .ok_or("--sign-in takes the rpc's values as a JSON object")?;
            if !valid_path(path) {
                return Err("--sign-in needs a local /path".into());
            }
            let step = json!({"path":path,"rpc":rpc,"args":args});
            match spec["signIn"].as_array_mut() {
                Some(steps) => steps.push(step),
                None => spec["signIn"] = json!([step]),
            }
            continue;
        }
        let raw = flags
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?;
        let value =
            || serde_json::from_str::<Value>(raw).map_err(|_| format!("Invalid JSON for {flag}"));
        match flag {
            "--timeout-ms" => spec["timeout"] = json!(bounded(raw, flag, 60000)?),
            "--cycles" if command == "profile" => spec["cycles"] = json!(bounded(raw, flag, 50)?),
            "--db-delay" if command == "profile" => {
                spec["dbDelay"] = json!(bounded(raw, flag, 1000)?);
            }
            "--steps" if command == "profile" => {
                spec["steps"] = value()?;
                steps(&spec["steps"])?;
            }
            "--path" if command == "stress" => spec["path"] = json!(raw),
            "--clients" if command == "stress" => spec["clients"] = json!(bounded(raw, flag, 64)?),
            "--count" if command == "stress" => spec["count"] = json!(bounded(raw, flag, 10000)?),
            "--args" if command == "stress" => spec["args"] = value()?,
            "--expect" if command == "stress" => spec["expect"] = value()?,
            "--frame" if spec["kind"] == "socket" => spec["frame"] = value()?,
            "--replies" if spec["kind"] == "socket" => {
                spec["replies"] = json!(bounded(raw, flag, 256)?)
            }
            _ => {
                return Err(format!(
                    "Unexpected {flag}. Run cargo rahti {command} --help."
                ));
            }
        }
    }
    if !spec["path"].as_str().is_some_and(valid_path) {
        return Err("Give a local /path without query or fragment".into());
    }
    if spec["browserSession"] == true && spec["signIn"].is_array() {
        return Err("Use either --browser-session or --sign-in, not both".into());
    }
    if !spec["args"].is_object() {
        return Err("--args must be a JSON object".into());
    }
    if spec["kind"] == "socket" && spec.get("frame").is_none() {
        return Err("Supply --frame <json> for each send".into());
    }
    if ["clients", "count", "replies"]
        .iter()
        .map(|k| spec[*k].as_u64().unwrap())
        .product::<u64>()
        > 1_000_000
    {
        return Err("Limit the run to one million expected responses".into());
    }
    Ok(vec![spec])
}

// Each step runs in the current document. Never replay a click after
// losing its execution context. Only read-only path waits can be retried.
fn journey(browser: &mut Browser, spec: &Value, trace: &mut Option<Trace>) -> Value {
    use std::time::Instant;
    let start = Instant::now();
    let deadline = start + Duration::from_millis(spec["timeout"].as_u64().unwrap());
    let steps = spec["steps"].as_array().unwrap();
    let base = spec["base"].as_str().unwrap();
    for (index, step) in steps.iter().enumerate() {
        let fail = |reason: &str| json!({"ok":false,"step":index+1,"reason":reason,"elapsedMs":start.elapsed().as_millis()});
        if let Some(t) = trace {
            t.capture(
                browser,
                index + 1,
                deadline.saturating_duration_since(Instant::now()),
            );
        }
        let mut action = step.clone();
        if let Some(path) = step["navigate"].as_str() {
            let url = format!("{base}{path}");
            let Ok(reply) = browser.command_within(
                "Page.navigate",
                json!({"url":url}),
                true,
                deadline.saturating_duration_since(Instant::now()),
            ) else {
                return fail("Navigation failed");
            };
            if reply["errorText"].is_string() || reply["isDownload"] == true {
                return fail("Navigation failed");
            }
            if reply["loaderId"].is_string()
                && browser
                    .wait_for_event(
                        "Page.loadEventFired",
                        deadline.saturating_duration_since(Instant::now()),
                    )
                    .is_err()
            {
                return fail("Navigation timed out");
            }
            action = json!({"waitPath":path});
        }
        let script = format!(
            "({})(JSON.parse({}))",
            include_str!("journey.js"),
            json!(json!({"base":base,"action":action}).to_string())
        );
        let mut pending = "Step timed out";
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return fail(pending);
            }
            match browser.evaluate(&script, left) {
                Ok(v) if v == "done" => break,
                Ok(v) if v == "pending" => pending = "Step timed out",
                Ok(v) if v == "Element missing" => pending = "Element missing",
                Ok(v) if v == "Text mismatch" => pending = "Text mismatch",
                Ok(v) if v == "Control disabled" => pending = "Control disabled",
                Ok(v) => return fail(v.as_str().unwrap_or("Step failed")),
                Err(_) if action["waitPath"].is_string() => {}
                Err(_) => {
                    return fail(
                        "Document changed or stopped responding. Follow a navigation click with waitPath.",
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(25).min(left));
        }
    }
    json!({"ok":true,"steps":steps.len(),"elapsedMs":start.elapsed().as_millis()})
}

fn sample(browser: &mut Browser) -> Result<Value, String> {
    browser.command("HeapProfiler.collectGarbage", json!({}), true)?;
    let heap = browser.command("Runtime.getHeapUsage", json!({}), true)?;
    let dom = browser.command("Memory.getDOMCounters", json!({}), true)?;
    Ok(
        json!({"heapBytes":heap["usedSize"],"nodes":dom["nodes"],"listeners":dom["jsEventListeners"]}),
    )
}

/// The development server with its database further away, put back however
/// the exercise ends.
struct Far(Option<rahti_build::dev_server::ServerInfo>);
impl Far {
    fn away(ms: u64) -> Result<Self, String> {
        let info = rahti_build::dev_server::read_info(Path::new("."))
            .ok_or("Run cargo rahti restart first.")?;
        rahti_build::dev_server::simulate_delay(&info, ms)?;
        Ok(Far(Some(info)))
    }
    fn back(mut self) -> Result<Value, String> {
        match self.0.take() {
            Some(info) => rahti_build::dev_server::simulate_delay(&info, 0),
            None => Ok(Value::Null),
        }
    }
}
impl Drop for Far {
    fn drop(&mut self) {
        if let Some(info) = &self.0 {
            let _ = rahti_build::dev_server::simulate_delay(info, 0);
        }
    }
}

/// What the distance cost each request, slowest first.
fn distance(ran: &Value, delay: u64) -> Value {
    let round = |ms: f64| (ms * 10.).round() / 10.;
    let mut requests: Vec<Value> = ran["samples"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let sample = &item["sample"];
            let far = &sample["simulated"];
            let elapsed = sample["elapsedMs"].as_f64().unwrap_or(0.);
            let waited = far["waitedMs"].as_f64().unwrap_or(0.);
            json!({"route":item["route"],"mode":item["mode"],"queries":sample["queries"],
                "trips":far["trips"].as_u64().unwrap_or(0),"inARow":far["inARow"].as_u64().unwrap_or(0),
                "elapsedMs":round(elapsed),"withoutDelayMs":round((elapsed - waited).max(0.))})
        })
        .collect();
    requests.sort_by(|a, b| {
        b["elapsedMs"]
            .as_f64()
            .unwrap_or(0.)
            .total_cmp(&a["elapsedMs"].as_f64().unwrap_or(0.))
    });
    let sum = |key: &str| requests.iter().filter_map(|r| r[key].as_u64()).sum::<u64>();
    let next = if ran["instrumented"] != true {
        "src/db.rs does not report its queries: add the metric callback and the simulated trip from database.md, then restart."
    } else if sum("queries") > 0 && sum("trips") == 0 {
        "No query passed through the delay: add rahti::database_metrics::simulated_trip() to the pool in src/db.rs as database.md shows, then restart."
    } else if sum("trips") == 0 {
        "Nothing asked the database. A cache may have answered: wait for it to expire, or restart, and profile again."
    } else if requests.iter().any(|r| r["inARow"].as_u64() > Some(2)) {
        "Lower inARow: send reads that need nothing of each other with tokio::try_join!. cargo rahti context <path> names them."
    } else {
        "Few trips wait for each other. What is left is the work of each query and the page."
    };
    json!({"delayMs":delay,"requests":requests,"next":next})
}

fn exercise(base: &str, mut spec: Value, profile: bool, status: &Value) -> Result<Value, String> {
    let executable = find_browser().ok_or("Install Chrome or Edge or set RAHTI_BROWSER")?;
    let mut browser = Browser::launch(&executable)?;
    let mut trace = if spec["trace"] == true && spec["kind"] == "journey" {
        Some(Trace::install(&mut browser, base)?)
    } else {
        None
    };
    let path = spec["path"].as_str().unwrap().to_owned();
    let account = spec.as_object_mut().unwrap().remove("signIn");
    for step in account.iter().filter_map(Value::as_array).flatten() {
        let text = |key: &str| step[key].as_str().unwrap_or_default().to_string();
        browser.sign_in(
            base,
            &SignIn {
                path: text("path"),
                rpc: text("rpc"),
                args: step["args"].to_string(),
            },
        )?;
    }
    if spec["browserSession"] == true {
        let info = rahti_build::dev_server::read_info(Path::new("."))
            .ok_or("Run cargo rahti restart first.")?;
        let redeem = crate::dev_server::obtain_browser_session(
            &info,
            std::slice::from_ref(&path),
            60,
            true,
        )?;
        browser.redeem_session(base, &redeem)?;
    }
    // From here, so the first load is measured before any cache is warm.
    let far = spec["dbDelay"].as_u64().map(Far::away).transpose()?;
    if !matches!(browser.open(&format!("{base}{path}")), Outcome::Painted) {
        return Ok(
            json!({"path":path,"kind":if profile {"profile"} else {spec["kind"].as_str().unwrap()},
            "name":spec["name"],"ok":false,"runs":[{"ok":false,"step":0,"reason":"Requested page did not paint"}]}),
        );
    }
    spec["base"] = json!(base);
    let timeout = Duration::from_millis(spec["timeout"].as_u64().unwrap() + 5000);
    let script = format!(
        "({})(JSON.parse({}))",
        include_str!("probe.js"),
        json!(spec.to_string())
    );
    let server = spec["server"] == true;
    let mut server_samples = Vec::new();
    let mut samples = Vec::new();
    let mut runs = Vec::new();
    if profile {
        browser.evaluate(
            "window.pp?.enablePerf?.(); window.pp?.resetPerfStats?.(); true",
            timeout,
        )?;
        samples.push(sample(&mut browser)?);
    }
    if server {
        server_samples.push(server_memory::sample(status)?);
    }
    for _ in 0..spec["cycles"].as_u64().unwrap() {
        let outcome = if spec["kind"] == "journey" {
            journey(&mut browser, &spec, &mut trace)
        } else {
            browser.evaluate(&script, timeout)?
        };
        let passed = outcome["ok"] == true;
        runs.push(outcome);
        if server {
            server_samples.push(server_memory::sample(status)?);
        }
        if !passed {
            break;
        }
        if profile {
            browser.evaluate("new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))",timeout)?;
            samples.push(sample(&mut browser)?);
        }
    }
    let kind = if profile {
        "profile"
    } else {
        spec["kind"].as_str().unwrap()
    };
    let mut report = json!({"path":path,"kind":kind,"name":spec["name"],
        "ok":runs.iter().all(|r|r["ok"]==true),"runs":runs});
    if profile {
        report["samples"] = json!(samples);
        report["renders"] = browser.evaluate("window.pp?.getPerfStats?.() ?? null", timeout)?;
    }
    if let Some(far) = far {
        report["database"] = distance(&far.back()?, spec["dbDelay"].as_u64().unwrap_or(0));
    }
    if server {
        report["server"] = json!({"pid":status["pid"],"boot":status["boot"],"survivors":server_memory::survivors(&server_samples),"samples":server_samples});
    }
    if let Some(mut t) = trace {
        t.capture(&mut browser, 0, timeout);
        let manifest = std::fs::read(".rahti/manifest.json")
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null);
        report["trace"] = t.report(&manifest);
        let current = rahti_build::dev_server::status(std::path::Path::new("."));
        if current["boot"].is_string()
            && current["boot"] == status["boot"]
            && current["stale"] == false
        {
            trace::correlate(&mut report["trace"], &current["database"]);
        }
    }
    Ok(report)
}

fn diagnose(report: &Value) -> Value {
    let failure = report["runs"]
        .as_array()
        .and_then(|r| r.last())
        .unwrap_or(&Value::Null);
    let reason = failure["reason"].as_str().unwrap_or_default();
    let mut statuses: Vec<_> = failure["statuses"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .filter_map(|k| k.parse::<u64>().ok())
        .collect();
    let mut evidence = Value::Null;
    // Step numbers restart on each cycle. Avoid attributing a failure to a
    // request from an earlier cycle when the recorder cannot distinguish them.
    if report["runs"]
        .as_array()
        .is_some_and(|runs| runs.len() == 1)
        && matches!(
            reason,
            "Text mismatch" | "Element missing" | "Step timed out" | "Control disabled"
        )
        && let Some(doc) = report["trace"]["documents"]
            .as_array()
            .and_then(|d| d.last())
        && let Some(request) = doc["requests"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|r| {
                r["step"]
                    .as_u64()
                    .zip(failure["step"].as_u64())
                    .is_some_and(|(a, b)| a <= b && b - a <= 1)
                    && (r["failed"] == true || r["status"].as_u64().is_some_and(|s| s >= 400))
            })
    {
        statuses.push(request["status"].as_u64().unwrap_or(0));
        evidence = json!({"method":request["method"],"rpc":request["rpc"],"step":request["step"]});
    }
    let (category, next) = match statuses.as_slice() {
        [401 | 403] => (
            "access",
            "Check the test session, authorization and CSRF policy.",
        ),
        [422] => (
            "validation",
            "Check the RPC payload against validation rules.",
        ),
        [429] => ("rateLimit", "Check the client budget and concurrency."),
        [500..=599] => ("server", "Match the request ID to server diagnostics."),
        [0] => ("transport", "Check connectivity and cancellation."),
        [_, ..] => (
            "http",
            "Inspect the response statuses and handler contract.",
        ),
        [] => match reason {
            "Text mismatch" | "Unexpected response" => (
                "assertion",
                "Compare the expected result with the handler and binding reads.",
            ),
            "Invalid selector" | "Element missing" | "Control disabled" => (
                "control",
                "Check the selector, rendered branch and enabled state.",
            ),
            "Requested page did not paint" | "Navigation failed" | "Navigation timed out" => {
                ("navigation", "Check route status and browser diagnostics.")
            }
            _ if report["kind"] == "socket" => {
                ("socket", "Check frame types, reply count and close codes.")
            }
            _ => (
                "unknown",
                "Inspect the failed step and current boot diagnostics.",
            ),
        },
    };
    json!({"category":category,"next":next,"statuses":statuses,"candidateRpc":evidence,"reason":reason})
}

fn fingerprint(report: &Value) -> Value {
    let runs = report["runs"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let failure = runs.last().unwrap_or(&Value::Null);
    json!({"cycle":runs.len(),"step":failure["step"],"reason":failure["reason"],
        "statuses":failure["statuses"].as_object().map(|map|map.keys().collect::<Vec<_>>())})
}

// Never retry a side effect implicitly. Replaying a failed case is an
// explicit CLI option. A successful second attempt cannot erase the first.
fn reproduce(
    spec: &Value,
    mut attempt: impl FnMut() -> Result<Value, String>,
) -> Result<Value, String> {
    let mut result = attempt()?;
    if spec["repro"] == true && result["ok"] == false {
        let first = fingerprint(&result);
        result["reproduction"] = match attempt() {
            Ok(replay) => {
                let outcome = if replay["ok"] == true {
                    "passedOnReplay"
                } else if fingerprint(&replay) == first {
                    "reproduced"
                } else {
                    "differentFailure"
                };
                json!({"outcome":outcome,"firstFailure":first,"replay":replay})
            }
            Err(_) => json!({"outcome":"replayUnavailable","firstFailure":first}),
        };
    }
    Ok(result)
}

// Preserve the failing action, its failure reason and the case's initial path.
// The returned one-based indices refer to the user's file, never copied inputs.
fn minimize(
    spec: &Value,
    result: &Value,
    mut attempt: impl FnMut(Value) -> Result<Value, String>,
) -> Value {
    let failure = &result["runs"][0];
    let steps = spec["steps"].as_array().unwrap();
    let Some(end) = failure["step"]
        .as_u64()
        .map(|n| n as usize)
        .filter(|n| *n > 0 && *n <= steps.len())
    else {
        return Value::Null;
    };
    let mut kept: Vec<_> = (0..end).collect();
    let mut trials = 0;
    let mut width = end - 1;
    let mut unavailable = false;
    let mut tried = std::collections::BTreeSet::new();
    // Restart on the smaller prefix after success. Round odd widths up
    // and never spend a replay on an identical set of original actions.
    while width > 0 && trials < 8 && !unavailable {
        let mut at = 0;
        while at + 1 < kept.len() && trials < 8 {
            let stop = (at + width).min(kept.len() - 1);
            let mut candidate = kept.clone();
            candidate.drain(at..stop);
            if !tried.insert(candidate.clone()) {
                at = stop;
                continue;
            }
            let mut input = spec.clone();
            input["steps"] = Value::Array(candidate.iter().map(|&i| steps[i].clone()).collect());
            trials += 1;
            let Ok(report) = attempt(input) else {
                unavailable = true;
                break;
            };
            let last = &report["runs"][0];
            if report["ok"] == false
                && last["step"] == candidate.len()
                && last["reason"] == failure["reason"]
            {
                kept = candidate;
                width = width.min(kept.len() - 1);
                at = 0;
            } else {
                at = stop;
            }
        }
        width = if width <= 1 { 0 } else { width.div_ceil(2) };
    }
    json!({"keepSteps":kept.iter().map(|n|n+1).collect::<Vec<_>>(),"attempts":trials,
        "budgetReached":trials==8,"unavailable":unavailable,"originalSteps":steps.len()})
}

pub(crate) fn run(command: &str, args: &[&str]) -> Result<(), String> {
    let cases = parse(command, args)?;
    let root = Path::new(".");
    let status = rahti_build::dev_server::status(root);
    let base = status["url"]
        .as_str()
        .filter(|_| {
            status["running"] == true && status["stale"] == false && status["build"].is_null()
        })
        .ok_or("Run cargo rahti restart for a current development server first.")?
        .trim_end_matches('/');
    if !super::is_local(base)
        || base.contains(['@', '\\', '?', '#'])
        || !base.starts_with("http://")
        || base[7..].contains('/')
    {
        return Err("These tests run only on the local development server".into());
    }
    let share = cases[0]["share"] == true;
    let mut results = Vec::new();
    for spec in cases {
        if command == "stress" {
            let manifest = std::fs::read(".rahti/manifest.json").map_err(|e| e.to_string())?;
            let m = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
            let view = rahti_build::context::route(&m, spec["path"].as_str().unwrap(), &status)?;
            let key = if spec["kind"] == "rpc" {
                "rpcs"
            } else {
                "sockets"
            };
            let mut contracts = view[key]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["name"] == spec["name"]);
            let contract = contracts
                .next()
                .ok_or("No matching contract for this route. Check cargo rahti context <path>.")?;
            if contracts.next().is_some() {
                return Err(
                    "Ambiguous handler on this route. Inspect the contract before running stress."
                        .into(),
                );
            }
            if contract["authRequired"] == true
                || contract["auth"] == true
                || contract["response"]["transport"] == "stream"
            {
                return Err(
                    "Use a public, single-response RPC or a public socket in a test application."
                        .into(),
                );
            }
        }
        let mut result = reproduce(&spec, || {
            exercise(base, spec.clone(), command == "profile", &status)
        })?;
        if spec["minimize"] == true && result["reproduction"]["outcome"] == "reproduced" {
            result["minimization"] = minimize(&spec, &result, |input| {
                exercise(base, input, false, &status)
            });
        }
        if result["ok"] == false {
            result["diagnosis"] = diagnose(&result);
        }
        if share {
            let mut workload = spec.clone();
            for key in ["share", "repro", "minimize", "signIn"] {
                workload.as_object_mut().unwrap().remove(key);
            }
            result["caseId"] = json!(rahti_build::sha256::hex(
                json!([command, workload]).to_string().as_bytes()
            ));
        }
        results.push(result);
    }
    let ok = results.iter().all(|r| r["ok"] == true);
    let mut report = json!({"ok":ok,"results":results});
    if share {
        match rahti_build::exercises::publish(root, &status, &report) {
            Ok(comparisons) => report["comparisons"] = comparisons,
            Err(error) => {
                println!("{report}");
                return Err(error);
            }
        }
    }
    println!("{report}");
    if !ok {
        return Err("Exercise failed. See the JSON result and cargo rahti status.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/probe.rs"]
mod tests;
