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
        "trace":if docs.is_empty(){Value::Null}else{json!({"rpcCount":total("rpcCount"),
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
    let dir = directory(root)?;
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("exercise.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let mut history = Vec::new();
    if dir
        .join("exercise.json")
        .try_exists()
        .map_err(|e| e.to_string())?
    {
        let mut prior = read(root)?;
        let older = prior
            .as_object_mut()
            .unwrap()
            .remove("history")
            .unwrap_or_default();
        history.push(prior);
        history.extend(older.as_array().into_iter().flatten().take(10).cloned());
    }
    let mut cases: Vec<_> = list(report, "results").iter().map(summary).collect();
    for case in &mut cases {
        case["comparison"] = compare(case, &history);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let mut record = json!({"version":1,"boot":status["boot"],"recordedAtMs":now.as_millis(),
        "ok":report["ok"],"cases":cases,"history":history});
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
    if let Err(e) = written.and_then(|_| fs::rename(&tmp, dir.join("exercise.json"))) {
        let _ = fs::remove_file(tmp);
        return Err(format!("Could not share exercise: {e}"));
    }
    Ok(json!(
        cases.iter().map(|c| &c["comparison"]).collect::<Vec<_>>()
    ))
}

fn read(root: &Path) -> Result<Value, String> {
    let file = directory(root)?.join("exercise.json");
    if !file.canonicalize().is_ok_and(|p| p == file) || !file.is_file() {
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
    let mut v = read(root)?;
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

#[cfg(test)]
#[path = "tests/exercises.rs"]
mod tests;
