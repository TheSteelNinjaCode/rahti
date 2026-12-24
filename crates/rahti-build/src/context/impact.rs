//! Read-only agent discovery and verification planning over one build and one server snapshot.
use super::{array, index, route, test_index};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
};

/// Tool support and evidence availability are independent, even before the first build.
pub fn capabilities(
    root: &Path,
    manifest: Option<&Value>,
    transport: &str,
    version: &str,
) -> Value {
    let m = manifest.unwrap_or(&Value::Null);
    let local = matches!(transport, "cli" | "stdio-local");
    let mut queries = vec![
        "capabilities",
        "task",
        "budget",
        "verification",
        "impact",
        "route",
        "file",
        "component",
        "rpc",
        "socket",
        "job",
        "table",
        "diagnose",
        "security",
    ];
    if transport != "cli" {
        queries.push("summary");
    }
    if local {
        queries.extend(["history", "exercise", "database-history"]);
    }
    json!({"schemaVersion":1,"toolVersion":version,"transport":transport,"queries":queries,
        "manifest":{"readable":manifest.is_some(),"supported":index(m).is_ok(),
            "stale":manifest.map(|_|crate::dev_server::manifest_stale(root)),
            "contextVersion":m["context"]["version"].as_u64(),"rpcContractVersion":m["rpcContractVersion"].as_u64(),
            "databaseCatalog":m["db"]["catalog"]["tables"].is_array()},
        "localHistory":local,"routePolicy":"runtime"})
}

// Visit each file once and keep each distinct inter-file dependency, including cycles.
#[derive(Default)]
struct Graph<'a> {
    files: BTreeSet<&'a str>,
    parents: BTreeMap<&'a str, BTreeSet<(&'a str, &'static str)>>,
}
impl<'a> Graph<'a> {
    fn edge(&mut self, dependency: &'a Value, caller: &'a str, kind: &'static str) {
        if let Some(file) = dependency["file"].as_str() {
            self.files.extend([file, caller]);
            self.parents.entry(file).or_default().insert((caller, kind));
        }
    }
    fn build(m: &'a Value) -> Self {
        let mut g = Self::default();
        for (name, info) in m["context"]["files"].as_object().into_iter().flatten() {
            g.files.insert(name);
            for block in array(info, "blocks") {
                for (key, kind) in [("calls", "component"), ("awaits", "await")] {
                    for item in array(block, key) {
                        g.edge(item, name, kind);
                    }
                }
            }
        }
        // An edit to a writer or invalidator can affect readers of the same literal.
        let mut sources: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
        let mut clears = Vec::new();
        let files = &m["context"]["files"];
        for (file, info) in files.as_object().into_iter().flatten() {
            for site in array(info, "references") {
                if site["operation"] == "clear" {
                    clears.push(file.as_str());
                }
                if let Some(id) = site["reference"].as_u64()
                    && matches!(
                        site["operation"].as_str(),
                        Some(
                            "put" | "put_forever" | "remove" | "revalidate_path" | "revalidate_tag"
                        )
                    )
                {
                    sources.entry(id).or_default().push(file);
                }
            }
        }
        for (file, info) in files.as_object().into_iter().flatten() {
            for site in array(info, "references") {
                if matches!(site["operation"].as_str(), Some("get" | "page" | "tags")) {
                    let writers = site["reference"].as_u64().and_then(|id| sources.get(&id));
                    for &writer in clears.iter().chain(writers.into_iter().flatten()) {
                        g.parents.entry(writer).or_default().insert((file, "cache"));
                    }
                }
            }
        }
        for key in ["routes", "layouts", "loading", "errors", "jobs"] {
            g.files
                .extend(array(m, key).iter().filter_map(|r| r["file"].as_str()));
        }
        for table in array(&m["db"]["catalog"], "tables") {
            if let Some(model) = table["file"].as_str() {
                g.files.insert(model);
                for migration in array(table, "migrations") {
                    g.edge(migration, model, "migration");
                }
                for (key, kind) in [("readers", "read"), ("writers", "write")] {
                    for site in array(table, key) {
                        if let Some(file) = site["file"].as_str() {
                            g.edge(table, file, kind);
                        }
                    }
                }
            }
        }
        g
    }
    fn affected(&self, start: &str) -> Result<(BTreeSet<&'a str>, Vec<Value>), String> {
        let &file=self.files.get(start).ok_or("Unknown impact target. Use an indexed project-relative file with forward slashes after cargo check.")?;
        let mut queue = VecDeque::from([file]);
        let mut seen = BTreeSet::from([file]);
        let mut edges = vec![];
        while let Some(child) = queue.pop_front() {
            for &(parent, kind) in self.parents.get(child).into_iter().flatten() {
                if child != parent {
                    edges.push(json!({"dependency":child,"caller":parent,"kind":kind}));
                }
                if seen.insert(parent) {
                    queue.push_back(parent);
                }
            }
        }
        Ok((seen, edges))
    }
}

pub fn verification(root: &Path, m: &Value, target: Option<&str>) -> Result<Value, String> {
    index(m)?;
    let status = crate::dev_server::status(root);
    let tests = test_index(root, m)?;
    let mut result = report(m, target, &status, &tests)?;
    result["manifestStale"] = json!(crate::dev_server::manifest_stale(root));
    Ok(result)
}

pub(super) fn report(
    m: &Value,
    target: Option<&str>,
    status: &Value,
    tests: &BTreeMap<String, Vec<Value>>,
) -> Result<Value, String> {
    let graph = Graph::build(m);
    let (files, edges) = match target {
        Some(start) => graph.affected(start)?,
        None => (graph.files, vec![]),
    };
    let mut rows = vec![];
    let mut missing_tests = vec![];
    let mut missing_paint = vec![];
    let mut selected = BTreeSet::new();
    for entry in array(m, "routes") {
        let url = entry["url"].as_str().ok_or("Missing route URL")?;
        let view = route(m, url, status)?;
        let via: Vec<_> = array(&view, "files")
            .iter()
            .filter_map(Value::as_str)
            .filter(|f| files.contains(f))
            .collect();
        if target.is_some() && via.is_empty() {
            continue;
        }
        let references = tests.get(url).map(Vec::as_slice).unwrap_or_default();
        if references.is_empty() {
            missing_tests.push(url);
        }
        selected.extend(references.iter().filter_map(|t| t["name"].as_str()));
        let visits = array(&view["browser"], "visits");
        let painted = visits.iter().any(|v| v["animationFrame"] == true);
        let page = entry["kind"] == "page";
        let current = status["running"] == true && status["stale"] == false;
        if page && !(current && painted) {
            missing_paint.push(url);
        }
        let contracts = |key: &str, guard: &str| {
            array(&view, key)
                .iter()
                .map(|c| {
                    json!({
                        "file":c["file"],"name":c["name"],"auth":c[guard].as_bool()
                    })
                })
                .collect::<Vec<_>>()
        };
        let samples:Vec<_>=array(&view["database"],"samples").iter().map(|s|json!({
            "mode":s["mode"],"queries":s["last"]["queries"],"failures":s["last"]["failures"],
            "duplicateReads":s["last"]["duplicateReads"],"sumMs":s["last"]["sumMs"]
        })).collect();
        let mut recommendations = Vec::new();
        if current {
            for note in array(status, "performanceNotes")
                .iter()
                .filter(|n| n["route"] == url && n["mode"] != "job")
            {
                recommendations
                    .push(json!({"code":note["code"],"mode":note["mode"],"next":note["next"]}));
            }
        }
        if array(&view, "references").iter().any(|site| {
            site["reference"].is_null()
                && matches!(site["kind"].as_str(), Some("tag" | "key" | "path"))
        }) {
            recommendations.push(json!({"code":"dynamic-cache","next":"Review dynamic keys and invalidation targets manually. Check tenant, user, locale and input dimensions."}));
        }
        if entry["pageCache"] == true {
            recommendations.push(json!({"code":"cache-review","next":"Check public determinism and trace revalidation from each successful write."}));
        }
        if view["sessionPolicy"] == "private"
            && array(&view, "rpcs")
                .iter()
                .any(|r| r["authRequired"] != true)
        {
            recommendations.push(json!({"code":"guard-review","next":"Review each unguarded RPC touching private data. Require #[rpc(auth)] and enforce resource permissions inside the handler."}));
        }
        if references.is_empty() {
            recommendations.push(json!({"code":"test-review","next":"Check constructed test URLs and add a router test for uncovered behavior."}));
        }
        if view["privateVisit"].is_object() {
            recommendations.push(view["privateVisit"].clone());
        } else if page && !(current && painted) {
            recommendations.push(json!({"code":"paint-review","next":"Verify a safe concrete URL in a shown browser with the appropriate session."}));
        }
        let mut findings = array(&view, "findings").to_vec();
        if references.is_empty() {
            findings.push(json!({"code":"no-test","file":entry["file"],"message":format!("No test names {url}"),
                "next":"Add a router test for it, or check for a test that builds this URL."}));
        }
        if page && !(current && painted) {
            findings.push(json!({"code":"not-painted","file":entry["file"],"message":format!("No shown browser has painted {url} on the current build"),
                "next":"Run cargo rahti status --visit with a safe concrete URL."}));
        }
        let components: Vec<_> = array(&view, "components")
            .iter()
            .map(|c| json!({"name":c["name"],"file":c["file"]}))
            .collect();
        rows.push(json!({"pattern":url,"kind":entry["kind"],"file":entry["file"],"via":target.map(|_|via),
            "requiresParameters":url.contains('{'),"testReferences":references,
            "paintObserved":page.then_some(current && painted),"browserProblems":array(&view["browser"],"problems").len(),
            "routePolicy":"runtime","sessionPolicy":view["sessionPolicy"],"references":view["references"],"rpcs":contracts("rpcs","authRequired"),"sockets":contracts("sockets","auth"),
            "pageCache":entry["pageCache"],"performance":view["performance"],"database":samples,
            "tables":view["database"]["tables"],"gaps":view["gaps"],"components":components,"recommendations":recommendations,
            "findings":findings}));
    }
    let jobs: Vec<_> = array(m, "jobs")
        .iter()
        .filter(|j| j["file"].as_str().is_some_and(|f| files.contains(f)))
        .map(|j| json!({"file":j["file"],"name":j["name"]}))
        .collect();
    Ok(
        json!({"schemaVersion":1,"target":target,"edges":edges,"routes":rows,"jobs":jobs,
        "server":{"running":status["running"],"stale":status["stale"]},
        "verification":{"testFilters":selected,"withoutTestReference":missing_tests,"withoutCurrentPaint":missing_paint},
        "scope":"File-level candidates only. Indirect calls and runtime policy can be missing. A test reference or a painted example does not establish coverage."}),
    )
}
