use super::*;
use serde_json::json;

fn socket(name: &str, file: &str) -> Rpc {
    Rpc {
        name: name.to_string(),
        module: String::new(),
        file: file.to_string(),
        auth: false,
    }
}

#[test]
fn an_rpc_is_mapped_in_its_own_file_with_the_types_it_names() {
    let contracts = json!([{
        "file": "src/app/domains/page.rs",
        "name": "rename",
        "parameters": [
            { "name": "id", "required": true, "transport": "json", "typescript": "number" },
            { "name": "note", "required": false, "transport": "json", "typescript": "string | null" },
        ],
        "response": { "typescript": "Domain" },
    }]);
    let types = json!({ "src/app/domains/page.rs": { "Domain": "{ id: number; name: string }" } });
    let out = render(&contracts, &types, &[], false);
    assert!(
        out.contains("  /** src/app/domains/page.rs */\n  namespace src_app_domains_page_rs {\n")
    );
    assert!(out.contains("    type Domain = { id: number; name: string };\n"));
    assert!(out.contains(
        "      rename: { payload: { id: number; note?: string | null }; response: Domain };\n"
    ));
    assert!(out.contains(
        "    \"src/app/domains/page.rs\": { Rpcs: src_app_domains_page_rs.Rpcs; Sockets: Sockets };\n"
    ));
    assert!(out.contains("  type Sockets = {};\n"));
    assert!(!out.contains("namespace src_app_domains_page_rs {\n    type Sockets"));
}

#[test]
fn the_page_globals_are_declared_and_twmerge_only_with_tailwind() {
    let out = render(&json!([]), &json!({}), &[], false);
    assert!(out.contains("  interface Native {\n"));
    assert!(out.contains("interface Window {\n"));
    assert!(out.contains("  rahtiNative?: Rahti.Native;\n"));
    assert!(!out.contains("twMerge"));
    let tailwind = render(&json!([]), &json!({}), &[], true);
    assert!(tailwind.contains("declare function twMerge(...classLists: any[]): string;\n"));
}

#[test]
fn a_handlers_function_value_is_declared_with_the_event_it_is_called_with() {
    let out = render(&json!([]), &json!({}), &[], false);
    assert!(out.contains("  type Handled<Tag extends string, Name extends string> =\n"));
    assert!(out.contains("    | ((this: ElementOf<Tag>, event: On<Tag, Name>) => unknown)\n"));
    assert!(out.contains("  type Prop<Props, Name extends string> ="));
}

#[test]
fn files_streams_and_empty_payloads_are_what_the_runtime_sends_and_resolves() {
    let contracts = json!([
        {
            "file": "src/app/page.rs",
            "name": "upload",
            "parameters": [
                { "name": "photo", "required": true, "transport": "file", "typescript": "File" },
                { "name": "extra", "required": false, "transport": "files", "typescript": "File[]" },
                { "name": "raw", "required": true, "transport": "streaming-file", "typescript": "File" },
            ],
            "response": { "typescript": "unknown" },
        },
        {
            "file": "src/app/page.rs",
            "name": "count",
            "parameters": [],
            "response": { "typescript": null, "transport": "stream" },
        },
    ]);
    let out = render(&contracts, &json!({}), &[], false);
    assert!(out.contains(
        "upload: { payload: { photo: RahtiUpload; extra?: RahtiUpload; raw: RahtiUpload }; response: any };"
    ));
    assert!(out.contains("count: { payload: {}; response: void };"));
}

#[test]
fn namespaces_are_identifiers_and_never_shared() {
    let contract = |file: &str| json!({ "file": file, "name": "load", "parameters": [], "response": { "typescript": "null" } });
    let contracts = json!([
        contract("src/app/users/[id]/page.rs"),
        contract("src/app/users/_id_/page.rs"),
        contract("src/app/(shop)/page.rs"),
    ]);
    let out = render(&contracts, &json!({}), &[], false);
    assert!(out.contains("namespace src_app_users__id__page_rs {"));
    assert!(out.contains("namespace src_app_users__id__page_rs_2 {"));
    assert!(out.contains("namespace src_app__shop__page_rs {"));
    assert!(
        out.contains("\"src/app/users/[id]/page.rs\": { Rpcs: src_app_users__id__page_rs.Rpcs;")
    );
    assert!(
        out.contains("\"src/app/users/_id_/page.rs\": { Rpcs: src_app_users__id__page_rs_2.Rpcs;")
    );
}

#[test]
fn a_type_called_rpcs_keeps_its_name() {
    let contracts = json!([{
        "file": "src/app/page.rs", "name": "load", "parameters": [],
        "response": { "typescript": "Rpcs" },
    }]);
    let types = json!({ "src/app/page.rs": { "Rpcs": "{ total: number }" } });
    let out = render(&contracts, &types, &[], false);
    assert!(out.contains("    type Rpcs = { total: number };\n"));
    assert!(out.contains("    type Rpcs_ = {\n      load: { payload: {}; response: Rpcs };\n"));
    assert!(out.contains("{ Rpcs: src_app_page_rs.Rpcs_; Sockets: Sockets }"));
}

#[test]
fn a_socket_declares_its_arguments_and_joins_the_application_wide_map() {
    let tree = crate::tree::Tree::new("client-types-sockets");
    tree.file("lib.rs", "");
    tree.file(
        "app/chat/page.rs",
        "#[derive(Deserialize)]\npub struct Seat { pub row: u8 }\n\
         #[socket]\npub async fn chat_room(name: String, seat: Seat, since: Option<i64>, mut socket: Socket) -> Result<()> { todo!() }\n\
         #[socket(auth)]\npub async fn clock(socket: Socket) -> Result<()> { todo!() }",
    );
    let file = tree
        .path()
        .join("app/chat/page.rs")
        .to_string_lossy()
        .replace('\\', "/");
    let out = render(
        &json!([]),
        &json!({}),
        &[socket("chat_room", &file), socket("clock", &file)],
        false,
    );
    assert!(out.contains("    type Seat = { row: number };\n"));
    assert!(out.contains(
        "      chat_room: { args: { name: string; seat: Seat; since?: number | null }; send: any; receive: any };\n"
    ));
    assert!(out.contains("      clock: { args: {}; send: any; receive: any };\n"));
    assert!(out.contains("    type Rpcs = {};\n"));
    let namespace = out
        .lines()
        .find_map(|line| line.trim().strip_prefix("namespace "))
        .and_then(|rest| rest.strip_suffix(" {"))
        .unwrap();
    assert!(out.contains(&format!("  type Sockets = {namespace}.Sockets;\n")));
}
