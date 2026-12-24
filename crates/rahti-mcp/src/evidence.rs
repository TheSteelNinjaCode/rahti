//! Project live observations separately from authored contracts. Runtime text
//! stays in the local CLI, including when a diagnostic has an unfamiliar shape.
use rahti_build::context::{route_pattern, template_sites};
use serde_json::{Value, json};

fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn numbers(v: &Value, keys: &[&str]) -> Value {
    let mut out = json!({});
    for &key in keys {
        if v[key].is_number() {
            out[key] = v[key].clone();
        }
    }
    out
}

fn codes(v: &Value, key: &str) -> Vec<Value> {
    rows(v, key).iter().map(code).collect()
}

fn code(item: &Value) -> Value {
    let code = item["code"]
        .as_str()
        .filter(|s| {
            matches!(
                *s,
                "not-running"
                    | "build"
                    | "stale"
                    | "scripts"
                    | "browser"
                    | "unresolved"
                    | "server"
                    | "jobs"
                    | "no-frame"
                    | "untested"
                    | "redirected"
                    | "answered-early"
                    | "collapsed"
                    | "component-box"
                    | "unreadable"
                    | "public-error"
                    | "rounded-integer"
                    | "over-budget"
                    | "open-streams"
                    | "private-visit"
                    | "route-regression"
                    | "slow-route"
                    | "large-page"
                    | "db-pool-wait"
                    | "db-long-transaction"
                    | "db-failure"
                    | "db-slow-query"
                    | "db-duplicate"
                    | "db-n-plus-one"
            )
        })
        .unwrap_or("unknown");
    json!({"code":code})
}

fn observations(v: &Value, key: &str, m: &Value) -> Vec<Value> {
    rows(v, key)
        .iter()
        .filter_map(|item| {
            let pattern = route_pattern(m, item["route"].as_str()?)?;
            let mut row = numbers(item, &["loads", "errors", "warnings"]);
            row["route"] = json!(pattern);
            row["visibility"] = json!(
                item["visibility"]
                    .as_str()
                    .filter(|v| matches!(*v, "visible" | "hidden"))
            );
            row["animationFrame"] = json!(item["animationFrame"].as_bool());
            Some(row)
        })
        .collect()
}

fn problems(v: &Value, m: &Value) -> Vec<Value> {
    rows(v, "problems")
        .iter()
        .map(|item| {
            let patterns = rows(item, "routes")
                .iter()
                .filter_map(|s| route_pattern(m, s.as_str()?))
                .collect::<std::collections::BTreeSet<_>>();
            let sites = template_sites(item, m)
                .into_iter()
                .map(|s| format!("{}:{}", s["file"].as_str().unwrap(), s["line"]))
                .collect::<Vec<_>>();
            let ambiguous = item["atAmbiguous"] == true || sites.len() != rows(item, "at").len();
            json!({"count":item["count"].as_u64(),"routes":patterns,"at":sites,
            "atAmbiguous":ambiguous,"atOthers":item["atOthers"].as_u64()})
        })
        .collect()
}

pub(super) fn browser(v: &Value, m: &Value) -> Value {
    json!({"errors":v["errors"].as_u64(),"warnings":v["warnings"].as_u64(),
        "routes":observations(v,"routes",m),"problems":problems(v,m),
        "unresolved":observations(v,"unresolved",m),"notes":codes(v,"notes")})
}

/// Which declared endpoints answered: patterns, methods and counts only.
fn api(v: &Value, m: &Value) -> Value {
    let calls = rows(v, "calls")
        .iter()
        .filter_map(|call| {
            let mut row = numbers(call, &["requests", "serverErrors", "lastStatus", "lastMs"]);
            row["route"] = json!(route_pattern(m, call["route"].as_str()?)?);
            row["method"] = json!(call["method"].as_str().filter(|method| {
                method.len() <= 16 && method.bytes().all(|b| b.is_ascii_uppercase())
            }));
            Some(row)
        })
        .collect::<Vec<_>>();
    let mut out = numbers(v, &["endpoints", "called"]);
    out["calls"] = json!(calls);
    out
}

fn mode(v: &Value) -> Option<&str> {
    v["mode"].as_str().filter(|s| {
        matches!(
            *s,
            "document" | "navigation" | "rpc" | "socket" | "stream" | "upload" | "job"
        )
    })
}

fn metrics(v: &Value) -> Value {
    numbers(
        v,
        &[
            "queries",
            "failures",
            "duplicateReads",
            "maxDistinctReads",
            "sumMs",
            "slowestMs",
            "returnedRows",
            "elapsedMs",
            "httpStatus",
            "lastMs",
            "medianMs",
            "lastBytes",
            "lastAssemblyMs",
            "baselineMs",
            "count",
            "samples",
        ],
    )
}

fn samples(entries: &[Value], m: &Value) -> Value {
    Value::Array(
        entries
            .iter()
            .filter_map(|e| {
                let mut sample = metrics(e);
                sample["mode"] = json!(mode(e));
                sample["route"] = json!(route_pattern(m, e["route"].as_str()?)?);
                if e["last"].is_object() {
                    let mut last = metrics(&e["last"]);
                    last["truncated"] = json!(e["last"]["truncated"].as_bool());
                    for field in ["acquisition", "transactions"] {
                        last[field] = metrics(&e["last"][field]);
                    }
                    sample["last"] = last;
                }
                Some(sample)
            })
            .collect(),
    )
}

pub(super) fn server(v: &Value, m: &Value) -> Value {
    let scripts = &v["scripts"];
    let values = &scripts["serverValues"];
    let locations = rows(values, "openValues")
        .iter()
        .filter_map(|site| {
            let file = site["file"].as_str()?;
            if !file.starts_with("src/")
                || !file.ends_with(".rs")
                || file.contains([':', '\\'])
                || file.chars().any(char::is_control)
                || file.split('/').any(|s| matches!(s, "" | "." | ".."))
            {
                return None;
            }
            let mut loc = numbers(site, &["line", "column", "boundLine"]);
            loc["file"] = json!(file);
            Some(loc)
        })
        .collect::<Vec<_>>();
    let mut notes = codes(v, "performanceNotes");
    for (note, raw) in notes.iter_mut().zip(rows(v, "performanceNotes")) {
        note["route"] = json!(raw["route"].as_str().and_then(|s| route_pattern(m, s)));
        note["mode"] = json!(mode(raw));
    }
    json!({"ok":v["ok"].as_bool(),"running":v["running"].as_bool(),"stale":v["stale"].as_bool(),
        "failures":codes(v,"failures"),"notes":codes(v,"notes"),
        "changedFileCount":rows(v,"changedFiles").len(),"serverErrorCount":rows(v,"serverErrors").len(),
        "jobs":{"metrics":numbers(&v["jobs"]["metrics"],&["succeeded","failed"]),
            "stored":numbers(&v["jobs"]["stored"],&["pending","running"]),
            "durable":v["jobs"]["durable"].as_bool(),"storeFailed":v["jobs"]["storeError"].is_string()},
        "scripts":{"errorCount":scripts["errorCount"].as_u64(),
            "serverValues":{"typed":values["typed"].as_u64(),"open":values["open"].as_u64(),"openValues":locations}},
        "browser":browser(&v["browser"],m),"api":api(&v["api"],m),"performance":samples(rows(v,"performance"),m),
        "performanceNotes":notes,"next":"Inspect source sites and run cargo rahti status locally for details."})
}

/// Select the requested visit before removing concrete identifiers.
pub(super) fn route(v: &mut Value, m: &Value) {
    v["sessionPolicy"] = json!(
        v["sessionPolicy"]
            .as_str()
            .filter(|s| matches!(*s, "private" | "public" | "sign-in"))
    );
    v["path"] = v["route"]["url"].clone();
    v["browser"] = json!({"visits":observations(&v["browser"],"visits",m),
        "problems":problems(&v["browser"],m)});
    v["server"] =
        json!({"running":v["server"]["running"].as_bool(),"stale":v["server"]["stale"].as_bool()});
    v["performance"] = samples(rows(v, "performance"), m);
    v["database"]["samples"] = samples(rows(&v["database"], "samples"), m);
    v["database"]["coverage"] = json!(
        v["database"]["coverage"]
            .as_str()
            .filter(|s| matches!(*s, "partial" | "complete"))
    );
    v["database"]["instrumented"] = json!(v["database"]["instrumented"].as_bool());
}

/// Task and impact views contain a subset of the same live observations.
pub(super) fn overview(v: &mut Value, m: &Value) {
    for row in v["routes"].as_array_mut().into_iter().flatten() {
        row["performance"] = samples(rows(row, "performance"), m);
        for sample in row["database"].as_array_mut().into_iter().flatten() {
            let mut clean = metrics(sample);
            clean["mode"] = json!(mode(sample));
            *sample = clean;
        }
        for note in row["recommendations"].as_array_mut().into_iter().flatten() {
            if note.get("mode").is_some() {
                let mut safe = code(note);
                safe["mode"] = json!(mode(note));
                safe["next"] = json!("Inspect route metrics and run cargo rahti status locally.");
                *note = safe;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_and_diagnose_keep_patterns_and_sites_without_runtime_text() {
        let m = json!({"generatedBy":"rahti-build","context":{"version":1,"files":{"src/app/page.rs":{}}},
            "routes":[{"url":"/items/{id}","kind":"page"}],"sockets":[]});
        let input = json!({"running":true,"url":"PRIVATE","failures":[{"code":"jobs","message":"PRIVATE"}],
            "jobs":{"storeError":"PRIVATE","metrics":{"failed":1,"extra":"PRIVATE"}},"build":{"output":"PRIVATE"},
            "browser":{"routes":[{"route":"/items/PRIVATE?token=PRIVATE","loads":3,"animationFrame":true},
                {"route":"/PRIVATE"}],"problems":[{"at":["src/app/page.rs:3"],"message":"PRIVATE",
                "expression":"PRIVATE","routes":["/items/PRIVATE"],"count":2}],"bridge":["PRIVATE"]},
            "performanceNotes":[{"route":"/items/PRIVATE","code":"slow-route","message":"PRIVATE"}],
            "notes":[{"code":"collapsed","message":"PRIVATE","elements":[{"element":"PRIVATE"}]}],
            "api":{"endpoints":2,"called":1,"uncalled":["PRIVATE"],"calls":[
                {"route":"/items/PRIVATE","method":"GET","requests":3,"lastStatus":200,"body":"PRIVATE"},
                {"route":"/PRIVATE","method":"GET","requests":1}]}});
        let status = server(&input, &m);
        assert_eq!(status["notes"], json!([{"code":"collapsed"}]));
        assert_eq!(
            status["api"],
            json!({"endpoints":2,"called":1,"calls":[
                {"route":"/items/{id}","method":"GET","requests":3,"lastStatus":200}]})
        );
        assert_eq!(status["browser"]["routes"].as_array().unwrap().len(), 1);
        assert_eq!(status["browser"]["routes"][0]["route"], "/items/{id}");
        assert_eq!(status["jobs"]["metrics"]["failed"], 1);
        let report = rahti_build::context::diagnose(&m, &status).unwrap();
        assert_eq!(report["suspectSites"][0]["at"], "src/app/page.rs:3");
        assert!(!report.to_string().contains("PRIVATE"));
    }

    #[test]
    fn task_filters_observed_values_and_preserves_static_guidance() {
        let m = json!({"routes":[{"url":"/orders"}]});
        let mut v = json!({"routes":[{"performance":[{"route":"/orders","mode":"PRIVATE","lastMs":5}],
            "database":[{"queries":"PRIVATE","mode":"rpc","failures":1}],
            "recommendations":[{"mode":"document","code":"slow-route","next":"PRIVATE"},
                {"code":"guard-review","next":"Check permissions"}]}]});
        overview(&mut v, &m);
        assert!(!v.to_string().contains("PRIVATE"));
        assert_eq!(v["routes"][0]["database"][0]["failures"], 1);
        assert_eq!(
            v["routes"][0]["recommendations"][1]["next"],
            "Check permissions"
        );
    }

    #[test]
    fn route_keeps_measures_and_drops_request_data() {
        let m = json!({"routes":[{"url":"/orders/{id}"}]});
        let mut view = json!({"route":{"url":"/orders/{id}"},"path":"/orders/PRIVATE",
            "browser":{"visits":[{"route":"/orders/PRIVATE","url":"PRIVATE","animationFrame":true}]},
            "server":{"changedFiles":["PRIVATE"]},"performance":[{"route":"/orders/{id}","mode":"document","lastMs":8,"extra":"PRIVATE"}],
            "database":{"samples":[{"route":"/orders/{id}","mode":"rpc","last":{"queries":3,"text":"PRIVATE"}}]}});
        route(&mut view, &m);
        assert_eq!(view["database"]["samples"][0]["last"]["queries"], 3);
        assert_eq!(view["performance"][0]["lastMs"], 8);
        assert_eq!(view["browser"]["visits"][0]["animationFrame"], true);
        assert!(!view.to_string().contains("PRIVATE"));
    }
}
