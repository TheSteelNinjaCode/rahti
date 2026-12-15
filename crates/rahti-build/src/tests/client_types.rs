use super::*;
use serde_json::json;

fn render(contracts: &Value, types: &Value, sockets: &[Rpc], tailwind: bool) -> String {
    generate(contracts, types, sockets, tailwind).0
}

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

/// What an rpc answers is named by the rpc alone, for a JSDoc type in a
/// component the value is handed to; a name two pages share is either's.
#[test]
fn an_rpc_response_is_named_by_the_rpc() {
    let contract = |file: &str, name: &str, response: &str| {
        json!({
            "file": file, "name": name, "parameters": [],
            "response": { "typescript": response },
        })
    };
    let contracts = json!([
        contract("src/components/cart.rs", "cart", "CartView"),
        contract("src/app/a/page.rs", "save", "number"),
        contract("src/app/b/page.rs", "save", "string"),
    ]);
    let types = json!({ "src/components/cart.rs": { "CartView": "{ total: number }" } });
    let out = render(&contracts, &types, &[], false);
    assert!(
        out.contains("    cart: src_components_cart_rs.Rpcs[\"cart\"];\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "    save: src_app_a_page_rs.Rpcs[\"save\"] | src_app_b_page_rs.Rpcs[\"save\"];\n"
        ),
        "{out}"
    );
    assert!(
        out.contains(
            "  type Response<Name extends keyof AllRpcs> = AllRpcs[Name][\"response\"];\n"
        ),
        "{out}"
    );
    assert!(
        out.contains("  type Payload<Name extends keyof AllRpcs> = AllRpcs[Name][\"payload\"];\n"),
        "{out}"
    );
    // An app with no rpc still declares both.
    let none = render(&json!([]), &json!({}), &[], false);
    assert!(none.contains("  type AllRpcs = {};\n"), "{none}");
    assert!(none.contains("type Response<"), "{none}");
}

/// A socket's frames are typed from its body: what it reads with
/// `recv::<T>()` is what the browser sends, and what it writes is what the
/// browser receives.
#[test]
fn typed_socket_echo_requires_an_unambiguous_binding() {
    let tree = crate::tree::Tree::new("client-types-echo");
    tree.file("lib.rs", "");
    tree.file(
        "app/page.rs",
        r#"
        #[socket]
        pub async fn delegated(mut socket: Socket) {
            socket.recv::<u32>().await;
            register(socket.typed_sender::<String>());
        }
        #[socket]
        pub async fn burst(mut socket: Socket) -> Result<()> {
            while let Some(seq) = socket.recv::<u32>().await? {
                for _ in 0..8 {
                    if !socket.send(&seq).await { break; }
                }
            }
            Ok(())
        }
        #[socket]
        pub async fn shadow(mut socket: Socket) -> Result<()> {
            while let Some(seq) = socket.recv::<u32>().await? {
                for seq in strings(seq) { socket.send(&seq).await; }
            }
            Ok(())
        }
        #[socket]
        pub async fn other(sock: Socket) -> Result<()> {
            if let Some(seq) = source.recv::<u32>().await? { sock.send(&seq).await; }
            Ok(())
        }
    "#,
    );
    let file = tree
        .path()
        .join("app/page.rs")
        .to_string_lossy()
        .replace('\\', "/");
    let (out, meta) = generate(
        &json!([]),
        &json!({}),
        &[
            socket("burst", &file),
            socket("delegated", &file),
            socket("shadow", &file),
            socket("other", &file),
        ],
        false,
    );
    assert_eq!(meta["delegated"]["receive"], "string");
    assert_eq!(meta["delegated"]["contractComplete"], true);
    assert_eq!(meta["burst"]["receive"], "number");
    assert_eq!(meta["burst"]["contractComplete"], true);
    assert_eq!(meta["shadow"]["contractComplete"], false);
    assert!(!meta["shadow"]["gaps"].as_array().unwrap().is_empty());
    assert!(
        out.contains("burst: { args: {}; send: number; receive: number }"),
        "{out}"
    );
    assert!(
        out.contains("shadow: { args: {}; send: number; receive: any }"),
        "{out}"
    );
    assert!(
        out.contains("other: { args: {}; send: any; receive: any }"),
        "{out}"
    );
}

#[test]
fn a_sockets_frames_are_typed_from_its_body() {
    let tree = crate::tree::Tree::new("client-types-frames");
    tree.file("lib.rs", "");
    tree.file(
        "app/echo/page.rs",
        "#[derive(Deserialize)]\npub struct Said { pub text: String }\n\
         #[derive(Serialize)]\npub struct Reply { pub number: u32, pub text: String }\n\
         #[socket]\npub async fn echo(greeting: String, mut socket: Socket) -> Result<()> {\n\
             socket.send(&Reply { number: 0, text: greeting }).await;\n\
             while let Some(said) = socket.recv::<Said>().await? {\n\
                 let reply = Reply { number: 1, text: said.text };\n\
                 if !socket.send(&reply).await { break; }\n\
                 other.send(&said);\n\
             }\n\
             Ok(())\n\
         }\n\
         #[socket]\npub async fn room(mut socket: Socket) -> Result<()> {\n\
             keep(socket.sender());\n\
             while let Some(text) = socket.recv::<String>().await? { socket.send(&format!(\"{text}\")).await; }\n\
             Ok(())\n\
         }\n\
         #[socket]\npub async fn raw(mut socket: Socket) -> Result<()> {\n\
             let value = socket.recv().await?;\n\
             socket.send(&value).await;\n\
             Ok(())\n\
         }",
    );
    let file = tree
        .path()
        .join("app/echo/page.rs")
        .to_string_lossy()
        .replace('\\', "/");
    let out = render(
        &json!([]),
        &json!({}),
        &[
            socket("echo", &file),
            socket("room", &file),
            socket("raw", &file),
        ],
        false,
    );
    assert!(
        out.contains("      echo: { args: { greeting: string }; send: Said; receive: Reply };\n"),
        "{out}"
    );
    // A sender handed elsewhere may write anything.
    assert!(
        out.contains("      room: { args: {}; send: string; receive: any };\n"),
        "{out}"
    );
    // Nothing names the types.
    assert!(
        out.contains("      raw: { args: {}; send: any; receive: any };\n"),
        "{out}"
    );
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

#[test]
fn typed_event_is_separate_from_the_awaited_response() {
    let out = render(
        &json!([{"file":"page.rs","name":"count","parameters":[],
        "response":{"transport":"stream","typescript":null,"chunk":{"typescript":"number"}}}]),
        &json!({}),
        &[],
        false,
    );
    assert!(out.contains("response: void; chunk: number"));
    assert!(out.contains("type Chunk<Name"));
}

#[test]
fn direct_socket_helpers_are_traced_and_unknown_handoffs_stay_open() {
    let parsed = syn::parse_file(
        r#"
        #[socket] async fn relay(mut socket:Socket){ self::handle(1,&mut socket).await; }
        async fn handle(id:u32,conn:&mut Socket) {
            conn.recv::<String>().await;
            write(conn).await;
        }
        async fn write(conn:&Socket) { conn.send(&"hello").await; }
        #[socket] async fn unknown(socket:Socket) {
            socket.send(&"hello").await;
            external(socket);
        }
    "#,
    )
    .unwrap();
    let mut functions = vec![];
    socket_functions(&parsed.items, &mut functions);
    let mut helpers = vec![];
    let f = frames(functions[0].0, &parsed.items, &mut helpers);
    assert_eq!(helpers.len(), 2);
    assert_eq!(helpers[1]["name"], "write");
    assert_eq!(f.read.unwrap().len(), 1);
    assert_eq!(f.written.unwrap().len(), 1);
    let other = frames(functions[1].0, &parsed.items, &mut vec![]);
    assert!(other.read.is_none() && other.written.is_none());
}
