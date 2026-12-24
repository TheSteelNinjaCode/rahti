//! Isolated test database for cargo rahti db and generated round-trip tests.
use crate::rahti::serde_json::{Value, json};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, QueryResult,
    Statement, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Names a PostgreSQL or MySQL test server, `postgres://` or `mysql://`, to
/// run the generated tests on instead of SQLite. Its account has to be able
/// to create a database. DATABASE_URL is never read.
const SERVER: &str = "RAHTI_TEST_DATABASE_URL";

struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `run` on a database of its own with every migration applied.
pub(super) async fn isolated<T>(run: impl AsyncFnOnce(&DatabaseConnection) -> T) -> T {
    empty(async |db| {
        crate::migrations::Migrator::up(db, None).await.unwrap();
        run(db).await
    })
    .await
}

/// `run` on a database of its own with nothing in it: a new one on the test
/// server, dropped afterwards, or a SQLite file when none is named.
pub(super) async fn empty<T>(run: impl AsyncFnOnce(&DatabaseConnection) -> T) -> T {
    let server = std::env::var(SERVER).unwrap_or_default();
    if server.is_empty() {
        return scratch(run).await;
    }
    let scheme = server.split_once("://").map_or("", |(scheme, _)| scheme);
    let options = match scheme {
        "postgres" | "postgresql" => "",
        "mysql" | "mariadb" => " CHARACTER SET utf8mb4",
        _ => panic!("{SERVER} has to start with postgres:// or mysql://"),
    };
    let name = format!("rahti_test_{}", unique());
    let admin = connect(&server).await;
    admin
        .execute_unprepared(&format!("CREATE DATABASE {name}{options}"))
        .await
        .unwrap();
    let db = connect(&on(&server, &name)).await;
    let result = caught(run(&db)).await;
    db.close().await.unwrap();
    admin
        .execute_unprepared(&format!("DROP DATABASE {name}"))
        .await
        .unwrap();
    admin.close().await.unwrap();
    result.unwrap_or_else(|panic| resume_unwind(panic))
}

/// The server's address with another database in it.
fn on(server: &str, database: &str) -> String {
    let (address, options) = match server.split_once('?') {
        Some((address, options)) => (address, format!("?{options}")),
        None => (server, String::new()),
    };
    let host = address.find("://").unwrap() + 3;
    let end = address[host..]
        .find('/')
        .map_or(address.len(), |at| host + at);
    format!("{}/{database}{options}", &address[..end])
}

/// What the future returns, or what it panicked with, so that a failed test
/// leaves no database behind.
async fn caught<T>(run: impl Future<Output = T>) -> std::thread::Result<T> {
    let mut run = std::pin::pin!(run);
    std::future::poll_fn(|context| {
        match catch_unwind(AssertUnwindSafe(|| run.as_mut().poll(context))) {
            Ok(poll) => poll.map(Ok),
            Err(panic) => std::task::Poll::Ready(Err(panic)),
        }
    })
    .await
}

async fn connect(url: &str) -> DatabaseConnection {
    let mut options = ConnectOptions::new(url);
    options
        .sqlx_logging(false)
        .min_connections(1)
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(10));
    // The address can hold a password, and some errors repeat it.
    Database::connect(options)
        .await
        .unwrap_or_else(|error| panic!("{}", error.to_string().replace(url, "the test database")))
}

fn unique() -> String {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("{nonce}_{}_{count}", std::process::id())
}

// The probe reads SQLite's own catalog and plans, whatever server is named.
async fn scratch<T>(run: impl AsyncFnOnce(&DatabaseConnection) -> T) -> T {
    let path = std::env::temp_dir().join(format!("rahti-probe-{}.db", unique()));
    std::fs::File::create_new(&path).unwrap();
    let _scratch = Scratch(path.clone());
    let db = connect(&format!(
        "sqlite://{}?mode=rw",
        path.display().to_string().replace('\\', "/")
    ))
    .await;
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
    use crate::rahti::database_metrics::{acquire, measure, transaction};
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

#[test]
fn a_test_database_replaces_the_one_in_the_servers_address() {
    for (server, expected) in [
        ("mysql://root@db:33", "mysql://root@db:33/t"),
        ("mysql://root@db/", "mysql://root@db/t"),
        ("postgres://u:p@db/app?ssl=no", "postgres://u:p@db/t?ssl=no"),
        ("postgres://u@db?host=/run", "postgres://u@db/t?host=/run"),
    ] {
        assert_eq!(on(server, "t"), expected);
    }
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
