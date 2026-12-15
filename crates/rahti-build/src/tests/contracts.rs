use super::*;

/// A contract for a function in no file: nothing it names can be followed.
fn describe_alone(function: &syn::ItemFn) -> Value {
    let mut sources = Sources::default();
    describe(function, &mut Scope::new(&mut sources, "nowhere/page.rs"))
}

#[test]
fn discovery_keeps_page_scopes_urls_and_component_ownership() {
    let tree = crate::tree::Tree::new("rpc-contracts");
    tree.file(
        "app/page.rs",
        "#[rpc]\npub fn load(id: u32) -> String { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    tree.file(
        "app/other/page.rs",
        "#[rpc(auth)]\npub fn load(id: u32) -> String { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    tree.file(
        "components/card.rs",
        "#[rpc]\npub fn save(name: String) -> bool { todo!() }",
    );
    let pages = crate::scanner::scan(&tree.path().join("app"));
    let components = crate::components::scan(&tree.path().join("components"));
    let contracts = inventory(
        &pages.entries,
        &components.rpcs,
        "nowhere/routes.rs",
        &components.files,
    )
    .contracts;
    let values = contracts.as_array().unwrap();
    assert_eq!(values.len(), 3);
    let loads: Vec<_> = values.iter().filter(|c| c["name"] == "load").collect();
    assert_eq!(loads.len(), 2);
    assert_ne!(loads[0]["urls"], loads[1]["urls"]);
    assert_ne!(loads[0]["authRequired"], loads[1]["authRequired"]);
    let save = values.iter().find(|c| c["name"] == "save").unwrap();
    assert_eq!(save["scope"], "component");
    assert_eq!(save["urls"], json!([]));
    assert_eq!(save["module"], "card");
    assert_eq!(save["line"], 2);
}

/// Every rpc is listed with the file that declares it, which is what lets
/// `html!` name that file when a template elsewhere calls it.
#[test]
fn each_rpc_is_listed_with_its_file() {
    let tree = crate::tree::Tree::new("rpc-owners");
    tree.file(
        "app/page.rs",
        "#[rpc]\npub fn load(id: u32) -> String { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    tree.file(
        "components/card.rs",
        "#[rpc]\npub fn save(name: String) -> bool { todo!() }",
    );
    let pages = crate::scanner::scan(&tree.path().join("app"));
    let components = crate::components::scan(&tree.path().join("components"));
    let shapes = inventory(
        &pages.entries,
        &components.rpcs,
        "nowhere/routes.rs",
        &components.files,
    )
    .shapes;
    let owners: Vec<&str> = shapes.lines().filter(|l| l.starts_with("P\t")).collect();
    assert_eq!(owners.len(), 2, "{shapes}");
    assert!(
        owners
            .iter()
            .any(|l| l.starts_with("P\t*\tload\t") && l.ends_with("app/page.rs")),
        "{shapes}"
    );
    assert!(
        owners
            .iter()
            .any(|l| l.starts_with("P\t*\tsave\t") && l.ends_with("components/card.rs")),
        "{shapes}"
    );
}

/// A file with a syntax error is rustc's to report, on the line the mistake
/// is on: the build leaves its contracts out rather than failing without one.
#[test]
fn a_file_that_does_not_parse_is_left_to_the_compiler() {
    let tree = crate::tree::Tree::new("rpc-syntax");
    tree.file(
        "app/page.rs",
        "#[rpc]\npub fn load(id: u32) -> String { let x = ; todo!() }\npub async fn page() -> Html { todo!() }",
    );
    tree.file(
        "app/fine/page.rs",
        "#[rpc]\npub fn save(id: u32) -> String { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    let pages = crate::scanner::scan(&tree.path().join("app"));
    let inventory = inventory(&pages.entries, &[], "nowhere/routes.rs", &[]);
    let names: Vec<&Value> = inventory
        .contracts
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["name"])
        .collect();
    assert_eq!(names, [&json!("save")]);
    // Its rpc is still known by name.
    assert!(
        inventory.shapes.contains("P\t*\tload\t"),
        "{}",
        inventory.shapes
    );
}

#[test]
fn contracts_describe_auth_files_and_success_without_inventing_a_schema() {
    let f: syn::ItemFn = syn::parse_str(r#"
            #[rpc(auth)]
            pub async fn save(id: i32, note: Option<String>, files: Vec<RpcFile>) -> rahti::Result<Contact> { todo!() }
        "#).unwrap();
    let contract = describe_alone(&f);
    assert_eq!(contract["authRequired"], true);
    assert_eq!(contract["parameters"][0]["required"], true);
    assert_eq!(contract["parameters"][1]["required"], false);
    assert_eq!(contract["parameters"][2]["transport"], "files");
    assert_eq!(contract["parameters"][2]["required"], false);
    assert_eq!(contract["response"]["rustType"], "Contact");
    assert_eq!(contract["response"]["schemaStatus"], "unresolved");
    assert_eq!(contract["response"]["typescript"], "unknown");
    assert_eq!(contract["response"]["fallible"], true);
    assert_eq!(contract["parameters"][0]["typescript"], "number");
    assert_eq!(contract["parameters"][0]["schemaStatus"], "resolved");
    assert_eq!(contract["parameters"][2]["typescript"], "File[]");
    assert_eq!(
        contract["payload"]["typescript"],
        "{ id: number; note?: string | null; files?: File[] }"
    );
    assert_eq!(contract["payload"]["schemaStatus"], "resolved");
}

#[test]
fn contracts_carry_the_shapes_their_file_can_account_for() {
    let tree = crate::tree::Tree::new("rpc-shapes");
    tree.file("lib.rs", "mod wire;");
    tree.file(
        "wire.rs",
        "#[derive(Serialize, Deserialize)]\npub struct Contact { pub id: i32, pub name: String }",
    );
    tree.file(
        "app/page.rs",
        "use crate::wire::Contact;\n\
         #[rpc]\npub async fn save(contact: Contact) -> Result<Vec<Contact>> { todo!() }\n\
         #[rpc]\npub async fn remove(id: i32) -> Result<()> { todo!() }\npub async fn page() -> Html { todo!() }",
    );
    tree.file(
        "app/other/page.rs",
        "#[rpc]\npub fn ping() -> bool { true }\npub async fn page() -> Html { todo!() }",
    );
    let pages = crate::scanner::scan(&tree.path().join("app"));
    let found = inventory(&pages.entries, &[], "nowhere/routes.rs", &[]);
    let contracts = found.contracts.as_array().unwrap();
    let save = contracts.iter().find(|c| c["name"] == "save").unwrap();
    assert_eq!(save["payload"]["typescript"], "{ contact: Contact }");
    assert_eq!(save["response"]["typescript"], "Contact[]");
    assert_eq!(save["response"]["schemaStatus"], "resolved");
    let remove = contracts.iter().find(|c| c["name"] == "remove").unwrap();
    assert_eq!(remove["response"]["typescript"], "null");

    // One declaration per file, however many rpcs name it; a file whose
    // rpcs name no type has no entry.
    let types = found.types.as_object().unwrap();
    assert_eq!(types.len(), 1);
    let file = save["file"].as_str().unwrap();
    assert_eq!(
        types[file],
        json!({ "Contact": "{ id: number; name: string }" })
    );
    // What `html!` reads: one line per response and one per declaration.
    let lines: Vec<&str> = found.shapes.lines().collect();
    assert!(lines.contains(&format!("R	{file}	save	Contact[]").as_str()));
    assert!(lines.contains(&format!("R	{file}	remove	null").as_str()));
    assert!(lines.contains(&format!("T	{file}	Contact	{{ id: number; name: string }}").as_str()));
    assert_eq!(save["checks"]["literalKeys"], "compile-time");
    assert!(
        save["checks"]["responseUsage"]
            .as_str()
            .unwrap()
            .starts_with("compile-time")
    );
    assert!(found.read.iter().any(|path| path.ends_with("/wire.rs")));
    assert!(found.read.iter().all(|path| !path.contains('\\')));
}

#[test]
fn streams_are_not_described_as_json_responses() {
    let f = syn::parse_str("#[rpc] fn events() -> Result<RpcStream> { todo!() }").unwrap();
    let contract = describe_alone(&f);
    assert_eq!(contract["response"]["transport"], "stream");
    assert_eq!(contract["response"]["schemaStatus"], "stream");
    assert_eq!(contract["response"]["typescript"], Value::Null);
}

/// Every struct the module generated beside the routes can name, by path,
/// and nothing it might not be able to.
#[test]
fn the_crates_reachable_structs_are_listed_by_path() {
    let tree = crate::tree::Tree::new("crate-wide-shapes");
    tree.file(
        "lib.rs",
        "mod services;
         pub mod routes;
         mod hidden { #[derive(serde::Serialize)] pub struct Inline { id: u32 } }
         #[cfg(test)]
         mod only_in_tests;
         #[derive(serde::Serialize)]
         struct AtTheRoot { id: u32 }",
    );
    tree.file(
        "services.rs",
        "pub mod projects;
         mod internal;
         #[derive(serde::Serialize)]
         pub(crate) struct Summary { total: u32 }
         #[derive(serde::Serialize)]
         struct Private { id: u32 }",
    );
    tree.file(
        "services/projects.rs",
        "use serde::Serialize;
         #[derive(Serialize)]
         #[serde(rename_all = \"camelCase\")]
         pub struct Project { id: u32, display_name: String, owner: Option<Owner> }
         #[derive(Serialize)]
         pub struct Owner { email: String }
         #[derive(Serialize)]
         pub struct Page<T> { rows: Vec<T> }
         #[derive(Serialize)]
         pub struct Newtype(u32);
         pub struct Manual { id: u32 }
         #[cfg(feature = \"extra\")]
         #[derive(Serialize)]
         pub struct Gated { id: u32 }",
    );
    tree.file(
        "services/internal.rs",
        "#[derive(serde::Serialize)] pub struct Unreachable { id: u32 }",
    );
    tree.file(
        "only_in_tests.rs",
        "#[derive(serde::Serialize)] pub struct Fixture { id: u32 }",
    );
    tree.file(
        "routes.rs",
        "#[path = \"app/page.rs\"]
         mod p_root;",
    );
    tree.file(
        "app/page.rs",
        "#[derive(serde::Serialize)]
         pub struct Row { id: u32 }
         #[derive(serde::Serialize)]
         struct Local { id: u32 }\npub async fn page() -> Html { todo!() }",
    );
    let routes = tree.path().join("routes.rs");
    let shapes = inventory(&[], &[], &routes.to_string_lossy(), &[]).shapes;
    let listed: Vec<&str> = shapes
        .lines()
        .filter_map(|line| line.strip_prefix("G\t*\t"))
        .collect();
    assert_eq!(
        listed,
        [
            // Private at the root is visible below the root.
            "crate::AtTheRoot\tAtTheRoot",
            // A private module of the root is visible below the root; a
            // private struct inside it is not.
            "crate::services::Summary\tSummary",
            "crate::services::projects::Project\tProject",
            "crate::services::projects::Owner\tOwner",
            // A page's module is private to the routes, which the generated
            // module sits in; the page's own private struct is out of reach.
            "crate::routes::p_root::Row\tRow",
            "crate::hidden::Inline\tInline",
        ],
        "{shapes}"
    );
    // The JSON Serde writes, renames included.
    assert!(
        shapes.lines().any(|line| line
            == "T\t*\tProject\t{ id: number; displayName: string; owner: Owner | null }"),
        "{shapes}"
    );
}

#[test]
fn a_crate_without_a_routes_module_lists_nothing() {
    let tree = crate::tree::Tree::new("no-routes-module");
    tree.file(
        "lib.rs",
        "#[derive(serde::Serialize)] pub struct Row { id: u32 }",
    );
    let routes = tree.path().join("routes.rs");
    let shapes = inventory(&[], &[], &routes.to_string_lossy(), &[]).shapes;
    assert!(!shapes.contains("G\t"), "{shapes}");
}

#[test]
fn stream_chunks_have_their_own_contract() {
    let f =
        syn::parse_str("#[rpc] fn events() -> Result<TypedRpcStream<u32>> { todo!() }").unwrap();
    let c = describe_alone(&f);
    assert_eq!(c["response"]["transport"], "stream");
    assert_eq!(c["response"]["schemaStatus"], "resolved");
    assert_eq!(c["response"]["chunk"]["typescript"], "number");
    assert!(c["response"]["typescript"].is_null());
}
