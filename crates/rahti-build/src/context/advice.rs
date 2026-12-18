//! Rank static task candidates and enforce explicit budgets without invoking the application.
use super::{array, route, verification};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};

pub fn task(root: &Path, m: &Value, query: &str) -> Result<Value, String> {
    let report = verification(root, m, None)?;
    rank(report, query)
}

pub(super) fn rank(mut report: Value, query: &str) -> Result<Value, String> {
    let words = |s: &str| {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect::<BTreeSet<_>>()
    };
    if query.len() > 512 {
        return Err("Use at most 512 bytes of route or symbol keywords.".into());
    }
    let terms = words(query);
    if terms.is_empty() {
        return Err("Supply route, table or callable keywords.".into());
    }
    let mut matches = Vec::new();
    for row in array(&report, "routes") {
        let mut symbols = Vec::new();
        for key in ["pattern", "file"] {
            symbols.push(&row[key]);
        }
        for key in ["rpcs", "sockets", "components", "tables"] {
            for item in array(row, key) {
                symbols.push(&item["name"]);
                symbols.push(&item["file"]);
            }
        }
        let tokens: BTreeSet<_> = symbols
            .into_iter()
            .filter_map(Value::as_str)
            .flat_map(words)
            .collect();
        let score = tokens.intersection(&terms).count();
        if score > 0 {
            let mut result = row.clone();
            result["matchedTerms"] = json!(score);
            matches.push(result);
        }
    }
    matches.sort_by_key(|v| std::cmp::Reverse(v["matchedTerms"].as_u64()));
    report["totalMatches"] = json!(matches.len());
    matches.truncate(8);
    report["routes"] = json!(matches);
    for key in ["verification", "jobs", "edges", "target"] {
        report.as_object_mut().unwrap().remove(key);
    }
    Ok(report)
}

pub fn budget(root: &Path, m: &Value, args: &[&str]) -> Result<Value, String> {
    if crate::dev_server::manifest_stale(root) {
        return Err("Refresh the manifest with cargo check.".into());
    }
    evaluate(m, &crate::dev_server::status(root), args)
}

pub(super) fn evaluate(m: &Value, status: &Value, args: &[&str]) -> Result<Value, String> {
    let [path, mode, limits @ ..] = args else {
        return Err("Supply a route pattern, mode and limits.".into());
    };
    if status["running"] != true || status["stale"] != false {
        return Err("Restart the development server and measure the operation.".into());
    }
    let view = route(m, path, status)?;
    if view["route"]["url"] != *path || limits.is_empty() {
        return Err("Use the exact manifest pattern and at least one limit.".into());
    }
    let sample = array(&view["database"], "samples")
        .iter()
        .find(|s| s["mode"] == *mode)
        .map(|s| &s["last"]);
    let page = array(&view, "performance")
        .iter()
        .find(|p| p["mode"] == *mode);
    let mut seen = BTreeSet::new();
    let mut results = vec![];
    for limit in limits {
        let (name, value) = limit.split_once('=').ok_or("Expected metric=maximum.")?;
        if !seen.insert(name) {
            return Err("Duplicate metric.".into());
        }
        let max = value
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite() && *x >= 0.)
            .ok_or("Use a finite nonnegative maximum.")?;
        let source = match name {
            "lastMs" | "medianMs" | "lastBytes" => page,
            "queries" | "failures" | "duplicateReads" | "maxDistinctReads" | "sumMs"
            | "slowestMs" | "returnedRows" | "elapsedMs" => sample.filter(|s| {
                s["httpStatus"]
                    .as_u64()
                    .is_some_and(|c| (200..300).contains(&c))
                    && s["truncated"] != true
            }),
            _ => return Err("Unknown metric. See cargo rahti budget --help.".into()),
        };
        let actual = source.and_then(|s| s[name].as_f64());
        results.push(json!({"metric":name,"maximum":max,"actual":actual,"ok":actual.is_some_and(|n|n<=max),
            "reason":match actual {None=>"missing, incomplete or unsuccessful sample",Some(n) if n>max=>"over budget",_=>"within budget"}}));
    }
    Ok(
        json!({"pattern":path,"mode":mode,"boot":status["boot"],"ok":results.iter().all(|r|r["ok"]==true),"checks":results}),
    )
}
