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
    let status = json!({"performance":[{"route":"/items/{id}","mode":"navigation"},{"route":"/items/new","mode":"document"}],
        "performanceNotes":[{"route":"/items/{id}","code":"slow-route"}]});
    let view = route(&m, "/items/42", &status).unwrap();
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
