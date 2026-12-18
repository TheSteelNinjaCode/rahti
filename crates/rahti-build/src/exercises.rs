//! A bounded, explicitly shared exercise summary for local agent queries.
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX: u64 = 256 * 1024;
fn directory(root: &Path) -> Result<PathBuf, String> {
    let dir = root
        .canonicalize()
        .map_err(|e| e.to_string())?
        .join(".rahti");
    if !dir.canonicalize().is_ok_and(|p| p == dir) {
        return Err("Expected a local .rahti directory".into());
    }
    Ok(dir)
}
fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn summary(case: &Value) -> Value {
    let docs = list(&case["trace"], "documents");
    let total = |key: &str| {
        docs.iter()
            .map(|d| d[key].as_u64().unwrap_or(0))
            .sum::<u64>()
    };
    let links = docs
        .iter()
        .flat_map(|d| list(d, "events"))
        .map(|e| list(e, "responseReads").len())
        .sum::<usize>();
    let runs = list(case, "runs");
    let last = runs.last().unwrap_or(&Value::Null);
    let samples = list(&case["server"], "samples");
    let memory = samples.last().unwrap_or(&Value::Null);
    let browser = list(case, "samples").last().unwrap_or(&Value::Null);
    json!({"caseId":case["caseId"],"cause":case["diagnosis"]["category"],
        "heapBytes":browser["heapBytes"],"nodes":browser["nodes"],"listeners":browser["listeners"],
        "rpcP99Ms":last["rpcP99Ms"],
        "path":case["path"],"kind":case["kind"],"name":case["name"],"ok":case["ok"],
        "cycles":runs.len(),"step":last["step"],"reason":last["reason"],"elapsedMs":last["elapsedMs"],
        "completed":last["completed"],"expected":last["expected"],
        "reproduction":case["reproduction"]["outcome"],"keepSteps":case["minimization"]["keepSteps"],
        "trace":if docs.is_empty(){Value::Null}else{json!({"rpcCount":total("rpcCount"),"possibleRefetches":total("possibleRefetches"),"linkedRpcs":case["trace"]["linkedRpcs"],
            "omittedRequests":total("omittedRequests"),"dropped":total("dropped"),"objectLinks":links,
            "missedSnapshots":case["trace"]["missedSnapshots"]})},
        "residentBytes":memory["residentBytes"],"allocationMisses":memory["allocations"]["missed"],
        "survivorCount":case["server"]["survivors"].as_array().map(Vec::len)})
}

fn compare(case: &Value, history: &[Value]) -> Value {
    let Some(id) = case["caseId"].as_str() else {
        return Value::Null;
    };
    for run in history {
        let mut matches = list(run, "cases").iter().filter(|c| c["caseId"] == id);
        let Some(old) = matches.next() else { continue };
        if matches.next().is_some() {
            continue;
        }
        let mut flags = Vec::new();
        if old["ok"] == true && case["ok"] == false {
            flags.push("failure");
        }
        let mut deltas = json!({});
        for (key, floor) in [
            ("elapsedMs", 100.),
            ("rpcP99Ms", 50.),
            ("heapBytes", 1048576.),
            ("residentBytes", 16777216.),
            ("nodes", 100.),
            ("listeners", 20.),
            ("survivorCount", 5.),
        ] {
            if let (Some(a), Some(b)) = (old[key].as_f64(), case[key].as_f64()) {
                deltas[key] = json!(b - a);
                if old["ok"] == true && case["ok"] == true && b - a >= floor && b >= a * 1.25 {
                    flags.push(key);
                }
            }
        }
        return json!({"baselineMs":run["recordedAtMs"],"previousOk":old["ok"],
            "previousReason":old["reason"],"previousStep":old["step"],"delta":deltas,"regressions":flags});
    }
    Value::Null
}

/// Only explicit local CLI exercises call this. No arguments, assertion values,
/// response data, request IDs, session info or browser trace bodies are saved.
pub fn publish(root: &Path, status: &Value, report: &Value) -> Result<Value, String> {
    let cases = list(report, "results").iter().map(summary).collect();
    let record = publish_cases(root, status, report["ok"].clone(), cases, false)?;
    Ok(json!(
        list(&record, "cases")
            .iter()
            .map(|c| &c["comparison"])
            .collect::<Vec<_>>()
    ))
}

const DATABASE: &str = "database-history.json";
const EXERCISE: &str = "exercise.json";

fn publish_cases(
    root: &Path,
    status: &Value,
    ok: Value,
    mut cases: Vec<Value>,
    database: bool,
) -> Result<Value, String> {
    let filename = if database { DATABASE } else { EXERCISE };
    let dir = directory(root)?;
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("exercise.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let mut history = Vec::new();
    if dir.join(filename).try_exists().map_err(|e| e.to_string())? {
        let mut prior = read(root, filename)?;
        let older = prior
            .as_object_mut()
            .unwrap()
            .remove("history")
            .unwrap_or_default();
        history.push(prior);
        history.extend(older.as_array().into_iter().flatten().take(10).cloned());
    }
    for case in &mut cases {
        if database {
            case["boot"] = status["boot"].clone();
        }
        case["comparison"] = if database {
            database_delta(case, &history)
        } else {
            compare(case, &history)
        };
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let mut record = json!({"version":1,"boot":status["boot"],"recordedAtMs":now.as_millis(),
        "ok":ok,"cases":cases,"history":history});
    let bytes = loop {
        let bytes = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
        if bytes.len() as u64 <= MAX {
            break bytes;
        }
        record["history"]
            .as_array_mut()
            .unwrap()
            .pop()
            .ok_or("Exercise summary exceeds 256 KiB")?;
    };
    let tmp = dir.join(format!(
        "exercise-{}-{}.tmp",
        std::process::id(),
        now.as_nanos()
    ));
    let mut file = fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
    let written = file.write_all(&bytes);
    drop(file);
    if let Err(e) = written.and_then(|_| fs::rename(&tmp, dir.join(filename))) {
        let _ = fs::remove_file(tmp);
        return Err(format!("Could not share exercise: {e}"));
    }
    Ok(record)
}

fn read(root: &Path, filename: &str) -> Result<Value, String> {
    let file = directory(root)?.join(filename);
    if !file.canonicalize().is_ok_and(|p| p == file) || !file.is_file() {
        if filename == DATABASE {
            return Err(
                "No local database history. Run cargo rahti db snapshot after a measured request."
                    .into(),
            );
        }
        return Err("No local exercise summary. Add --share to a browser exercise.".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(file)
        .and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX {
        return Err("Oversized exercise summary".into());
    }
    let v: Value = serde_json::from_slice(&bytes).map_err(|_| "Invalid exercise summary")?;
    if v["version"] != 1 || !v["cases"].is_array() || !v["boot"].is_string() {
        return Err("Invalid exercise summary".into());
    }
    Ok(v)
}

pub fn history(root: &Path) -> Result<Value, String> {
    let mut v = read(root, EXERCISE)?;
    let status = crate::dev_server::status(root);
    v["sameBoot"] = json!(status["running"] == true && status["boot"] == v["boot"]);
    v["sourceStale"] = status["stale"].clone();
    Ok(v)
}

pub fn latest(root: &Path) -> Result<Value, String> {
    let mut v = history(root)?;
    v.as_object_mut().unwrap().remove("history");
    Ok(v)
}

fn database_delta(case: &Value, history: &[Value]) -> Value {
    let Some(previous) = history.first() else {
        return Value::Null;
    };
    let Some(old) = list(previous, "cases").iter().find(|row| {
        ["backend", "route", "mode", "httpStatus"]
            .iter()
            .all(|&k| row[k] == case[k])
    }) else {
        return Value::Null;
    };
    if previous["boot"] == case["boot"] && old["samples"] == case["samples"] {
        return json!({"newSample":false});
    }
    let mut delta = json!({});
    for key in [
        "queries",
        "failures",
        "sumMs",
        "slowestMs",
        "duplicateReads",
        "maxDistinctReads",
        "returnedRows",
        "acquisitionMs",
        "transactionMs",
    ] {
        if let (Some(after), Some(before)) = (case[key].as_f64(), old[key].as_f64()) {
            delta[key] = json!(after - before);
        }
    }
    let increases: Vec<_> = ["queries", "failures", "duplicateReads"]
        .into_iter()
        .filter(|&key| delta[key].as_f64().is_some_and(|n| n > 0.))
        .collect();
    json!({"newSample":true,"baselineMs":previous["recordedAtMs"],"delta":delta,"increases":increases})
}

/// Capture only numeric summaries and registered operation names, never query text.
pub fn database_snapshot(root: &Path, save: bool) -> Result<Value, String> {
    let status = crate::dev_server::status(root);
    if status["running"] != true
        || status["stale"] != false
        || status["database"]["instrumented"] != true
    {
        return Err("Start a current development server with database metrics enabled.".into());
    }
    let manifest: Value = serde_json::from_slice(
        &fs::read(root.join(".rahti/manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let mut cases = Vec::new();
    for row in list(&status["database"], "samples") {
        let s = &row["last"];
        cases.push(json!({"backend":manifest["db"]["backend"],"route":row["route"],"mode":row["mode"],
            "samples":row["samples"],"httpStatus":s["httpStatus"],"queries":s["queries"],"failures":s["failures"],
            "sumMs":s["sumMs"],"slowestMs":s["slowestMs"],"duplicateReads":s["duplicateReads"],
            "maxDistinctReads":s["maxDistinctReads"],"truncated":s["truncated"],
            "returnedRows":s["returnedRows"],"acquisitionMs":s["acquisition"]["sumMs"],"transactionMs":s["transactions"]["sumMs"]}));
    }
    if cases.is_empty() {
        return Err("Exercise a route, RPC or job before measuring.".into());
    }
    if save {
        let mut record = publish_cases(root, &status, Value::Null, cases, true)?;
        record.as_object_mut().unwrap().remove("history");
        Ok(record)
    } else {
        let history = [read(root, DATABASE)?];
        for case in &mut cases {
            case["boot"] = status["boot"].clone();
            case["comparison"] = database_delta(case, &history);
        }
        Ok(json!({"cases":cases}))
    }
}

pub fn database_history(root: &Path) -> Result<Value, String> {
    read(root, DATABASE)
}

#[cfg(test)]
#[path = "tests/exercises.rs"]
mod tests;
