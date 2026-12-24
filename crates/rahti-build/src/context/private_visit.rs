//! Hints for a private visit. No RPC is executed and no argument values are read.
use super::{array, matching};
use serde_json::{Value, json};

fn policy<'a>(status: &'a Value, pattern: &Value) -> Option<&'a str> {
    if status["running"] != true || status["stale"] != false {
        return None;
    }
    array(status, "pagePolicies")
        .iter()
        .find(|p| p["pattern"] == *pattern)?["policy"]
        .as_str()
}

pub fn private_page(m: &Value, status: &Value, path: &str) -> bool {
    page_policy(m, status, path) == Some("private")
}

/// The auth policy of the page `path` opens, `private`, `sign-in` or
/// `public`: `None` when no page answers it, or the server that would know
/// is not running the current source.
pub fn page_policy<'a>(m: &Value, status: &'a Value, path: &str) -> Option<&'a str> {
    let entry = matching(m, path.split(['?', '#']).next().unwrap_or_default())?;
    (entry["kind"] == "page").then(|| policy(status, &entry["url"]))?
}

pub(super) fn guide(m: &Value, status: &Value, target: &str) -> Value {
    let mut candidates = vec![];
    for rpc in array(m, "rpcContracts") {
        let Some(name) = rpc["name"].as_str() else {
            continue;
        };
        if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || rpc["scope"] != "page"
            || rpc["authRequired"] != false
            || rpc["response"]["transport"] != "json"
            || !matches!(
                name.to_ascii_lowercase().as_str(),
                "sign_in" | "signin" | "login" | "log_in" | "authenticate"
            )
        {
            continue;
        }
        for url in array(rpc, "urls") {
            if !url.is_string() || policy(status, url) != Some("sign-in") {
                continue;
            }
            let Some(owner) = matching(m, url.as_str().unwrap()) else {
                continue;
            };
            if owner["kind"] != "page" || owner["file"] != rpc["file"] {
                continue;
            }
            candidates.push(json!({"path":url,"rpc":name,"file":rpc["file"],"line":rpc["line"],
              "payload":{"schemaStatus":rpc["payload"]["schemaStatus"],"typescript":rpc["payload"]["typescript"]}}));
        }
    }
    let concrete = |s: &str| {
        s.starts_with('/')
            && !s.starts_with("//")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-.".contains(&b))
    };
    let target = if concrete(target) {
        target
    } else {
        "<private-url>"
    };
    let mut step = "<sign-in-url> <rpc>".to_owned();
    if let [one] = candidates.as_slice()
        && let Some(path) = one["path"].as_str().filter(|p| concrete(p))
    {
        step = format!("{path} {}", one["rpc"].as_str().unwrap());
    }
    let mut next = format!(
        "On localhost use cargo rahti status --visit {target} --sign-in {step} '<json>' with a seeded test account only, or cargo rahti status --visit {target} --browser-session for an approved browser session. Use concrete URLs."
    );
    if let [one] = candidates.as_slice() {
        let path = one["path"].as_str().unwrap();
        let rpc = one["rpc"].as_str().unwrap();
        let shape = one["payload"]["typescript"]
            .as_str()
            .unwrap_or("inspect the RPC contract");
        next.push_str(&format!(
            " Check candidate {rpc} on {path} with payload {shape}."
        ));
    } else {
        next.push_str(" Inspect the sign-in page and its RPC contracts before choosing a step.");
    }
    json!({"code":"private-visit","next":next,"signInCandidates":candidates})
}

pub(crate) fn pending(m: &Value, status: &Value) -> Option<Value> {
    let routes = array(m, "routes");
    let mut missing = vec![];
    for page in routes {
        if page["kind"] != "page" || policy(status, &page["url"]) != Some("private") {
            continue;
        }
        let painted = array(&status["browser"], "routes").iter().any(|v| {
            v["animationFrame"] == true
                && v["route"]
                    .as_str()
                    .is_some_and(|path| matching(m, path) == Some(page))
        });
        if !painted {
            missing.push(&page["url"]);
        }
    }
    if missing.is_empty() {
        return None;
    }
    let mut note = guide(m, status, missing[0].as_str().unwrap_or_default());
    let names = missing
        .iter()
        .take(8)
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    note["message"] = json!(format!(
        "{} private page pattern(s) lack a current paint, including {names}.",
        missing.len()
    ));
    note["routes"] = json!(missing);
    Some(note)
}
