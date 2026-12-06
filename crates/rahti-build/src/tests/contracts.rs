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
        "#[rpc]\npub fn load(id: u32) -> String { todo!() }",
    );
    tree.file(
        "app/other/page.rs",
        "#[rpc(auth)]\npub fn load(id: u32) -> String { todo!() }",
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
        "#[rpc]\npub fn load(id: u32) -> String { todo!() }",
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
        "#[rpc]\npub fn load(id: u32) -> String { let x = ; todo!() }",
    );
    tree.file(
        "app/fine/page.rs",
        "#[rpc]\npub fn save(id: u32) -> String { todo!() }",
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
         #[rpc]\npub async fn remove(id: i32) -> Result<()> { todo!() }",
    );
    tree.file(
        "app/other/page.rs",
        "#[rpc]\npub fn ping() -> bool { true }",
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
         struct Local { id: u32 }",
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

// ----- the props a component reads ------------------------------------------

/// What the one component of `source` reads.
fn read(source: &str) -> Option<Vec<String>> {
    let components = component_props(source);
    let [(_, props)] = Vec::from_iter(components)
        .try_into()
        .unwrap_or_else(|all: Vec<_>| {
            panic!("one component expected, found {}: {source}", all.len())
        });
    props.read.map(|names| names.into_iter().collect())
}

/// What the one component of `source` requires.
fn props_required(source: &str) -> Option<Vec<String>> {
    let components = component_props(source);
    let [(_, props)] = Vec::from_iter(components)
        .try_into()
        .unwrap_or_else(|all: Vec<_>| {
            panic!("one component expected, found {}: {source}", all.len())
        });
    props.required
}

/// A component `Card` whose root takes the caller's `bindings` and whose
/// script is `script`.
fn card(script: &str) -> String {
    format!(
        "#[component]
        pub fn Card(bindings: Bindings) -> Html {{
            html! {{ <div @{{..bindings}}><script>r##\"{script}\"##</script></div> }}
        }}"
    )
}

#[test]
fn the_props_a_component_file_reads_are_its_pp_props_names() {
    let source = "
        #[component]
        pub fn Dialog(title: &str, bindings: Bindings) -> Html {
            html! {
                <div @{..bindings}>
                    <p hidden={!pp.props.open}>{pp.props?.current ?? \"\"}</p>
                    <script>r##\"
                        const label = pp.props.name || app.props.other;
                    \"##</script>
                </div>
            }
        }";
    assert_eq!(
        read(source),
        Some(vec!["current".into(), "name".into(), "open".into()])
    );
    // A component that reads none.
    assert_eq!(
        read("#[component] pub fn Divider() -> Html { html! { <hr /> } }"),
        Some(vec![])
    );
}

#[test]
fn a_component_that_may_read_a_prop_unseen_reads_any() {
    for script in [
        // `pp.props` used whole.
        "const { open, ...rest } = pp.props;",
        "show(pp.props)",
        "pp.props[key]",
    ] {
        assert_eq!(read(&card(script)), None, "{script}");
    }
    for source in [
        // The bindings forwarded to another component, which reads them.
        "#[component] fn Outer(bindings: Bindings) -> Html { html! { <Inner @{..bindings} /> } }",
        // Or handed on, or built into something else.
        "#[component] fn Outer(bindings: Bindings) -> Html { inner(bindings) }",
        "#[component] fn Outer(bindings: Bindings) -> Html { let all = bindings.merge(more); html! { <div @{..all}></div> } }",
    ] {
        assert_eq!(read(source), None, "{source}");
    }
    // A spread on a plain element, however the tag is laid out.
    assert_eq!(
        read(
            "#[component] fn Card(bindings: rahti::Bindings) -> Html { html! { <div\n class=\"card\"\n @{ ..bindings }>{pp.props.open}</div> } }"
        ),
        Some(vec!["open".into()])
    );
}

/// A destructured `pp.props` names what it reads.
#[test]
fn a_destructured_read_names_its_props() {
    assert_eq!(
        read(&card("const { min, max: top = 10 } = pp.props;")),
        Some(vec!["max".into(), "min".into()])
    );
}

/// A comment or a string is not code: neither the word `bindings` nor
/// `pp.props` written in one reads a prop.
#[test]
fn comments_and_strings_read_nothing() {
    let source = "
        // The caller's bindings go on the root.
        /// Forwards nothing: `bindings` is spread below.
        #[component]
        pub fn Card(bindings: Bindings) -> Html {
            /* bindings */
            let note = \"bindings and pp.props.hidden\";
            html! {
                <div @{..bindings}>
                    <b>{pp.props.open}</b>
                    <script>r##\"
                        // pp.props.commented, and bindings
                        const label = \"pp.props.quoted\";
                    \"##</script>
                </div>
            }
        }";
    assert_eq!(read(source), Some(vec!["open".into()]));
}

/// Each component of a file is read on its own: one that reads any prop
/// leaves the others checked, and each lists only what it reads.
#[test]
fn each_component_of_a_file_reads_its_own_props() {
    let source = "
        #[component]
        pub fn PriceTag(bindings: Bindings) -> Html {
            html! { <span @{..bindings}><script>r##\"const all = pp.props; show(all);\"##</script></span> }
        }
        #[component]
        pub fn Pager(bindings: Bindings) -> Html {
            html! { <nav @{..bindings}>{pp.props.pages}</nav> }
        }
        #[component]
        pub fn ProductCard(bindings: Bindings) -> Html {
            html! { <article @{..bindings}>{pp.props.product.name}</article> }
        }
        fn badge() -> Html { html! { <i>{pp.props.badge}</i> } }";
    let components = component_props(source);
    let read = |name: &str| {
        components[name]
            .read
            .clone()
            .map(|names| names.into_iter().collect::<Vec<_>>())
    };
    assert_eq!(read("PriceTag"), None);
    // A helper's markup may render in either, so its reads are both's.
    assert_eq!(read("Pager"), Some(vec!["badge".into(), "pages".into()]));
    assert_eq!(
        read("ProductCard"),
        Some(vec!["badge".into(), "product".into()])
    );
}

/// The parameters a tag's value is coerced to: `&str` and `&[T]`, and no
/// other borrow.
#[test]
fn a_components_str_and_slice_parameters_are_listed() {
    let components = component_props(
        "#[component]
         pub fn Table(title: &str, rows: &[Row], r#type: &'static str, count: u32,
                      owned: String, cells: &mut [u8], row: &Row, children: Html) -> Html { todo!() }",
    );
    assert_eq!(
        components["Table"].coerced,
        ["title:str", "rows:slice", "type:str"]
    );
}

#[test]
fn a_file_lists_each_component_it_can_call_with_its_props() {
    let tree = crate::tree::Tree::new("component-props");
    tree.file("lib.rs", "mod components; pub mod routes;");
    tree.file(
        "components.rs",
        "pub mod dialog; pub mod button; pub mod plain;",
    );
    tree.file(
        "components/dialog.rs",
        "#[component]
         pub fn Dialog(bindings: Bindings) -> Html {
             html! { <div @{..bindings} hidden={!pp.props.open}>{pp.props.current}</div> }
         }
         pub fn Helper() -> Html { todo!() }",
    );
    tree.file(
        "components/button.rs",
        "#[component]
         pub fn Button(bindings: Bindings) -> Html { html! { <Inner @{..bindings} /> } }",
    );
    tree.file("components/plain.rs", "pub struct Plain;");
    tree.file("routes.rs", "#[path = \"app/page.rs\"] mod p_root;");
    tree.file(
        "app/page.rs",
        "use crate::components::dialog::{Dialog as Modal, Helper};
         use crate::components::button::Button;
         use crate::components::plain::Plain;
         use serde::Serialize;
         #[component]
         fn Local() -> Html { html! { <p>{pp.props.label}</p> } }
         pub fn page() -> Html { todo!() }",
    );
    let pages = crate::scanner::scan(&tree.path().join("app"));
    let routes = tree.path().join("routes.rs");
    let shapes = inventory(&pages.entries, &[], &routes.to_string_lossy(), &[]).shapes;
    let listed: Vec<String> = shapes
        .lines()
        .filter(|line| line.starts_with("C\t"))
        .map(|line| line.splitn(3, '\t').nth(2).unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        listed,
        [
            // A component may read any prop: its bindings go to another.
            "Button\t*",
            // One this file declares.
            "Local\tlabel",
            // One imported under another name: the name the tag is written with.
            "Modal\tcurrent open",
        ],
        "{shapes}"
    );
}

// ----- the props a component requires ---------------------------------------

/// A component file whose template is `root` around a script with `props`.
fn component(root: &str, close: &str, props: &str) -> String {
    format!(
        "#[component]
        pub fn Picker(bindings: Bindings) -> Html {{
            html! {{
                {root}
                    <b>{{pp.props.value}}</b>
                    <script>r##\"
                        /** @typedef {{{props}}} Props */
                        const label = pp.props.value;
                    \"##</script>
                {close}
            }}
        }}"
    )
}

#[test]
fn the_props_a_component_requires_are_its_props_type_without_a_question_mark() {
    let source = component(
        "<div @{..bindings}>",
        "</div>",
        "{ value: string, update: (id: string) => void, onlineNow?: boolean }",
    );
    assert_eq!(
        props_required(&source),
        Some(vec!["value".to_string(), "update".to_string()])
    );
}

/// A prop the component writes on its own root arrives without the caller.
#[test]
fn a_prop_the_root_is_written_with_is_not_the_callers_to_pass() {
    let source = component(
        "<div user-name=@{name} kind=\"file\" @{..bindings}>",
        "</div>",
        "{ userName: string, kind: string, value: string }",
    );
    assert_eq!(props_required(&source), Some(vec!["value".to_string()]));
}

#[test]
fn what_a_component_requires_is_said_only_when_it_is_certain() {
    // No `Props` type.
    let untyped = "
        #[component]
        pub fn Plain(bindings: Bindings) -> Html {
            html! { <div @{..bindings}><b>{pp.props.value}</b></div> }
        }";
    assert_eq!(props_required(untyped), None);
    // A type that is not one plain object.
    assert_eq!(
        props_required(&component(
            "<div @{..bindings}>",
            "</div>",
            "Base & { id: number }"
        )),
        None
    );
    // A spread that may carry a prop of its own.
    assert_eq!(
        props_required(&component(
            "<div @{..attrs} @{..bindings}>",
            "</div>",
            "{ value: string }"
        )),
        None
    );
}

/// In a file of several components, each `Props` type is its own
/// component's.
#[test]
fn each_component_of_a_file_requires_its_own_props() {
    let two = format!(
        "{}\n#[component]\npub fn Other() -> Html {{ html! {{ <i>\"x\"</i> }} }}",
        component("<div @{..bindings}>", "</div>", "{ value: string }")
    );
    let components = component_props(&two);
    assert_eq!(
        components["Picker"].required,
        Some(vec!["value".to_string()])
    );
    assert_eq!(components["Other"].required, None);
}
