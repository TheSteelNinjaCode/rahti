//! What to look at first. Every report ranks what it holds here, so its
//! first lines name a file, a line and a next step. A finding is made of
//! authored names, counts and codes, never of what a request carried.
use super::{array, queries::is_read, template_sites};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// How many findings a short report shows.
const SHOWN: usize = 3;
/// How many names a short report lists before it counts the rest.
const LISTED: usize = 12;

/// Most useful first. An observation outranks what the source suggests.
const ORDER: &[&str] = &[
    "browser-error",
    "unguarded-write",
    "db-failure",
    "slow-route",
    "route-regression",
    "db-pool-wait",
    "db-long-transaction",
    "db-n-plus-one",
    "db-duplicate",
    "db-slow-query",
    "large-page",
    "split-writes",
    "query-in-loop",
    "whole-table-read",
    "sequential-reads",
    "write-in-loop",
    "guard-review",
    "open-contract",
    "unresolved",
    "not-inspected",
    "no-test",
    "not-painted",
];

fn finding(code: &str, at: &Value, message: String, next: &str) -> Value {
    let mut item = json!({"code":code,"message":message,"next":next});
    for key in ["file", "line"] {
        if !at[key].is_null() {
            item[key] = at[key].clone();
        }
    }
    item
}

/// Order by code, then alternate codes, so one kind of finding repeated
/// many times does not hide the others.
pub(super) fn rank(mut found: Vec<Value>) -> Vec<Value> {
    let place = |item: &Value| {
        ORDER
            .iter()
            .position(|code| item["code"] == *code)
            .unwrap_or(ORDER.len())
    };
    found.sort_by_key(place);
    let mut turn = BTreeMap::<String, usize>::new();
    let mut keyed: Vec<(usize, usize, Value)> = found
        .into_iter()
        .map(|item| {
            let turn = turn.entry(item["code"].to_string()).or_default();
            *turn += 1;
            (*turn, place(&item), item)
        })
        .collect();
    keyed.sort_by_key(|(turn, place, _)| (*turn, *place));
    keyed.into_iter().map(|(_, _, item)| item).collect()
}

/// One finding for each place, however many routes reach it.
pub(super) fn merge<'a>(rows: impl Iterator<Item = (&'a Value, &'a Value)>) -> Vec<Value> {
    let mut order = Vec::new();
    let mut found = BTreeMap::<String, (Value, BTreeSet<&str>)>::new();
    for (pattern, item) in rows {
        // Without a line of its own it is about the route.
        let key = match item["line"].as_u64() {
            Some(line) => format!("{} {} {line}", item["code"], item["file"]),
            None => format!("{} {pattern}", item["code"]),
        };
        let entry = found.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            (item.clone(), BTreeSet::new())
        });
        entry.1.extend(pattern.as_str());
    }
    let mut merged: Vec<Value> = order
        .iter()
        .filter_map(|key| found.remove(key))
        .map(|(mut item, routes)| {
            item["routes"] = json!(routes);
            item
        })
        .collect();
    merged.sort_by_key(|item| {
        std::cmp::Reverse((item["weight"].as_u64(), array(item, "routes").len()))
    });
    rank(merged)
}

fn blocks<'a>(files: &'a Value, call: &Value) -> Vec<&'a Value> {
    let Some(file) = call["file"].as_str() else {
        return Vec::new();
    };
    array(&files[file], "blocks")
        .iter()
        .filter(|block| {
            block["function"] == call["name"]
                && (block["definedAt"].is_null() || block["definedAt"] == call["definedAt"])
        })
        .collect()
}

/// Follow each awaited local function to the queries it sends, adding what
/// it waits on to `calls`. `read` holds the files whose every function is
/// in the report already.
pub(super) fn follow(
    files: &Value,
    read: &BTreeSet<&str>,
    calls: &mut Vec<Value>,
    candidates: &mut Vec<Value>,
    runs: &mut Vec<Value>,
    apart: &mut Vec<Value>,
) {
    let mut seen = BTreeSet::new();
    let mut queue: VecDeque<Value> = calls.iter().cloned().collect();
    while let Some(call) = queue.pop_front() {
        let file = call["file"].as_str().unwrap_or_default().to_string();
        if read.contains(file.as_str())
            || !seen.insert(format!("{file} {} {}", call["name"], call["definedAt"]))
        {
            continue;
        }
        let from = format!(
            "{}:{}",
            call["caller"].as_str().unwrap_or_default(),
            call["line"]
        );
        for block in blocks(files, &call) {
            for query in array(block, "database") {
                let mut item = query.clone();
                item["file"] = json!(file);
                item["function"] = block["function"].clone();
                item["calledFrom"] = json!(from);
                if call["inLoop"] == true {
                    item["inLoop"] = json!(true);
                }
                candidates.push(item);
            }
            for next in array(block, "awaits") {
                let mut item = next.clone();
                item["caller"] = json!(file);
                item["function"] = block["function"].clone();
                if call["inLoop"] == true {
                    item["inLoop"] = json!(true);
                }
                calls.push(item.clone());
                queue.push_back(item);
            }
            runs.extend(sequential(files, &file, block));
            apart.extend(split(files, &file, block));
        }
    }
}

/// Every query the function may send, through the functions it waits on.
fn sent<'a>(files: &'a Value, call: &'a Value) -> Vec<&'a Value> {
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::from([call]);
    let mut all = Vec::new();
    while let Some(call) = queue.pop_front() {
        if !seen.insert((call["file"].as_str(), call["definedAt"].as_u64())) {
            continue;
        }
        for block in blocks(files, call) {
            all.extend(array(block, "database"));
            queue.extend(array(block, "awaits"));
        }
    }
    all
}

fn writes(query: &Value) -> bool {
    !query["method"].as_str().is_some_and(is_read)
}

/// Whether everything the function sends is a read, and it sends one.
fn only_reads(files: &Value, call: &Value) -> bool {
    let sent = sent(files, call);
    !sent.is_empty() && !sent.iter().any(|q| q["transaction"] == true || writes(q))
}

/// The writes of a block that commit one by one, so a failure between them
/// keeps the first and loses the rest.
pub(super) fn split(files: &Value, file: &str, block: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for steps in array(block, "split") {
        let kept: Vec<&Value> = steps
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|step| {
                step.as_array()?.iter().find(|part| {
                    part["name"].is_null() || sent(files, part).into_iter().any(writes)
                })
            })
            .collect();
        if kept.len() > 1 {
            let lines: Vec<_> = kept.iter().map(|part| &part["line"]).collect();
            let names: Vec<_> = kept.iter().map(|part| label(part)).collect();
            out.push(
                json!({"file":file,"function":block["function"],"line":lines[0],
                "lines":lines,"writes":names}),
            );
        }
    }
    out
}

fn label(item: &Value) -> String {
    item["entityModule"]
        .as_str()
        .or(item["name"].as_str())
        .unwrap_or("a query")
        .to_string()
}

/// The runs of a block's reads that go one after another and could go
/// together, once each helper in them is known to only read.
pub(super) fn sequential(files: &Value, file: &str, block: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for run in array(block, "sequential") {
        let mut kept: Vec<(u64, String)> = Vec::new();
        let mut close = |kept: &mut Vec<(u64, String)>| {
            if kept.len() > 1 {
                let (lines, reads): (Vec<_>, Vec<_>) = std::mem::take(kept).into_iter().unzip();
                out.push(
                    json!({"file":file,"function":block["function"],"line":lines[0],
                    "lines":lines,"reads":reads}),
                );
            }
            kept.clear();
        };
        for member in run.as_array().into_iter().flatten() {
            let parts = match member["joined"].as_array() {
                Some(joined) => joined.iter().collect(),
                None => vec![member],
            };
            let reads = parts
                .iter()
                .all(|part| part["name"].is_null() || only_reads(files, part));
            if reads {
                let names: Vec<_> = parts.iter().map(|part| label(part)).collect();
                kept.push((member["line"].as_u64().unwrap_or(0), names.join(" with ")));
            } else {
                close(&mut kept);
            }
        }
        close(&mut kept);
    }
    out
}

/// Everything worth a look on one route, most useful first.
pub(super) fn of_route(m: &Value, status: &Value, view: &Value) -> Vec<Value> {
    let page = json!({"file":view["route"]["file"]});
    let pattern = &view["route"]["url"];
    let name = pattern.as_str().unwrap_or_default();
    let mut found = Vec::new();
    for problem in array(&view["browser"], "problems") {
        let sites = template_sites(problem, m);
        let at = sites.first().unwrap_or(&page);
        let times = problem["count"].as_u64().unwrap_or(1);
        found.push(finding(
            "browser-error",
            at,
            format!("The browser reported a problem here {times} time(s) on {name}"),
            "Read the message with cargo rahti status, then fix this line.",
        ));
    }
    if status["running"] == true && status["stale"] == false {
        for note in array(status, "performanceNotes")
            .iter()
            .filter(|n| n["route"] == *pattern && n["mode"] != "job")
        {
            let Some(code) = ORDER.iter().find(|code| note["code"] == **code) else {
                continue;
            };
            let (what, next) = observed(code);
            found.push(finding(code, &page, format!("{name} {what}"), next));
        }
    }
    let database = &view["database"];
    let mut whole = Vec::new();
    for query in array(database, "candidates") {
        let method = query["method"].as_str().unwrap_or_default();
        let table = query["table"].as_str().or(query["entityModule"].as_str());
        let on = table
            .map(|table| format!(" on `{table}`"))
            .unwrap_or_default();
        if query["inLoop"] == true {
            let (code, next) = if is_read(method) {
                (
                    "query-in-loop",
                    "Collect the keys and send one query with is_in, or load the rows before the loop.",
                )
            } else {
                (
                    "write-in-loop",
                    "Send the rows together with insert_many or one update_many, inside one transaction.",
                )
            };
            found.push(finding(
                code,
                query,
                format!("Sends `{method}`{on} once for each turn of a loop"),
                next,
            ));
        } else if query["wholeTable"] == true {
            let mut item = finding(
                "whole-table-read",
                query,
                if query["sometimesNarrowed"] == true {
                    format!(
                        "Can read every row{}: only a branch adds a filter or a limit",
                        on.replacen("on", "of", 1)
                    )
                } else {
                    format!("Reads every row{}", on.replacen("on", "of", 1))
                },
                "Add a filter or a limit, or let the database sum and count. Keep it only for a table that stays small.",
            );
            item["weight"] = query["weight"].clone();
            whole.push(item);
        }
    }
    whole.sort_by_key(|item| std::cmp::Reverse(item["weight"].as_u64()));
    found.extend(whole);
    for part in array(database, "splitWrites") {
        let list = |key: &str| -> Vec<String> {
            array(part, key)
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                .collect()
        };
        let mut item = finding(
            "split-writes",
            part,
            format!(
                "{} writes commit one by one, so a failure between them leaves half saved (lines {}: {})",
                array(part, "lines").len(),
                list("lines").join(", "),
                list("writes").join(", ")
            ),
            "Begin one transaction, pass it to each write, and commit it after the last.",
        );
        // Two tables that disagree are worse than one that lacks a row.
        let kinds: BTreeSet<_> = list("writes").into_iter().collect();
        item["weight"] = json!(kinds.len());
        found.push(item);
    }
    let mut runs: Vec<_> = array(database, "sequential").iter().collect();
    runs.sort_by_key(|run| std::cmp::Reverse(array(run, "lines").len()));
    for run in runs {
        let reads: Vec<_> = array(run, "reads")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let lines: Vec<_> = array(run, "lines").iter().map(Value::to_string).collect();
        let mut item = finding(
            "sequential-reads",
            run,
            format!(
                "{} reads wait for each other (lines {}: {})",
                reads.len(),
                lines.join(", "),
                reads.join(", ")
            ),
            "Neither uses the other's answer: send them together with tokio::try_join!.",
        );
        item["weight"] = json!(reads.len());
        found.push(item);
    }
    if view["sessionPolicy"] == "private" {
        for rpc in array(view, "rpcs")
            .iter()
            .filter(|r| r["authRequired"] != true)
        {
            found.push(finding(
                "guard-review",
                rpc,
                format!("{} is callable without signing in, from a private page", rpc["name"]),
                "Write #[rpc(auth)] when it touches anything private, and check the resource inside.",
            ));
        }
    }
    for rpc in array(view, "rpcs") {
        for part in ["payload", "response"] {
            if rpc[part]["schemaStatus"]
                .as_str()
                .is_some_and(|s| s != "resolved")
            {
                found.push(finding(
                    "open-contract",
                    rpc,
                    format!(
                        "The {part} of {} has a type this could not read",
                        rpc["name"]
                    ),
                    "Read the Rust signature before relying on the shape.",
                ));
            }
        }
    }
    for call in array(view, "calls").iter().filter(|c| c["file"].is_null()) {
        found.push(finding(
            "unresolved",
            &json!({"file":call["caller"],"line":call["line"]}),
            format!("No definition found for the component {}", call["tag"]),
            "Check its import and its #[component] function.",
        ));
    }
    for gap in array(view, "uninspected") {
        found.push(finding(
            "not-inspected",
            gap,
            gap["message"].as_str().unwrap_or_default().to_string(),
            "Read it yourself: what it waits on is missing from this report.",
        ));
    }
    let mut seen = BTreeSet::new();
    found.retain(|item| {
        item["line"].is_null()
            || seen.insert(format!(
                "{} {} {}",
                item["code"], item["file"], item["line"]
            ))
    });
    rank(found)
}

fn observed(code: &str) -> (&'static str, &'static str) {
    match code {
        "slow-route" => (
            "is slow to answer",
            "Fix the whole-table and sequential reads below first, then measure again.",
        ),
        "route-regression" => (
            "is slower than it was",
            "Compare with cargo rahti db compare and look at what changed since.",
        ),
        "large-page" => (
            "sends a large document",
            "Send one batch of rows and fetch the rest when they are asked for.",
        ),
        "db-pool-wait" => (
            "waits for a free database connection",
            "Send fewer queries at once, or raise the pool's size.",
        ),
        "db-long-transaction" => (
            "holds a transaction open for long",
            "Move everything that is not a write out of the transaction.",
        ),
        "db-failure" => (
            "sent a query that failed",
            "Read the failure with cargo rahti status.",
        ),
        "db-slow-query" => (
            "sent a slow query",
            "Check its plan with cargo rahti db plan and add the index it lacks.",
        ),
        "db-duplicate" => (
            "sends the same read more than once",
            "Load it once and pass it down.",
        ),
        _ => (
            "sends one query for each row",
            "Send one query for all the keys with is_in.",
        ),
    }
}

fn names<'a>(items: impl Iterator<Item = &'a Value>) -> Value {
    let all: Vec<&str> = items.filter_map(Value::as_str).collect();
    let mut shown = json!(all.iter().take(LISTED).collect::<Vec<_>>());
    if all.len() > LISTED {
        let more = format!("and {} more", all.len() - LISTED);
        shown.as_array_mut().unwrap().push(json!(more));
    }
    shown
}

fn lead(findings: &[Value]) -> (Value, usize) {
    let shown: Vec<Value> = findings
        .iter()
        .take(SHOWN)
        .map(|item| {
            let mut item = item.clone();
            if let Some(object) = item.as_object_mut() {
                object.remove("weight");
                let routes = object.remove("routes");
                let routes = routes.as_ref().and_then(Value::as_array);
                if let Some(routes) = routes.filter(|r| !r.is_empty()) {
                    object.insert("routes".into(), names(routes.iter()));
                }
            }
            item
        })
        .collect();
    (json!(shown), findings.len().saturating_sub(SHOWN))
}

/// The short form of a report: its first findings, then what they are about.
/// `None` for a report that is short as it is.
pub fn short(kind: &str, view: &Value) -> Option<Value> {
    let rows = array(view, "routes");
    let across = || {
        merge(rows.iter().flat_map(|row| {
            array(row, "findings")
                .iter()
                .map(move |item| (&row["pattern"], item))
        }))
    };
    let routes = |keys: &[&str]| {
        let mut out: Vec<Value> = rows
            .iter()
            .take(LISTED)
            .map(|row| {
                let mut item = Map::new();
                for key in keys {
                    if !row[*key].is_null() {
                        item.insert((*key).into(), row[*key].clone());
                    }
                }
                item.insert("tests".into(), json!(array(row, "testReferences").len()));
                Value::Object(item)
            })
            .collect();
        if rows.len() > LISTED {
            out.push(json!({"more":rows.len() - LISTED}));
        }
        out
    };
    let checks = &view["verification"];
    let (findings, mut out) = match kind {
        "context" => {
            let mut out = super::brief(view);
            // The file of a component a macro writes, an icon's above all, is
            // nothing to open.
            let authored: BTreeSet<_> = array(view, "components")
                .iter()
                .filter_map(|c| c["file"].as_str())
                .collect();
            let written: BTreeSet<_> = array(view, "calls")
                .iter()
                .filter_map(|c| c["file"].as_str())
                .filter(|file| !authored.contains(file))
                .collect();
            let own = |file: &&Value| {
                *file == &view["route"]["file"]
                    || file.as_str().is_some_and(|file| !written.contains(file))
            };
            out["files"] = names(array(view, "files").iter().filter(own));
            (array(view, "findings").to_vec(), out)
        }
        "task" => (
            across(),
            json!({"routes":routes(&["pattern","file","matchedTerms"]),
                "totalMatches":view["totalMatches"]}),
        ),
        "impact" => {
            // What is in the file about to be edited comes first.
            let (own, rest): (Vec<_>, Vec<_>) = across()
                .into_iter()
                .partition(|item| item["file"] == view["target"]);
            (
                own.into_iter().chain(rest).collect(),
                json!({"target":view["target"],"routes":routes(&["pattern","file"]),
                    "jobs":names(array(view,"jobs").iter().map(|j|&j["name"])),
                    "testFilters":names(array(checks,"testFilters").iter()),
                    "withoutTestReference":names(array(checks,"withoutTestReference").iter()),
                    "withoutCurrentPaint":names(array(checks,"withoutCurrentPaint").iter())}),
            )
        }
        "verification" => {
            let count = |key: &str| array(checks, key).len();
            (
                across(),
                json!({"routes":rows.len(),"tests":count("testFilters"),
                    "withoutTestReference":names(array(checks,"withoutTestReference").iter()),
                    "withoutCurrentPaint":names(array(checks,"withoutCurrentPaint").iter())}),
            )
        }
        "diagnose" => {
            let mut all = array(view, "queryFindings").to_vec();
            for site in array(view, "suspectSites") {
                let at = site["at"].as_str().unwrap_or_default();
                let (file, line) = at.rsplit_once(':').unwrap_or((at, ""));
                all.push(finding(
                    "browser-error",
                    &json!({"file":file,"line":line.parse::<u64>().ok()}),
                    format!(
                        "The browser reported a problem here {} time(s)",
                        site["count"]
                    ),
                    "Read the message with cargo rahti status, then fix this line.",
                ));
            }
            for note in array(view, "performanceFindings") {
                if let Some(code) = ORDER.iter().find(|code| note["code"] == **code) {
                    let (what, next) = observed(code);
                    let route = note["route"].as_str().unwrap_or("A job");
                    all.push(finding(code, note, format!("{route} {what}"), next));
                }
            }
            for gap in array(view, "contractGaps") {
                let code = match gap["kind"].as_str() {
                    Some("component") => "unresolved",
                    Some("template") => "not-inspected",
                    _ => "open-contract",
                };
                let what = gap["name"].as_str().or(gap["reason"].as_str());
                all.push(finding(
                    code,
                    gap,
                    format!("Not fully read: {}", what.unwrap_or("a declaration")),
                    gap["next"].as_str().unwrap_or_default(),
                ));
            }
            let codes = |key: &str| names(array(&view["server"], key).iter().map(|f| &f["code"]));
            (
                rank(all),
                json!({"failures":codes("failures"),"notes":codes("notes"),
                    "contractGaps":array(view,"contractGaps").len(),
                    "server":{"ok":view["server"]["ok"],"running":view["server"]["running"],"stale":view["server"]["stale"]}}),
            )
        }
        "security" => security(view),
        _ => return None,
    };
    let (shown, more) = lead(&findings);
    out["findings"] = shown;
    out["moreFindings"] = json!(more);
    if view["server"].is_object() && out["server"].is_null() && kind != "context" {
        out["server"] = view["server"].clone();
    }
    for key in ["manifestStale", "projectRoot", "next", "unknown"] {
        if !view[key].is_null() {
            out[key] = view[key].clone();
        }
    }
    Some(out)
}

fn security(view: &Value) -> (Vec<Value>, Value) {
    let guards = array(view, "guards");
    let mut found = Vec::new();
    let mut tables = Vec::new();
    for table in array(&view["database"], "tables") {
        let writers = array(table, "writers");
        tables.push(json!({"name":table["name"],"file":table["file"],
            "readers":array(table,"readers").len(),"writers":writers.len()}));
        for site in writers {
            for rpc in array(site, "rpcCandidates")
                .iter()
                .filter(|rpc| rpc["authRequired"] == false)
            {
                found.push(finding(
                    "unguarded-write",
                    &json!({"file":site["file"],"line":rpc["line"]}),
                    format!("{} writes {} and needs no session", site["function"], table["name"]),
                    "Write #[rpc(auth)] unless anyone may call it, and check the resource before the write.",
                ));
            }
        }
    }
    let mut seen = BTreeSet::new();
    found.retain(|item| seen.insert(format!("{} {}", item["file"], item["line"])));
    let open: Vec<_> = guards
        .iter()
        .filter(|g| g["authRequired"] != true)
        .collect();
    let more = tables.len().saturating_sub(LISTED);
    tables.truncate(LISTED);
    if more > 0 {
        tables.push(json!({"more":more}));
    }
    (
        found,
        json!({"handlers":guards.len(),"withoutSession":names(open.iter().map(|g| &g["name"])),
            "tables":tables}),
    )
}

/// A short report as JSON with its findings first, which a map that sorts
/// its keys cannot say.
pub fn line(short: &Value) -> String {
    let mut rest = short.clone();
    let findings = rest
        .as_object_mut()
        .and_then(|object| object.remove("findings"))
        .unwrap_or(json!([]));
    let rest = rest.to_string();
    match rest.strip_prefix("{}") {
        Some(_) => format!("{{\"findings\":{findings}}}"),
        None => format!("{{\"findings\":{findings},{}", &rest[1..]),
    }
}

/// A short report as text: a numbered finding with its place, then one line
/// for each other thing it holds.
pub fn text(short: &Value, full: &str) -> String {
    let mut out = String::new();
    for (at, item) in array(short, "findings").iter().enumerate() {
        let place = match (item["file"].as_str(), item["line"].as_u64()) {
            (Some(file), Some(line)) => format!("{file}:{line}"),
            (Some(file), None) => file.to_string(),
            _ => String::new(),
        };
        out.push_str(&format!(
            "{}. {} [{}] {place}\n   Next: {}\n",
            at + 1,
            item["message"].as_str().unwrap_or_default(),
            item["code"].as_str().unwrap_or_default(),
            item["next"].as_str().unwrap_or_default()
        ));
        if let Some(routes) = item["routes"].as_array() {
            out.push_str(&format!("   Routes: {}\n", plain(&json!(routes))));
        }
    }
    if out.is_empty() {
        out.push_str("No findings. This reads source and local measurements only.\n");
    }
    let more = short["moreFindings"].as_u64().unwrap_or(0);
    if more > 0 {
        out.push_str(&format!("{more} more finding(s) in the full report.\n"));
    }
    out.push('\n');
    for (key, value) in short.as_object().into_iter().flatten() {
        // The directory asked about is the one the command ran in.
        if matches!(key.as_str(), "findings" | "moreFindings" | "projectRoot") {
            continue;
        }
        let value = plain(value);
        if !value.is_empty() {
            out.push_str(&format!("{key}: {value}\n"));
        }
    }
    out.push_str(&format!("full: {full}\n"));
    out
}

fn plain(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            let objects = items.iter().any(Value::is_object);
            let items: Vec<_> = items.iter().map(plain).filter(|s| !s.is_empty()).collect();
            if objects && !items.is_empty() {
                format!("\n  {}", items.join("\n  "))
            } else {
                items.join(", ")
            }
        }
        Value::Object(map) => {
            let place = match (map.get("file").and_then(Value::as_str), map.get("line")) {
                (Some(file), Some(line)) => format!("{file}:{line}"),
                (Some(file), None) => file.to_string(),
                _ => String::new(),
            };
            let mut parts: Vec<String> = ["pattern", "name"]
                .iter()
                .filter_map(|key| map.get(*key).and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            if !place.is_empty() {
                parts.push(place);
            }
            for (key, value) in map {
                if matches!(key.as_str(), "pattern" | "name" | "file" | "line") {
                    continue;
                }
                let value = plain(value);
                if !value.is_empty() {
                    parts.push(format!("{key}={value}"));
                }
            }
            parts.join(" ")
        }
        other => other.to_string(),
    }
}
