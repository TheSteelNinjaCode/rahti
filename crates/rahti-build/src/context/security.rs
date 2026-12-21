//! Allowlisted projections. Keep static declarations separate from diagnostic records.
use super::{array, index};
use serde_json::{Value, json};

fn valid_source(p: &str) -> bool {
    !p.is_empty()
        && p.ends_with(".rs")
        && !p.contains([':', '\\'])
        && !p.chars().any(char::is_control)
        && p.split('/').all(|s| !matches!(s, "" | "." | ".."))
}

/// Diagnostic text is application data, including when a record is malformed.
/// Only point to a known template source. Never open a path from a record.
pub fn diagnostic_sites(bytes: &[u8], clipped: bool, limit: usize, manifest: &Value) -> Vec<Value> {
    let mut entries = Vec::new();
    let mut lines = bytes.split(|b| *b == b'\n');
    if clipped {
        lines.next();
    }
    for line in lines
        .rev()
        .filter(|s| !s.iter().all(u8::is_ascii_whitespace))
        .take(limit)
    {
        let entry: Value = serde_json::from_slice(line).unwrap_or(Value::Null);
        let kind = entry["kind"]
            .as_str()
            .filter(|k| ["server", "browser", "carried"].contains(k))
            .unwrap_or("unknown");
        let level = entry["level"]
            .as_str()
            .filter(|l| {
                [
                    "warn",
                    "error",
                    "uncaught",
                    "unhandledrejection",
                    "resource-error",
                    "load",
                    "frame",
                    "left",
                    "info",
                ]
                .contains(l)
            })
            .unwrap_or("unknown");
        let sites = template_sites(&entry, manifest);
        entries.push(json!({"kind":kind,"level":level,"sites":sites}));
    }
    entries.reverse();
    entries
}

/// Keep only positive line numbers belonging to a known template file.
pub fn template_sites(entry: &Value, manifest: &Value) -> Vec<Value> {
    let files = &manifest["context"]["files"];
    let mut sites = Vec::new();
    for location in array(entry, "at").iter().filter_map(Value::as_str) {
        let Some((path, line)) = location.rsplit_once(':') else {
            continue;
        };
        let Ok(line) = line.parse::<u32>() else {
            continue;
        };
        if line > 0 && files.get(path).is_some() && valid_source(path) {
            sites.push(json!({"file":path,"line":line}));
            if sites.len() == 8 {
                break;
            }
        }
    }
    sites
}

fn source(entry: &Value) -> Result<Value, String> {
    let file = entry["file"]
        .as_str()
        .filter(|p| valid_source(p))
        .ok_or("Invalid source location. Run cargo check.")?;
    Ok(json!({"file":file,"line":entry["line"].as_u64()}))
}

fn symbol(value: &Value) -> Result<&str, String> {
    value
        .as_str()
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .ok_or_else(|| "Invalid declaration. Run cargo check.".to_owned())
}

/// Use the same freshness decision in CLI and MCP. A stale view keeps
/// source hints available, but requires a rebuild before drawing conclusions.
pub fn security_at(
    root: &std::path::Path,
    m: &Value,
    target: Option<&str>,
) -> Result<Value, String> {
    let mut report = security(m, target)?;
    let stale = crate::dev_server::manifest_stale(root);
    report["manifestStale"] = json!(stale);
    if stale {
        let rebuild = "Run cargo check, fix build errors and repeat this query before relying on these locations.";
        report["next"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!(rebuild));
    }
    Ok(report)
}

/// Static declarations and possible uses only. A guard does not prove authorization.
pub fn security(m: &Value, target: Option<&str>) -> Result<Value, String> {
    index(m)?;
    if m["rpcContractVersion"] != 1 || !m["rpcContracts"].is_array() || !m["sockets"].is_array() {
        return Err("Missing or unsupported guard evidence. Run cargo check.".into());
    }
    let catalog = &m["db"]["catalog"];
    let mut tables = Vec::new();
    let mut guards = Vec::new();
    for t in array(catalog, "tables") {
        if target.is_some_and(|name| t["name"] != name) {
            continue;
        }
        let mut table = source(t)?;
        table["name"] = json!(symbol(&t["name"])?);
        for key in ["readers", "writers", "migrations"] {
            if !t[key].is_array() {
                continue;
            }
            let mut sites = Vec::new();
            for entry in array(t, key) {
                let mut site = source(entry)?;
                if key != "migrations" {
                    site["function"] = json!(entry["function"].as_str());
                    let candidates: Vec<_> = array(m, "rpcContracts")
                        .iter()
                        .filter(|rpc| {
                            rpc["file"] == site["file"]
                                && rpc["name"].is_string()
                                && rpc["name"] == site["function"]
                        })
                        .map(|rpc| {
                            json!({
                                "line": rpc["line"].as_u64(),
                                "authRequired": rpc["authRequired"].as_bool()
                            })
                        })
                        .collect();
                    site["rpcCandidates"] = Value::Array(candidates);
                }
                sites.push(site);
            }
            table[key] = Value::Array(sites);
        }
        tables.push(table);
    }
    if target.is_some() && tables.is_empty() {
        return Err("No matching table evidence. Run cargo check and list tables with cargo rahti security.".into());
    }
    for (kind, key, flag) in [
        ("rpc", "rpcContracts", "authRequired"),
        ("socket", "sockets", "auth"),
    ] {
        for handler in array(m, key) {
            if target.is_some()
                && !tables.iter().any(|table| {
                    ["readers", "writers"]
                        .iter()
                        .flat_map(|k| array(table, k))
                        .any(|site| site["file"] == handler["file"])
                })
            {
                continue;
            }
            let mut guard = source(handler)?;
            guard["kind"] = json!(kind);
            guard["name"] = json!(symbol(&handler["name"])?);
            guard["authRequired"] = json!(handler[flag].as_bool());
            guards.push(guard);
        }
    }
    Ok(
        json!({"schemaVersion":1,"evidence":"static declarations","guards":guards,
        "guardScope":if target.is_some() {"same source files as table candidates"} else {"all declarations"},
        "database":{"catalogAvailable":catalog["tables"].is_array(),"tables":tables,
            "gapCount":catalog["gaps"].as_array().map(Vec::len),"coverage":"candidate sites only"},
        "unknown":["routePolicy","resourceAuthorization","validation","runtimeAccess","safeToReplay"],
        "next":["Review writer and handler locations for validation and authorization before effects.",
                "Test anonymous, denied and permitted cases with synthetic records."]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Value {
        json!({"generatedBy":"rahti-build","context":{"version":1,"files":{}},
            "rpcContractVersion":1,"rpcContracts":[
                {"name":"save","file":"src/edit.rs","line":4,"authRequired":true,"call":"PRIVATE"},
                {"name":"save","file":"src/other.rs","authRequired":false}],
            "sockets":[{"name":"feed","file":"src/feed.rs"}],
            "db":{"catalog":{"gaps":["PRIVATE"],"tables":[{"name":"orders","file":"src/models/order.rs",
                "columns":[{"name":"PRIVATE"}],"readers":[],
                "writers":[{"file":"src/edit.rs","function":"save","line":7,"routes":["PRIVATE"]}],
                "migrations":[{"file":"src/migrations/create.rs","line":2,"sql":"PRIVATE"}]}]}}})
    }

    #[test]
    fn distinguish_declared_guards_from_unknown_and_preserve_duplicate_names() {
        let report = security(&fixture(), None).unwrap();
        assert_eq!(report["guards"][0]["authRequired"], true);
        assert_eq!(report["guards"][1]["authRequired"], false);
        assert_eq!(report["guards"][2]["authRequired"], Value::Null);
        assert!(!report.to_string().contains("PRIVATE"));
    }

    #[test]
    fn locate_writer_and_migration_without_sending_raw_evidence() {
        let report = security(&fixture(), Some("orders")).unwrap();
        assert_eq!(report["guards"].as_array().unwrap().len(), 1);
        let table = &report["database"]["tables"][0];
        assert_eq!(table["writers"][0]["line"], 7);
        assert_eq!(
            table["writers"][0]["rpcCandidates"],
            json!([{"line":4,"authRequired":true}])
        );
        assert_eq!(table["migrations"][0]["line"], 2);
        assert_eq!(report["database"]["gapCount"], 1);
        assert!(!report.to_string().contains("PRIVATE"));
        assert!(
            !security(&fixture(), Some("PRIVATE"))
                .unwrap_err()
                .contains("PRIVATE")
        );
    }

    #[test]
    fn missing_evidence_and_invalid_locations_never_mean_pass() {
        let mut m = fixture();
        m["db"] = Value::Null;
        assert_eq!(
            security(&m, None).unwrap()["database"]["catalogAvailable"],
            false
        );
        m["rpcContracts"][0]["file"] = json!("../private.rs");
        assert!(security(&m, None).is_err());
        m["rpcContracts"] = Value::Null;
        assert!(security(&m, None).is_err());
    }
}
