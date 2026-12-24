//! Only the local CLI runs the isolated test or invokes psql for catalog metadata.
use rahti_build::exercises;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

#[cfg(test)]
#[path = "tests/database.rs"]
mod tests;

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn compatible(rust: &str, sql: &str, postgres: bool) -> Option<bool> {
    let rust = rust.replace(' ', "");
    let rust = rust
        .strip_prefix("Option<")
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(&rust);
    let sql = sql.to_ascii_uppercase();
    if postgres {
        let family = sql
            .split_whitespace()
            .map(|word| word.split('(').next().unwrap_or(word))
            .collect::<Vec<_>>()
            .join(" ");
        if sql.ends_with("[]") {
            return None;
        }
        return Some(match rust {
            "String" => matches!(family.as_str(), "TEXT" | "CHARACTER" | "CHARACTER VARYING"),
            "i16" => family == "SMALLINT",
            "i32" => family == "INTEGER",
            "i64" => family == "BIGINT",
            "bool" => family == "BOOLEAN",
            "f32" => family == "REAL",
            "f64" => family == "DOUBLE PRECISION",
            "Vec<u8>" => family == "BYTEA",
            "DateTime" | "NaiveDateTime" => family == "TIMESTAMP WITHOUT TIME ZONE",
            "DateTimeUtc" | "DateTimeWithTimeZone" => family == "TIMESTAMP WITH TIME ZONE",
            "Date" => family == "DATE",
            "Uuid" => family == "UUID",
            "Json" => matches!(family.as_str(), "JSON" | "JSONB"),
            _ => return None,
        });
    }
    Some(match rust {
        "String" => ["TEXT", "CHAR", "CLOB"].iter().any(|v| sql.contains(v)),
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" => sql.contains("INT"),
        "bool" => sql.contains("BOOL") || sql.contains("INT"),
        "f32" | "f64" => ["REAL", "DOUB", "FLOA"].iter().any(|v| sql.contains(v)),
        "Vec<u8>" => sql == "BLOB",
        _ => return None,
    })
}

fn verify(catalog: &Value, actual: &Value) -> Value {
    let mut differences = Vec::new();
    let mut gaps = list(catalog, "gaps").to_vec();
    let models = list(catalog, "tables");
    let tables = list(actual, "tables");
    for model in models {
        let name = &model["name"];
        if model["schema"].is_string() || models.iter().filter(|m| m["name"] == *name).count() > 1 {
            gaps.push(json!({"table":name,"reason":"schema-qualified or ambiguous name"}));
            continue;
        }
        let Some(table) = tables.iter().find(|t| t["name"] == *name) else {
            differences.push(json!({"table":name,"issue":"missing-table"}));
            continue;
        };
        for column in list(model, "columns") {
            let key = &column["name"];
            let mut issue = |kind: &str| {
                differences.push(json!({"table":name,"column":key,"issue":kind,
                "file":model["file"],"line":column["line"]}))
            };
            let Some(found) = list(table, "columns").iter().find(|c| c["name"] == *key) else {
                issue("missing-column");
                continue;
            };
            let pk = found["pk"].as_u64().unwrap_or(0) > 0;
            if column["primaryKey"] != pk {
                issue("primary-key");
            }
            if !pk && found["required"] == column["optional"] {
                issue("nullability");
            }
            match compatible(
                column["rustType"].as_str().unwrap_or(""),
                found["type"].as_str().unwrap_or(""),
                actual["engine"] == "postgres",
            ) {
                Some(false) => issue("type"),
                None => gaps.push(json!({"table":name,"column":key,"reason":"unmapped Rust type"})),
                _ => {}
            }
            let indexes = list(table, "indexes");
            if column["unique"] == true
                && !pk
                && !indexes.iter().any(|i| {
                    i["unique"] == true && i["partial"] == false && i["columns"] == json!([key])
                })
            {
                issue("missing-unique");
            }
            if column["indexed"] == true
                && !pk
                && !indexes
                    .iter()
                    .any(|i| i["columns"][0] == *key && i["partial"] == false)
            {
                issue("missing-index");
            }
        }
        for c in list(table, "columns") {
            if !list(model, "columns")
                .iter()
                .any(|col| col["name"] == c["name"])
            {
                differences
                    .push(json!({"table":name,"column":c["name"],"issue":"unmodeled-column"}));
            }
        }
    }
    for t in tables {
        if !models.iter().any(|m| m["name"] == t["name"]) {
            differences.push(json!({"table":t["name"],"issue":"unmodeled-table"}));
        }
    }
    json!({"ok":differences.is_empty(),"differences":differences,"gaps":gaps,"tables":tables})
}

fn request(args: &[&str]) -> Result<Value, String> {
    match args {
        [action @ ("verify" | "contention")] => Ok(json!({"action":action})),
        ["explain", table, columns @ ..] if (1..=16).contains(&columns.len()) => {
            for id in std::iter::once(table).chain(columns) {
                if id.is_empty()
                    || id.len() > 128
                    || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                {
                    return Err("Supply simple table and column identifiers only.".into());
                }
            }
            if columns
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != columns.len()
            {
                return Err("Duplicate lookup column".into());
            }
            Ok(json!({"action":"explain","table":table,"columns":columns}))
        }
        _ => Err(super::help_for("db")),
    }
}

fn probe(root: &Path, args: &[&str]) -> Result<Value, String> {
    let input = request(args)?;
    if !root.join("src/tests/db_probe.rs").is_file() {
        return Err("Run cargo rahti generate db-probe in a database project first.".into());
    }
    let _lock = crate::check::test_lock(root)?;
    let output = Command::new(crate::dev_server::cargo_program())
        .current_dir(root)
        .args([
            "test",
            "--lib",
            "rahti_isolated_database_probe",
            "--",
            "--nocapture",
        ])
        .env_remove("DATABASE_URL")
        // It reads SQLite's own catalog.
        .env_remove("RAHTI_TEST_DATABASE_URL")
        .env("RAHTI_DB_PROBE", input.to_string())
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("Isolated SQLite probe failed. Check identifiers and migrations. For PostgreSQL-specific migrations use cargo rahti db verify postgres with PGDATABASE set.".into());
    }
    let observed: Value = String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            line.strip_prefix("RAHTI_DB_RESULT=")
                .and_then(|s| serde_json::from_str(s).ok())
        })
        .ok_or("Probe returned no evidence. Check the db_probe test module.")?;
    let db = database_manifest(root)?;
    let mut result = if args[0] == "verify" {
        verify(&db["catalog"], &observed)
    } else {
        observed
    };
    result["engine"] = json!("sqlite");
    result["configuredBackend"] = db["backend"].clone();
    result["isolated"] = json!(true);
    Ok(result)
}

fn database_manifest(root: &Path) -> Result<Value, String> {
    let manifest: Value = serde_json::from_slice(
        &fs::read(root.join(".rahti/manifest.json"))
            .map_err(|_| "Run cargo check first to build .rahti/manifest.json.")?,
    )
    .map_err(|e| e.to_string())?;
    let db = &manifest["db"];
    if !db["catalog"]["tables"].is_array() {
        return Err("Rebuild with a database-enabled Rahti build dependency.".into());
    }
    Ok(manifest["db"].clone())
}

fn postgres_database(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))
}

// psql owns authentication. Never take a URL on the command line or read
// the application's .env. No query text, credentials or server stderr in reports.
fn verify_postgres(root: &Path) -> Result<Value, String> {
    let db = database_manifest(root)?;
    if db["backend"] != "postgres" {
        return Err("PostgreSQL verification requires a postgres project manifest.".into());
    }
    let name = std::env::var("PGDATABASE").unwrap_or_default();
    if !postgres_database(&name) {
        return Err("Set PGDATABASE to a simple database name, not a URL. Configure the connection with libpq environment variables.".into());
    }
    let output = Command::new("psql")
        .args([
            "-X",
            "-qAtw",
            "-v",
            "ON_ERROR_STOP=1",
            "-c",
            include_str!("postgres_catalog.sql"),
        ])
        .env("PGDATABASE", name)
        .env("PGCONNECT_TIMEOUT", "5")
        .env("PGCLIENTENCODING", "UTF8")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| "Cannot start psql. Install PostgreSQL client tools and check PATH.")?;
    if !output.status.success() {
        return Err("PostgreSQL catalog read failed. Check psql -X -w, connection settings and catalog permissions.".into());
    }
    let mut observed: Value = serde_json::from_slice(&output.stdout)
        .map_err(|_| "Invalid PostgreSQL catalog response.")?;
    if !observed["tables"].is_array() {
        return Err("Missing PostgreSQL table metadata.".into());
    }
    observed["engine"] = json!("postgres");
    let mut report = verify(&db["catalog"], &observed);
    report["engine"] = json!("postgres");
    report["configuredBackend"] = db["backend"].clone();
    report["isolated"] = json!(false);
    report["schema"] = json!("public");
    Ok(report)
}

// Keep predicates, query text, literals and arbitrary plan properties out of reports.
fn plan(engine: &str, input: impl std::io::Read) -> Result<Value, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    input
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("Plan exceeds 1 MiB".into());
    }
    let root: Value = serde_json::from_slice(&bytes).map_err(|_| "Expected JSON EXPLAIN output")?;
    let pg = engine == "postgres";
    let first = match engine {
        "postgres" => root.pointer("/0/Plan").or_else(|| root.get("Plan")),
        "mysql" => root.get("query_block"),
        _ => None,
    }
    .ok_or("Expected a PostgreSQL Plan or MySQL query_block")?;
    let mut pending = vec![first];
    let mut nodes = Vec::new();
    while let Some(node) = pending.pop() {
        if let Some(values) = node.as_array() {
            pending.extend(values.iter().rev());
            continue;
        }
        let Some(object) = node.as_object() else {
            continue;
        };
        if pg {
            pending.extend(list(node, "Plans").iter().rev());
        } else {
            pending.extend(object.values().filter(|v| v.is_object() || v.is_array()));
        }
        let Some(op) = node[if pg { "Node Type" } else { "access_type" }].as_str() else {
            continue;
        };
        let scan = matches!(op, "Seq Scan" | "ALL" | "index");
        let text = |key: &str| {
            node[key].as_str().filter(|s| {
                s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
        };
        let operation = op
            .chars()
            .all(|c| c.is_ascii_alphabetic() || c == ' ')
            .then_some(op);
        let estimated = node[if pg {
            "Plan Rows"
        } else {
            "rows_examined_per_scan"
        }]
        .as_u64();
        let actual = node["Actual Rows"].as_f64();
        let loops = node["Actual Loops"].as_u64();
        let mismatch = actual
            .zip(estimated.map(|n| n as f64))
            .filter(|_| loops != Some(0))
            .is_some_and(|(a, b)| a.max(b) >= 10. && a.max(b) / a.min(b).max(1.) >= 10.);
        let repeated = loops.is_some_and(|n| n >= 10);
        let mut suggestions = vec![];
        if mismatch {
            suggestions
                .push("Check statistics and predicate selectivity against the observed row count.");
        }
        if repeated {
            suggestions.push("Inspect the parent join and per-loop cost. Loops inside a plan are not application round trips.");
        }
        if scan {
            suggestions
                .push("Compare selectivity and existing index prefixes before adding an index.");
        }
        nodes.push(json!({"operation":operation,"scan":scan,"table":text(if pg{"Relation Name"}else{"table_name"}),
            "index":text(if pg{"Index Name"}else{"key"}),
            "estimatedRows":estimated,"actualRows":actual,"loops":loops,
            "actualTotalMs":node["Actual Total Time"].as_f64(),
            "rowsRemovedByFilter":node["Rows Removed by Filter"].as_u64(),
            "rowsProducedPerJoin":node["rows_produced_per_join"].as_u64(),
            "filteredPercent":node["filtered"].as_str().and_then(|s|s.parse::<f64>().ok()).filter(|v|(0.0..=100.).contains(v)),
            "estimateMismatch":mismatch,"suggestions":suggestions,
            "advice":scan.then_some("Compare selectivity and existing index prefixes against the lookup. A small table can favor a scan.")}));
        if nodes.len() > 512 {
            return Err("Plan exceeds 512 operations".into());
        }
    }
    if nodes.is_empty() {
        return Err("No recognized plan nodes".into());
    }
    let scans = nodes.iter().filter(|n| n["scan"] == true).count();
    Ok(json!({"engine":engine,"nodes":nodes,"scans":scans}))
}

fn compare_plans(engine: &str, before: &str, after: &str) -> Result<Value, String> {
    let read = |path: &str| {
        let file = fs::File::open(path).map_err(|_| "Cannot open saved plan")?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err(String::from("Use a regular plan file."));
        }
        plan(engine, file)
    };
    let a = read(before)?;
    let b = read(after)?;
    let delta = b["scans"].as_i64().unwrap() - a["scans"].as_i64().unwrap();
    Ok(
        json!({"engine":engine,"before":a,"after":b,"scanDelta":delta,
        "scope":"Compare the same workload and data. Fewer scans do not establish a latency improvement."}),
    )
}

pub fn run(args: &[&str]) -> Result<(), String> {
    let root = Path::new(".");
    let json = args.last() == Some(&"--json");
    let args = args.strip_suffix(&["--json"]).unwrap_or(args);
    let result = match args {
        [
            "compare-plans",
            engine @ ("postgres" | "mysql"),
            before,
            after,
        ] => compare_plans(engine, before, after)?,
        ["verify", "postgres"] => verify_postgres(root)?,
        ["plan", engine] => plan(engine, std::io::stdin().lock())?,
        ["snapshot"] => exercises::database_snapshot(root, true)?,
        ["compare"] => exercises::database_snapshot(root, false)?,
        ["history"] => exercises::database_history(root)?,
        _ => probe(root, args)?,
    };
    if json {
        println!("{result}");
    } else {
        println!("{result:#}");
    }
    if result["ok"] == false {
        return Err("Database verification found schema differences.".into());
    }
    Ok(())
}
