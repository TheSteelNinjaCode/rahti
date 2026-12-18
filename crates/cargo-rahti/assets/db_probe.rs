//! Isolated test database for cargo rahti db and generated round-trip tests.
use rahti::serde_json::{Value, json};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, QueryResult,
    Statement, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub(super) async fn isolated<T>(run: impl AsyncFnOnce(&DatabaseConnection) -> T) -> T {
    scratch(async |db| {
        crate::migrations::Migrator::up(db, None).await.unwrap();
        run(db).await
    })
    .await
}

// The probe's own fixture is portable. Application migrations may be
// PostgreSQL-specific, so reserve them for explicit schema and lookup probes.
async fn scratch<T>(run: impl AsyncFnOnce(&DatabaseConnection) -> T) -> T {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("rahti-probe-{}-{nonce}.db", std::process::id()));
    std::fs::File::create_new(&path).unwrap();
    let _scratch = Scratch(path.clone());
    let url = format!(
        "sqlite://{}?mode=rw",
        path.display().to_string().replace('\\', "/")
    );
    let mut options = ConnectOptions::new(url);
    options
        .sqlx_logging(false)
        .min_connections(1)
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(10));
    let db = Database::connect(options).await.unwrap();
    let result = run(&db).await;
    db.close().await.unwrap();
    drop(_scratch);
    result
}

async fn rows(
    db: &impl ConnectionTrait,
    sql: &str,
    values: Vec<sea_orm::Value>,
) -> Vec<QueryResult> {
    db.query_all_raw(Statement::from_sql_and_values(
        DbBackend::Sqlite,
        sql,
        values,
    ))
    .await
    .unwrap()
}

fn text(row: &QueryResult, key: &str) -> String {
    row.try_get("", key).unwrap()
}
fn number(row: &QueryResult, key: &str) -> i64 {
    row.try_get("", key).unwrap()
}

async fn schema(db: &DatabaseConnection) -> Value {
    let mut tables = Vec::new();
    for row in rows(db,"SELECT name FROM sqlite_schema WHERE type='table' AND name NOT GLOB 'sqlite_*' AND name <> 'seaql_migrations' ORDER BY name",vec![]).await{
        let name=text(&row,"name");
        let columns=rows(db,"SELECT * FROM pragma_table_info(?) ORDER BY cid",vec![name.clone().into()]).await.into_iter().map(|c|{
            json!({"name":text(&c,"name"),"type":text(&c,"type"),"required":number(&c,"notnull")==1,"pk":number(&c,"pk")})
        }).collect::<Vec<_>>();
        let mut indexes=Vec::new();
        for idx in rows(db,"SELECT * FROM pragma_index_list(?) ORDER BY seq",vec![name.clone().into()]).await{
            let index=text(&idx,"name");
            let keys=rows(db,"SELECT name FROM pragma_index_info(?) ORDER BY seqno",vec![index.clone().into()]).await.into_iter()
                .map(|r|r.try_get::<Option<String>>("","name").unwrap()).collect::<Vec<_>>();
            indexes.push(json!({"name":index,"unique":number(&idx,"unique")==1,"partial":number(&idx,"partial")==1,"columns":keys}));
        }
        tables.push(json!({"name":name,"columns":columns,"indexes":indexes}));
    }
    json!({"tables":tables})
}

async fn explain(db: &DatabaseConnection, request: &Value) -> Value {
    let table = request["table"].as_str().unwrap();
    let columns = request["columns"].as_array().unwrap();
    let names = rows(
        db,
        "SELECT name FROM pragma_table_info(?)",
        vec![table.into()],
    )
    .await;
    let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let mut filters = Vec::new();
    for column in columns {
        let key = column.as_str().unwrap();
        assert!(
            names.iter().any(|n| text(n, "name") == key),
            "Unknown lookup column"
        );
        filters.push(format!("{} = ?", quote(key)));
    }
    assert!(!filters.is_empty());
    let sql = format!(
        "EXPLAIN QUERY PLAN SELECT * FROM {} WHERE {}",
        quote(table),
        filters.join(" AND ")
    );
    let tx = db.begin().await.unwrap();
    let evaluate = async |statement: &str| {
        rows(
            &tx,
            statement,
            vec![sea_orm::Value::Int(None); columns.len()],
        )
        .await
        .into_iter()
        .map(|r| text(&r, "detail"))
        .collect::<Vec<_>>()
    };
    let plan = evaluate(&sql).await;
    let scan = plan.iter().any(|s| s.starts_with("SCAN "));
    let mut candidate = Value::Null;
    if scan {
        let keys = columns
            .iter()
            .map(|c| quote(c.as_str().unwrap()))
            .collect::<Vec<_>>()
            .join(", ");
        let index = format!(
            "CREATE INDEX rahti_candidate_{} ON {} ({keys})",
            std::process::id(),
            quote(table)
        );
        tx.execute_unprepared(&index).await.unwrap();
        // Force a fresh prepare after changing the schema, even on a cached connection.
        let after = evaluate(&format!("{sql} /* candidate */")).await;
        candidate = json!({"columns":columns,"plan":after,"avoidsScan":!after.iter().any(|s|s.starts_with("SCAN "))});
    }
    tx.rollback().await.unwrap();
    let advice = if scan && candidate["avoidsScan"] != true {
        "The candidate did not remove the scan. Inspect the workload before changing indexes."
    } else if scan {
        "Test an index on the equality columns with representative data. Compare write cost and the plan before keeping it."
    } else {
        "Inspect the chosen search path and existing index coverage before adding an index."
    };
    json!({"table":table,"columns":columns,"plan":plan,"scan":scan,"candidate":candidate,"advice":advice})
}

async fn contention(db: &DatabaseConnection) -> Value {
    use rahti::database_metrics::{acquire, measure, transaction};
    let pool = db.get_sqlite_connection_pool();
    let first = pool.acquire().await.unwrap();
    let second = pool.acquire().await.unwrap();
    let (_, timings) = measure(async {
        let release = async {
            tokio::time::sleep(Duration::from_millis(25)).await;
            drop(first);
        };
        let (waiting, ()) = tokio::join!(acquire(pool.acquire()), release);
        drop(waiting.unwrap());
        drop(second);
        db.execute_unprepared("CREATE TABLE rahti_probe_lock (id INTEGER PRIMARY KEY)")
            .await
            .unwrap();
        let (signal, ready) = tokio::sync::oneshot::channel();
        let holder = transaction(async {
            let tx = db.begin().await?;
            tx.execute_unprepared("INSERT INTO rahti_probe_lock VALUES (1)")
                .await?;
            signal.send(()).unwrap();
            tokio::time::sleep(Duration::from_millis(25)).await;
            tx.rollback().await
        });
        let writer = async {
            ready.await.unwrap();
            transaction(async {
                let tx = db.begin().await?;
                tx.execute_unprepared("INSERT INTO rahti_probe_lock VALUES (2)")
                    .await?;
                tx.rollback().await
            })
            .await
        };
        let (a, b) = tokio::join!(holder, writer);
        a.unwrap();
        b.unwrap();
    })
    .await;
    json!({"poolLimit":2,"holdMs":25,"acquisition":timings.acquisition,"transactions":timings.transactions})
}

#[tokio::test]
async fn rahti_isolated_database_probe() {
    let Ok(input) = std::env::var("RAHTI_DB_PROBE") else {
        scratch(async |db| {
            db.execute_unprepared("CREATE TABLE rahti_probe_fixture (lookup_value INTEGER)")
                .await
                .unwrap();
            let test = json!({"table":"rahti_probe_fixture","columns":["lookup_value"]});
            let evidence = explain(db, &test).await;
            assert_eq!(evidence["scan"], true);
            assert_eq!(evidence["candidate"]["avoidsScan"], true);
            let installed = schema(db).await;
            let fixture = installed["tables"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == "rahti_probe_fixture")
                .unwrap();
            assert_eq!(fixture["indexes"], json!([]));
        })
        .await;
        return;
    };
    let request: Value = rahti::serde_json::from_str(&input).unwrap();
    let result = isolated(async |db| match request["action"].as_str() {
        Some("verify") => schema(db).await,
        Some("explain") => explain(db, &request).await,
        Some("contention") => contention(db).await,
        _ => panic!("Unknown database probe"),
    })
    .await;
    println!("RAHTI_DB_RESULT={result}");
}
