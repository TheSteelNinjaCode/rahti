use super::*;

fn fixture() -> Value {
    json!({"generatedBy":"rahti-build","routes":[
        {"url":"/items/{*rest}","kind":"page","file":"deep"},
        {"url":"/items/{id}","kind":"page","file":"page"},
        {"url":"/items/new","kind":"page","file":"new"}],
        "layouts":[{"file":"layout","wraps":["/items/{id}","/other"]}],
        "loading":[{"file":"loading","covers":"/items"},{"file":"other","covers":"/item"}],
        "context":{"version":1,"files":{
            "page":{"blocks":[{"function":"page","calls":[{"file":"cards","name":"Card"}]}]},
            "cards":{"definitions":[{"name":"Card"},{"name":"Body"}],
                "blocks":[{"function":"Card","calls":[{"file":"cards","name":"Body"},{"file":"page","name":"Recursive"}]}]},
            "layout":{},"loading":{},"new":{},"deep":{}
        },"sockets":{"echo":{"args":"{}","send":"number","receive":"number","contractComplete":true}}},
        "sockets":[{"name":"echo","file":"cards","auth":true}],
        "rpcContracts":[{"file":"page","name":"save","authRequired":true},{"file":"new","name":"save"}]})
}

#[test]
fn private_visit_guidance_requires_current_policy_and_only_suggests_sign_in() {
    let mut m = fixture();
    let sign_in = json!({"name":"sign_in","scope":"page","urls":["/items/new"],"file":"new","authRequired":false,
        "response":{"transport":"json"},"payload":{"typescript":"{ login: string }","schemaStatus":"resolved","example":"never-print"}});
    let mut register = sign_in.clone();
    register["name"] = json!("sign_up");
    let mut guarded = sign_in.clone();
    guarded["authRequired"] = json!(true);
    m["rpcContracts"] = json!([register, guarded, sign_in]);
    let mut status = json!({"running":true,"stale":false,"pagePolicies":[
        {"pattern":"/items/{id}","policy":"private"},{"pattern":"/items/new","policy":"sign-in"}],
        "browser":{"routes":[{"route":"/items/new","animationFrame":true},{"route":"/items/7","animationFrame":false}]}});
    let note = private_visit::pending(&m, &status).unwrap();
    assert_eq!(note["routes"], json!(["/items/{id}"]));
    assert_eq!(array(&note, "signInCandidates").len(), 1);
    let hint = note["next"].as_str().unwrap();
    assert!(
        hint.contains("--sign-in /items/new sign_in")
            && hint.contains("--browser-session")
            && hint.contains("login: string")
    );
    assert!(!note.to_string().contains("never-print"));
    assert!(private_page(&m, &status, "/items/7?tag=a"));
    assert!(!private_page(&m, &status, "/items/new"));
    let view = route(&m, "/items/7", &status).unwrap();
    assert_eq!(brief(&view)["privateVisit"]["code"], "private-visit");
    let report = impact::report(&m, Some("page"), &status, &BTreeMap::new()).unwrap();
    assert!(
        array(&report["routes"][0], "recommendations")
            .iter()
            .any(|r| r["code"] == "private-visit")
    );
    status["browser"]["routes"][1]["animationFrame"] = json!(true);
    assert!(private_visit::pending(&m, &status).is_none());
    assert!(route(&m, "/items/7", &status).unwrap()["privateVisit"].is_null());
    assert!(route(&m, "/items/8", &status).unwrap()["privateVisit"].is_object());
    status["stale"] = json!(true);
    assert!(private_visit::pending(&m, &status).is_none());
    assert!(!private_page(&m, &status, "/items/7"));
}

#[test]
fn private_visit_never_selects_an_ambiguous_candidate() {
    let mut m = fixture();
    let status = json!({"running":true,"stale":false,"pagePolicies":[{"pattern":"/items/new","policy":"sign-in"}]});
    assert!(
        array(
            &private_visit::guide(&m, &status, "/admin"),
            "signInCandidates"
        )
        .is_empty()
    );
    m["rpcContracts"]=json!(["login","sign_in"].map(|name|json!({"name":name,"scope":"page","urls":["/items/new"],"file":"new","authRequired":false,"response":{"transport":"json"}})));
    let guide = private_visit::guide(&m, &status, "/admin");
    assert_eq!(array(&guide, "signInCandidates").len(), 2);
    assert!(
        guide["next"]
            .as_str()
            .unwrap()
            .contains("--visit /admin --sign-in <sign-in-url> <rpc>")
    );
}

#[test]
fn reference_edges_connect_literal_cache_writers_and_skip_dynamic_keys() {
    let mut refs = references::References::default();
    let mut m = fixture();
    for (file, code) in [
        (
            "new",
            r#"fn save(){cache::put("hidden",1,ttl); cache::revalidate_tag("catalog");authorization::authorize("account.rename");}"#,
        ),
        (
            "page",
            r#"fn page(){cache::get("hidden");cache::get(other);}"#,
        ),
        (
            "deep",
            r#"fn cache(){PageCache::seconds(5).tags(["catalog"]);}"#,
        ),
        ("loading", r#"fn other(){cache::remove(dynamic);}"#),
    ] {
        m["context"]["files"][file]["references"] =
            json!(refs.sites(&syn::parse_file(code).unwrap(), None));
    }
    let v = impact::report(&m, Some("new"), &Value::Null, &BTreeMap::new()).unwrap();
    assert_eq!(array(&v, "routes").len(), 3);
    assert_eq!(
        array(&v, "edges")
            .iter()
            .filter(|e| e["kind"] == "cache")
            .count(),
        2
    );
    for private in ["hidden", "catalog", "account.rename"] {
        assert!(!v.to_string().contains(private));
    }
    assert_eq!(
        m["context"]["files"]["new"]["references"][2]["kind"],
        "ability"
    );
    assert!(m["context"]["files"]["page"]["references"][1]["reference"].is_null());
}

#[test]
fn budgets_require_fresh_complete_samples_and_matching_modes() {
    let m = fixture();
    let mut status = json!({"running":true,"stale":false,"database":{"samples":[{"route":"/items/new","mode":"rpc:save","last":{"queries":3,"httpStatus":200}}]}});
    let check = |s: &Value, mode: &str, limit: &str| {
        advice::evaluate(&m, s, &["/items/new", mode, limit]).unwrap()["ok"].clone()
    };
    assert_eq!(check(&status, "rpc:save", "queries=3"), true);
    assert_eq!(check(&status, "rpc:save", "queries=2"), false);
    assert_eq!(check(&status, "document", "queries=9"), false);
    status["database"]["samples"][0]["last"]["httpStatus"] = json!(500);
    assert_eq!(check(&status, "rpc:save", "queries=3"), false);
    assert!(advice::evaluate(&m, &status, &["/items/new", "document", "lastMs=NaN"]).is_err());
    status["stale"] = json!(true);
    assert!(advice::evaluate(&m, &status, &["/items/new", "document", "lastMs=0"]).is_err());
}

#[test]
fn task_ranks_symbols_and_omits_unrelated_test_filters_and_stale_policy() {
    let m = fixture();
    let mut status = json!({"running":true,"stale":false,"pagePolicies":[{"pattern":"/items/new","policy":"private"}]});
    let v = impact::report(&m, None, &status, &BTreeMap::new()).unwrap();
    let ranked = advice::rank(v, "save new").unwrap();
    assert_eq!(ranked["routes"][0]["pattern"], "/items/new");
    assert_eq!(ranked["routes"][0]["sessionPolicy"], "private");
    assert_eq!(
        ranked["routes"][0]["recommendations"][0]["code"],
        "guard-review"
    );
    assert!(ranked["verification"].is_null());
    status["stale"] = json!(true);
    assert!(route(&m, "/items/new", &status).unwrap()["sessionPolicy"].is_null());
}

#[test]
fn impact_crosses_model_usage_awaits_and_component_cycles() {
    let mut m = fixture();
    m["db"] = json!({"catalog":{"tables":[{"file":"model","migrations":[{"file":"migration"}],
        "readers":[{"file":"helper"}],"writers":[{"file":"worker"}]}]}});
    m["jobs"] = json!([{"name":"send","file":"worker"},{"name":"other","file":"elsewhere"}]);
    m["context"]["files"]["cards"]["blocks"][0]["awaits"] =
        json!([{"file":"helper","name":"fetch"}]);
    let status = json!({"running":true,"stale":false,"browser":{"routes":[
        {"route":"/items/7","animationFrame":true},{"route":"/items/new","animationFrame":true}]}});
    let tests = BTreeMap::from([("/items/{id}".into(), vec![json!({"name":"item_test"})])]);
    let v = impact::report(&m, Some("migration"), &status, &tests).unwrap();
    assert_eq!(array(&v, "routes").len(), 1);
    assert_eq!(v["routes"][0]["pattern"], "/items/{id}");
    assert_eq!(v["routes"][0]["rpcs"][0]["auth"], true);
    assert_eq!(v["routes"][0]["sockets"][0]["auth"], true);
    assert_eq!(v["routes"][0]["paintObserved"], true);
    assert_eq!(v["verification"]["testFilters"], json!(["item_test"]));
    assert_eq!(v["jobs"], json!([{"name":"send","file":"worker"}]));
    assert_eq!(array(&v, "edges").len(), 6);
    assert!(impact::report(&m, Some("../absent"), &status, &tests).is_err());
}

#[test]
fn verification_separates_static_and_dynamic_routes_and_rejects_stale_paint() {
    let m = fixture();
    let mut status = json!({"running":true,"stale":false,"browser":{"routes":[{"route":"/items/new","animationFrame":true}]}});
    let v = impact::report(&m, None, &status, &BTreeMap::new()).unwrap();
    assert_eq!(array(&v, "routes").len(), 3);
    assert_eq!(
        v["verification"]["withoutCurrentPaint"],
        json!(["/items/{*rest}", "/items/{id}"])
    );
    assert_eq!(v["routes"][2]["rpcs"][0]["auth"], Value::Null);
    assert_eq!(v["routes"][2]["routePolicy"], "runtime");
    status["stale"] = json!(true);
    let v = impact::report(&m, Some("loading"), &status, &BTreeMap::new()).unwrap();
    assert_eq!(array(&v["verification"], "withoutCurrentPaint").len(), 3);
    let v = impact::report(&m, Some("layout"), &status, &BTreeMap::new()).unwrap();
    assert_eq!(array(&v, "routes").len(), 1);
}

#[test]
fn discovery_is_available_without_an_index_and_respects_transport() {
    let root = crate::tree::Tree::new("agent-capabilities");
    let missing = capabilities(root.path(), None, "cli", "test");
    assert_eq!(missing["manifest"]["supported"], false);
    assert_eq!(missing["manifest"]["stale"], Value::Null);
    let http = capabilities(root.path(), Some(&fixture()), "streamable-http", "test");
    assert_eq!(http["manifest"]["supported"], true);
    assert!(!array(&http, "queries").contains(&json!("database-history")));
    assert!(array(&http, "queries").contains(&json!("impact")));
}

#[test]
fn static_routes_win_and_visits_are_scoped() {
    let m = fixture();
    let status = json!({"browser":{"routes":[{"route":"/items/7"},{"route":"/items/new"},{"route":"/items/8"}],
        "problems":[{"routes":["/items/new"]},{"routes":["/items/8"]}]}});
    let v = route(&m, "/items/7?filter=private", &status).unwrap();
    assert_eq!(v["path"], "/items/7");
    assert_eq!(array(&v["browser"], "visits").len(), 1);
    assert_eq!(array(&v["browser"], "problems").len(), 0);
    assert_eq!(v["rpcs"][0]["authRequired"], true);
    assert_eq!(array(&v, "rpcs").len(), 1);
    assert_eq!(v["routePrivacyKnown"], false);
    assert_eq!(array(&v, "components").len(), 2);
    assert_eq!(array(&v, "loading").len(), 1);
    assert_eq!(v["sockets"][0]["send"], "number");
    assert_eq!(v["sockets"][0]["auth"], true);
    assert_eq!(
        route(&m, "/items/new", &status).unwrap()["route"]["file"],
        "new"
    );
    assert_eq!(
        route(&m, "/items/a/b", &status).unwrap()["route"]["file"],
        "deep"
    );
    let catch_all = route(&m, "/items/{*rest}", &status).unwrap();
    assert_eq!(catch_all["route"]["file"], "deep");
    assert!(array(&catch_all["browser"], "visits").is_empty());
    let all = route(&m, "/items/{id}", &status).unwrap();
    assert_eq!(array(&all["browser"], "visits").len(), 2);
    assert_eq!(array(&all["browser"], "problems").len(), 1);
}

#[test]
fn declarations_are_not_guessed() {
    let m = fixture();
    assert_eq!(
        inspect(&m, "file", "cards").unwrap()["calledFrom"],
        json!(["cards", "page"])
    );
    assert!(inspect(&m, "file", "../.env").is_err());
    assert_eq!(
        array(&inspect(&m, "rpc", "save").unwrap(), "matches").len(),
        2
    );
    assert!(inspect(&m, "rpc", "missing").is_err());
    assert!(route(&m, "/unknown", &Value::Null).is_err());
    assert!(components(&json!({})).unwrap_err().contains("cargo check"));
    let mut incomplete = m;
    incomplete["context"]["sockets"] = json!({});
    assert_eq!(
        diagnose(&incomplete, &Value::Null).unwrap()["contractGaps"][0]["name"],
        "echo"
    );
}

#[test]
fn tests_are_hints_from_literal_references_only() {
    let tree = crate::tree::Tree::new("test-hints");
    tree.file(
        "src/tests/one.rs",
        r#"
        #[tokio::test] async fn item(){get("/items/17").await;}
        #[test] fn other(){get("/items/new");}
        fn helper(){get("/items/9");}
    "#,
    );
    let v = route_at(tree.path(), &fixture(), "/items/5").unwrap();
    assert_eq!(array(&v, "testReferences").len(), 1);
    assert_eq!(v["testReferences"][0]["name"], "item");
}

#[test]
fn template_metadata_excludes_literals_and_resolves_nested_tags() {
    let code = r###"
    #[component]
    pub fn Row(text:&str)->Html {
        html!{<div><span>{key}</span><Card><Icon /></Card><script>r##"const key = 'private-value';"##</script></div>}
    }"###;
    let parsed = syn::parse_file(code).unwrap();
    let imports = BTreeMap::from([("Card".into(), ("cards.rs".into(), "Panel".into()))]);
    let v = source(
        "src/components/row.rs",
        &parsed,
        &imports,
        &mut crate::shapes::Scope::new(&mut Default::default(), "page.rs"),
    );
    assert_eq!(
        v["definitions"][0]["parameters"][0],
        json!({"name":"text","prop":"text","kind":"server","required":false,"rustType":"& str"})
    );
    // A script makes it a client component, written as its tag.
    assert_eq!(v["definitions"][0]["kind"], "client");
    assert_eq!(v["definitions"][0]["tag"], "x-row");
    assert_eq!(v["definitions"][0]["key"], "src/components/row.rs#Row");
    assert_eq!(v["blocks"][0]["calls"][0]["name"], "Panel");
    assert_eq!(v["blocks"][0]["calls"][1]["tag"], "Icon");
    assert_eq!(v["blocks"][0]["scripts"][0]["bindings"], json!(["key"]));
    assert_eq!(v["blocks"][0]["scripts"][0]["readLines"]["key"], json!([4]));
    assert!(
        array(&v, "traceSites")
            .iter()
            .any(|site| site["kind"] == "scripts" && site["id"].as_str().unwrap().len() == 16)
    );
    assert!(!v.to_string().contains("private-value"));
}

#[test]
fn rust_choices_keep_candidates_distinct_from_direct_calls() {
    let tree = crate::tree::Tree::new("component-paths");
    tree.file("lib.rs", "mod cards;");
    tree.file("cards.rs", "#[component] pub fn Card()->Html{todo!()}");
    let parsed = syn::parse_file(
        r#"fn page(){
        let render = match mode { 0=>Panel, _=>crate::cards::Card };
        let value=Some(render());
        html!{<div>@{Panel()}</div>}
    }"#,
    )
    .unwrap();
    let imports = BTreeMap::from([("Panel".into(), ("cards.rs".into(), "Card".into()))]);
    let mut sources = Default::default();
    let path = tree.path().join("lib.rs");
    let mut scope = crate::shapes::Scope::new(&mut sources, &path.to_string_lossy());
    let v = source("src/app/page.rs", &parsed, &imports, &mut scope);
    let calls = array(&v["blocks"][0], "calls");
    assert_eq!(calls.len(), 3, "{v}");
    assert_eq!(calls[0]["kind"], "candidate");
    assert_eq!(calls[0]["initializer"], "render");
    assert_eq!(calls[1]["tag"], "crate::cards::Card");
    assert_eq!(calls[2]["kind"], "rustCall");
}

#[test]
fn triage_keeps_auth_and_ranks_only_unique_sites() {
    let m = fixture();
    let status = json!({"browser":{"problems":[
        {"at":["a:1"],"routes":["/a"],"count":5},
        {"at":["b:2"],"routes":["/b","/a"]},
        {"at":["c:3"],"routes":["/c"],"atAmbiguous":true,"count":80}
    ]}});
    let d = diagnose(&m, &status).unwrap();
    assert_eq!(d["suspectSites"][0]["at"], "b:2");
    assert_eq!(array(&d, "suspectSites").len(), 2);
    let v = route(&m, "/items/7", &status).unwrap();
    let short = brief(&v);
    assert_eq!(short["rpcs"][0]["authRequired"], true);
    assert_eq!(short["sockets"][0]["auth"], true);
    assert!(short.to_string().len() < v.to_string().len());
}

/// Each parameter says how a tag passes it, so an agent writes a tag from
/// the signature alone: a value the server knows, a `Prop` or a `Callback`
/// the tag has to pass or may leave out, and the children.
#[test]
fn a_component_parameter_says_how_its_tag_passes_it() {
    let cases = [
        (
            "label",
            "& str",
            json!({"name":"label","prop":"label","kind":"server","required":false,"rustType":"& str"}),
        ),
        (
            "aria_label",
            "Prop < String >",
            json!({"name":"aria_label","prop":"ariaLabel","kind":"prop","required":true,"rustType":"Prop < String >","type":"String"}),
        ),
        (
            "max",
            "Option < Prop < String > >",
            json!({"name":"max","prop":"max","kind":"prop","required":false,"rustType":"Option < Prop < String > >","type":"String"}),
        ),
        (
            "on_pick",
            "Callback < (u32 , String) >",
            json!({"name":"on_pick","prop":"onPick","kind":"callback","required":true,"rustType":"Callback < (u32 , String) >","type":"(u32,String)"}),
        ),
        (
            "on_close",
            "Option < Callback >",
            json!({"name":"on_close","prop":"onClose","kind":"callback","required":false,"rustType":"Option < Callback >","type":""}),
        ),
        (
            "r#type",
            "& str",
            json!({"name":"type","prop":"type","kind":"server","required":false,"rustType":"& str"}),
        ),
        (
            "children",
            "Html",
            json!({"name":"children","prop":"children","kind":"children","required":false,"rustType":"Html"}),
        ),
    ];
    for (name, ty, expected) in cases {
        assert_eq!(super::parameter(name, ty), expected, "{name}: {ty}");
    }
}

#[test]
fn awaited_local_helpers_are_hints_without_importing_their_contracts() {
    let tree = crate::tree::Tree::new("awaited-helpers");
    tree.file("lib.rs", "mod inventory;");
    tree.file("inventory.rs", "pub async fn overview(_value: &str) {}");
    let code = r#"use crate::inventory::overview as load;
async fn page() {
    load("secret-value").await;
    crate::inventory::overview("private").await;
    external::request().await;
    for _ in 0..5 { todo::Entity::find().all(db()).await; }
    todo::Entity::find().limit(2).all(db()).await;
    network.all(client).await;
}"#;
    tree.file("page.rs", code);
    let mut sources = Default::default();
    let path = tree.path().join("page.rs");
    let mut scope = crate::shapes::Scope::new(&mut sources, &path.to_string_lossy());
    let info = source(
        "page",
        &syn::parse_file(code).unwrap(),
        &BTreeMap::new(),
        &mut scope,
    );
    let mut m = fixture();
    m["context"]["files"]["page"] = info;
    let status = json!({"database":{"instrumented":true,"samples":[
        {"route":"/items/{id}","mode":"rpc:list"},{"route":"/items/new","mode":"document"}]},
        "performance":[{"route":"/items/{id}","mode":"navigation"},{"route":"/items/new","mode":"document"}],
        "performanceNotes":[{"route":"/items/{id}","code":"slow-route"}]});
    let view = route(&m, "/items/42", &status).unwrap();
    assert_eq!(array(&view["database"], "samples").len(), 1);
    assert_eq!(
        brief(&view)["database"],
        json!({"tables":[],"samples":view["database"]["samples"],"queries":2})
    );
    let queries = array(&view["database"], "candidates");
    assert_eq!(queries.len(), 2);
    assert_eq!(queries[0]["inLoop"], true);
    assert_eq!(queries[1]["inLoop"], false);
    assert_eq!(queries[0]["entityModule"], "todo");
    assert_eq!(queries[0]["allWithoutLimit"], true);
    assert_eq!(queries[1]["allWithoutLimit"], false);
    assert_eq!(array(&view, "serverCalls").len(), 2, "{view}");
    let call = &view["serverCalls"][0];
    assert_eq!(call["name"], "overview");
    assert_eq!(call["line"], 3);
    assert_eq!(call["definedAt"], 1);
    assert!(call["file"].as_str().unwrap().ends_with("/inventory.rs"));
    assert!(array(&view, "files").contains(&call["file"]));
    assert!(!view.to_string().contains("secret-value"));
    assert_eq!(array(&view, "gaps").len(), 0);
    assert_eq!(array(&view, "performance").len(), 1);
    assert_eq!(brief(&view)["performance"], view["performance"]);
    assert_eq!(
        diagnose(&m, &status).unwrap()["performanceFindings"][0]["file"],
        "page"
    );
}

#[test]
fn table_lookup_keeps_ambiguity_and_filters_site_counts_by_route() {
    let mut m = fixture();
    m["db"] = json!({"backend":"postgres","catalog":{"coverage":"partial","tables":[
        {"name":"items","schema":"a","file":"a.rs","readers":[{"file":"page"},{"file":"new"}],"writers":[{"file":"cards"}]},
        {"name":"items","schema":"b","file":"b.rs","readers":[{"file":"new"}],"writers":[]}
    ]}});
    let view = route(&m, "/items/2", &Value::Null).unwrap();
    assert_eq!(
        view["database"]["tables"],
        json!([{"name":"items","model":"a.rs","readSites":1,"writeSites":1}])
    );
    assert_eq!(brief(&view)["database"]["tables"], json!(["items"]));
    let result = inspect(&m, "table", "items").unwrap();
    assert_eq!(result["matches"].as_array().unwrap().len(), 2);
    assert_eq!(result["backend"], "postgres");
    assert!(inspect(&m, "table", "../anything").is_err());
    assert!(inspect(&fixture(), "table", "items").is_err());
}
