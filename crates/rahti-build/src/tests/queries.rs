use super::super::{array, line, route, short, source, text};
use super::*;

/// The context of `page.rs` in a crate of the files given, with each file
/// it waits on indexed too.
fn crate_of(files: &[(&str, &str)]) -> Value {
    let tree = crate::tree::Tree::new("queries");
    for (name, code) in files {
        tree.file(name, code);
    }
    let mut sources = Default::default();
    let mut out = json!({});
    for (name, code) in files {
        let path = tree.path().join(name).to_string_lossy().replace('\\', "/");
        let mut scope = crate::shapes::Scope::new(&mut sources, &path);
        let key = if *name == "page.rs" { "page" } else { &path };
        out[key] = source(
            key,
            &syn::parse_file(code).unwrap(),
            &BTreeMap::new(),
            &mut scope,
        );
    }
    out
}

fn one(code: &str) -> Value {
    crate_of(&[("page.rs", code)])["page"].clone()
}

fn queries(info: &Value) -> Vec<Value> {
    array(info, "blocks")
        .iter()
        .flat_map(|block| array(block, "database").to_vec())
        .collect()
}

fn manifest(files: Value) -> Value {
    json!({"generatedBy":"rahti-build","routes":[{"url":"/","kind":"page","file":"page"}],
        "context":{"version":1,"files":files,"sockets":{}},"sockets":[],"rpcContracts":[],
        "db":{"catalog":{"tables":[
            {"name":"movement","module":"movement","relations":[],"columns":[{"name":"unit_id"}]},
            {"name":"unit","module":"unit","relations":[]}]}}})
}

#[test]
fn futures_joined_in_a_macro_are_waits() {
    let info = one("async fn page() {
        tokio::try_join!(
            item::Entity::find().all(db()),
            async { unit::Entity::find().count(db()).await },
        );
        futures::join!(biased; item::Entity::find().one(db()));
        let kept = unit::Entity::find().all(db());
        tokio::join!(kept);
    }");
    let found = queries(&info);
    let sites: Vec<_> = found
        .iter()
        .map(|q| {
            (
                q["entityModule"].as_str().unwrap(),
                q["method"].as_str().unwrap(),
                q["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        sites,
        [
            ("item", "all", 3),
            ("unit", "count", 4),
            ("item", "one", 6),
            ("unit", "all", 7)
        ]
    );
    assert!(found.iter().all(|q| q["concurrent"] == true));
    assert!(array(&info, "gaps").is_empty());
}

#[test]
fn a_macro_that_waits_and_cannot_be_read_is_named_and_others_are_not() {
    let info = one(r#"async fn page() {
        tokio::select! { row = load() => row, _ = stop() => return };
        custom! { rows <- fetch().await };
        println!("{}", 1);
        matches!(value, Some(_));
        html! { <p>@{load().await}</p> }
    }"#);
    let gaps = array(&info, "gaps");
    assert_eq!(gaps.len(), 2, "{gaps:?}");
    assert!(gaps[0].as_str().unwrap().starts_with("select! at line 2"));
    assert!(gaps[1].as_str().unwrap().starts_with("custom! at line 3"));
}

#[test]
fn a_query_is_followed_through_variables_aliases_and_transactions() {
    let info = one("use crate::models::movement::Entity as Movements;
    async fn page(conn: &impl ConnectionTrait) {
        let mut query = Movements::find();
        query = query.filter(on);
        let page = query.limit(5);
        page.all(crate::db::db()).await?;
        Movements::find().all(conn).await?;
        let txn = db().begin().await?;
        Update::many(it).exec(&txn).await?;
        network.all(client).await;
    }");
    let found = queries(&info);
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(found[0]["entityModule"], "movement");
    assert_eq!(found[0]["allWithoutLimit"], false);
    assert_eq!(found[1]["wholeTable"], true);
    assert_eq!(found[2]["method"], "exec");
    assert_eq!(found[2]["transaction"], true);
}

#[test]
fn a_filter_or_a_grouping_is_not_a_whole_table() {
    let info = one("async fn page() {
        unit::Entity::find().filter(on).all(db()).await;
        unit::Entity::find().select_only().group_by(day).all(db()).await;
        unit::Entity::find_by_id(1).all(db()).await;
    }");
    for query in queries(&info) {
        assert_eq!(query["allWithoutLimit"], true);
        assert!(query["wholeTable"].is_null(), "{query}");
    }
}

#[test]
fn only_reads_that_need_nothing_of_each_other_can_go_together() {
    let runs = |body: &str| {
        let info = one(&format!("async fn page() {{\n{body}\n}}"));
        array(&info["blocks"][0], "sequential")
            .iter()
            .map(|run| run.as_array().unwrap().len())
            .collect::<Vec<_>>()
    };
    let a = "let a = unit::Entity::find().all(db()).await?;";
    let b = "let b = movement::Entity::find().limit(9).all(db()).await?;";
    assert_eq!(runs(&format!("{a}\nlet n = 1;\n{b}")), [2]);
    assert_eq!(
        runs(&format!(
            "{a} {b} let c = unit::Entity::find().count(db()).await?;"
        )),
        [3]
    );
    // The second needs the first, directly and through another name.
    let uses = "let b = movement::Entity::find().filter(is_in(ids)).all(db()).await?;";
    assert!(
        runs(&format!(
            "let ids = unit::Entity::find().all(db()).await?; {uses}"
        ))
        .is_empty()
    );
    assert!(runs(&format!("{a} let ids = keys(&a); {uses}")).is_empty());
    // Something between them decides whether the second runs.
    assert!(runs(&format!("{a} if a.is_empty() {{ return; }} {b}")).is_empty());
    assert!(
        runs(&format!(
            "let Some(a) = unit::Entity::find().one(db()).await? else {{ return; }}; {b}"
        ))
        .is_empty()
    );
    // A write, a branch, a transaction, or a wait nobody can name.
    assert!(runs(&format!("{a} row.insert(db()).await?; {b}")).is_empty());
    assert!(
        runs(&format!(
            "{a} if x {{ unit::Entity::find().all(db()).await?; }}"
        ))
        .is_empty()
    );
    assert!(
        runs("let t = db().begin().await?; let a = unit::Entity::find().all(&t).await?; let b = unit::Entity::find().one(&t).await?;")
            .is_empty()
    );
    assert!(runs(&format!("{a} network.send().await; {b}")).is_empty());
    // A join is one wait.
    assert!(
        runs("let (a, b) = tokio::try_join!(unit::Entity::find().all(db()), unit::Entity::find().one(db()))?;")
            .is_empty()
    );
}

#[test]
fn a_page_reports_the_query_behind_its_helpers() {
    let files = crate_of(&[
        ("lib.rs", "mod inventory; mod store;"),
        (
            "store.rs",
            "pub struct Data; impl Data {
                pub async fn catalog(&self) { unit::Entity::find().all(db()).await; }
                pub async fn save(&self) { row.insert(db()).await; }
            }",
        ),
        (
            "inventory.rs",
            "use crate::store::Data;
            pub async fn overview() { movements(&Data).await; }
            async fn movements(data: &Data) {
                let units = data.catalog().await;
                let rows = movement::Entity::find().all(db()).await;
            }
            pub async fn unused() { unit::Entity::find().all(db()).await; }",
        ),
        (
            "page.rs",
            "async fn page() { crate::inventory::overview().await; }",
        ),
    ]);
    let m = manifest(files);
    let view = route(&m, "/", &Value::Null).unwrap();
    let candidates = array(&view["database"], "candidates");
    assert_eq!(candidates.len(), 2, "{candidates:?}");
    assert!(
        candidates[0]["file"]
            .as_str()
            .unwrap()
            .ends_with("inventory.rs")
    );
    assert_eq!(candidates[0]["line"], 5);
    assert_eq!(candidates[0]["table"], "movement");
    assert!(
        candidates[1]["file"]
            .as_str()
            .unwrap()
            .ends_with("store.rs")
    );
    let names: Vec<_> = array(&view, "serverCalls")
        .iter()
        .map(|c| &c["name"])
        .collect();
    assert_eq!(names, ["overview", "movements", "catalog"]);

    // The table that grows comes before the one that does not, and the
    // reads that could go together are not hidden behind them.
    let findings = array(&view, "findings");
    let codes: Vec<_> = findings
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        ["whole-table-read", "sequential-reads", "whole-table-read"]
    );
    assert_eq!(findings[0]["message"], "Reads every row of `movement`");
    assert_eq!(findings[1]["line"], 4);

    let brief = short("context", &view).unwrap();
    assert!(line(&brief).starts_with("{\"findings\":[{"));
    let said = text(&brief, "cargo rahti context / --full");
    assert!(said.starts_with("1. Reads every row of `movement` [whole-table-read] "));
    assert!(said.contains("inventory.rs:5\n   Next: "), "{said}");
    assert!(said.ends_with("full: cargo rahti context / --full\n"));
}

#[test]
fn a_helper_that_writes_is_never_offered_to_run_at_the_same_time() {
    let run = |called: &str| {
        let m = manifest(crate_of(&[
            ("lib.rs", "mod store; mod auth;"),
            (
                "store.rs",
                "pub async fn read() { unit::Entity::find().one(db()).await; }
                 pub async fn write() { row.insert(db()).await; }
                 pub async fn other() { send().await; }",
            ),
            (
                "auth.rs",
                "pub async fn user() { unit::Entity::find().one(db()).await; }",
            ),
            (
                "page.rs",
                &format!(
                    "async fn page() {{ let a = crate::{called}().await; let b = crate::store::read().await; }}"
                ),
            ),
        ]));
        let view = route(&m, "/", &Value::Null).unwrap();
        array(&view["database"], "sequential").len()
    };
    assert_eq!(run("store::read"), 1);
    assert_eq!(run("store::write"), 0);
    assert_eq!(run("store::other"), 0);
    assert_eq!(run("auth::user"), 0);
}

#[test]
fn a_cached_closure_and_an_impl_in_another_file_are_followed() {
    let m = manifest(crate_of(&[
        ("lib.rs", "mod cache; mod inventory;"),
        (
            "cache.rs",
            "pub struct Snapshot; pub fn snapshot() -> Arc<Snapshot> { Snapshot }",
        ),
        (
            "inventory.rs",
            "use crate::cache::Snapshot;
            impl Snapshot { pub async fn catalog(&self) { unit::Entity::find().all(db()).await; } }
            pub async fn overview(id: i32) {
                let data = crate::cache::snapshot();
                data.cell.get_or_try_init(|| load(&data)).await
            }
            async fn load(data: &Snapshot) {
                let mut query = movement::Entity::find();
                if let Some(id) = id { query = query.filter(id); }
                tokio::try_join!(query.all(db()), data.catalog());
            }",
        ),
        (
            "page.rs",
            "async fn page() { crate::inventory::overview(1).await; }",
        ),
    ]));
    let view = route(&m, "/", &Value::Null).unwrap();
    let said: Vec<_> = array(&view, "findings")
        .iter()
        .map(|f| (f["line"].as_u64().unwrap(), f["message"].as_str().unwrap()))
        .collect();
    assert_eq!(
        said,
        [
            (
                10,
                "Can read every row of `movement`: only a branch adds a filter or a limit"
            ),
            (2, "Reads every row of `unit`")
        ]
    );
}

#[test]
fn a_write_in_a_loop_is_told_to_be_one_write() {
    let m = manifest(crate_of(&[(
        "page.rs",
        "async fn page() { for row in rows {
            let mut one: unit::ActiveModel = row.into();
            one.update(db()).await;
        } }",
    )]));
    let view = route(&m, "/", &Value::Null).unwrap();
    assert_eq!(view["findings"][0]["code"], "write-in-loop");
    assert_eq!(
        view["findings"][0]["message"],
        "Sends `update` on `unit` once for each turn of a loop"
    );
}

/// Two writes that commit apart can be half done. A transaction, one the
/// caller may have begun, a branch and a guard are not that.
#[test]
fn writes_that_commit_apart_are_found_through_a_helper() {
    let store = "pub async fn refresh(conn: &impl ConnectionTrait) {
            unit::Entity::find().filter(x).all(conn).await;
            made.update(conn).await;
            unit::Entity::delete_by_id(1).exec(conn).await;
        }
        pub async fn look() { unit::Entity::find().one(db()).await; }";
    let codes = |body: &str| {
        let m = manifest(crate_of(&[
            ("lib.rs", "mod store;"),
            ("store.rs", store),
            ("page.rs", &format!("async fn page() {{\n{body}\n}}")),
        ]));
        let view = route(&m, "/", &Value::Null).unwrap();
        array(&view["database"], "splitWrites").to_vec()
    };
    let found = codes(
        "movement::Entity::delete_by_id(id).exec(db()).await?;
        crate::store::refresh(db()).await?;",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["line"], 2);
    assert_eq!(found[0]["lines"], json!([2, 3]));
    assert_eq!(found[0]["writes"], json!(["movement", "refresh"]));

    for whole in [
        "let txn = db().begin().await?;
        movement::Entity::delete_by_id(id).exec(&txn).await?;
        crate::store::refresh(&txn).await?;
        txn.commit().await?;",
        "movement::Entity::delete_by_id(id).exec(db()).await?;
        crate::store::look().await?;",
        "if known { movement::Entity::delete_by_id(id).exec(db()).await?; return Ok(()); }
        crate::store::refresh(db()).await?;",
        "if known { movement::Entity::delete_by_id(id).exec(db()).await?; }
        else { crate::store::refresh(db()).await?; }",
    ] {
        assert!(codes(whole).is_empty(), "{whole}");
    }
}

#[test]
fn what_a_loop_goes_through_is_asked_for_once() {
    let info = one("async fn page() {
        for unit in unit::Entity::find().filter(x).all(db()).await? {
            item::Entity::find().one(db()).await?;
        }
    }");
    let turns: Vec<_> = queries(&info).iter().map(|q| q["inLoop"].clone()).collect();
    assert_eq!(turns, [json!(false), json!(true)]);
}

#[test]
fn a_loop_around_a_helper_is_a_loop_around_its_query() {
    let m = manifest(crate_of(&[
        ("lib.rs", "mod store;"),
        (
            "store.rs",
            "pub async fn read() { unit::Entity::find().one(db()).await; }",
        ),
        (
            "page.rs",
            "async fn page() { for id in ids { crate::store::read().await; } }",
        ),
    ]));
    let view = route(&m, "/", &Value::Null).unwrap();
    assert_eq!(view["findings"][0]["code"], "query-in-loop");
}

#[test]
fn an_icon_is_a_component_and_a_missing_one_is_reported_once() {
    let tree = crate::tree::Tree::new("icons");
    tree.file("lib.rs", "mod icons;");
    tree.file(
        "icons.rs",
        "::rahti_icons::icon! { /// The arrow.\n Arrow { name: \"arrow\", attrs: [], body: \"\" } }",
    );
    let mut sources = Default::default();
    let path = tree.path().join("page.rs");
    tree.file("page.rs", "use crate::icons::{Arrow, Missing};");
    let mut scope = crate::shapes::Scope::new(&mut sources, &path.to_string_lossy());
    let (file, name) = scope.component("Arrow").unwrap();
    assert!(file.ends_with("icons.rs"));
    assert_eq!(name, "Arrow");
    assert!(scope.component("Missing").is_none());

    let call = json!({"kind":"tag","tag":"Missing","line":3});
    let m = manifest(json!({"page":{"blocks":[{"function":"page","calls":[call,call]}]}}));
    let report = super::super::diagnose(&m, &Value::Null).unwrap();
    assert_eq!(array(&report, "contractGaps").len(), 1);
    assert_eq!(array(&report["contractGaps"][0], "sites").len(), 2);
}

#[test]
fn a_short_report_stays_short_however_many_routes_there_are() {
    let routes: Vec<_> = (0..200)
        .map(|n| {
            json!({"pattern":format!("/{n}"),"file":"src/app/page.rs","findings":[
            {"code":"whole-table-read","file":"src/a.rs","line":4,"message":"Reads","next":"Limit"},
            {"code":"no-test","file":"src/app/page.rs","message":format!("No test names /{n}"),"next":"Add"}]})
        })
        .collect();
    let names: Vec<_> = (0..200).map(|n| format!("/{n}")).collect();
    let view = json!({"routes":routes,"verification":{"withoutTestReference":names}});
    let brief = short("verification", &view).unwrap();
    // One place is one finding, with the routes that reach it counted.
    assert_eq!(brief["findings"][0]["code"], "whole-table-read");
    assert_eq!(array(&brief["findings"][0], "routes").len(), 13);
    assert_eq!(brief["findings"][0]["routes"][12], "and 188 more");
    assert_eq!(brief["moreFindings"], 198);
    assert!(line(&brief).len() < 2_000, "{}", line(&brief).len());
    assert!(short("inspect", &view).is_none());
}

#[test]
fn a_write_without_a_session_leads_the_security_report() {
    let view = json!({"guards":[{"name":"save","authRequired":false}],"unknown":["validation"],
        "database":{"tables":[{"name":"orders","file":"m.rs","readers":[],"writers":[
            {"file":"src/a.rs","line":9,"function":"save","rpcCandidates":[{"line":4,"authRequired":false}]},
            {"file":"src/b.rs","line":9,"function":"keep","rpcCandidates":[{"line":4,"authRequired":true}]}]}]}});
    let brief = short("security", &view).unwrap();
    assert_eq!(array(&brief, "findings").len(), 1);
    assert_eq!(brief["findings"][0]["code"], "unguarded-write");
    assert_eq!(brief["findings"][0]["line"], 4);
    assert_eq!(brief["unknown"], json!(["validation"]));
}
