use super::*;

#[test]
fn the_module_registers_each_entry_once_in_a_stable_order() {
    let entries = [
        ClientCode {
            kind: ClientKind::Handler,
            key: "save()",
            js: "function (__pp_scope, __pp_event) {}",
            props_only: false,
        },
        ClientCode {
            kind: ClientKind::Expression,
            key: "b + 1",
            js: "(__pp_scope) => 2",
            props_only: false,
        },
        ClientCode {
            kind: ClientKind::Expression,
            key: "a",
            js: "(__pp_scope) => 1",
            props_only: false,
        },
        ClientCode {
            kind: ClientKind::Expression,
            key: "a",
            js: "(__pp_scope) => 1",
            props_only: false,
        },
    ];

    let module = build(&entries);
    let reversed = build(entries.iter().rev());

    assert_eq!(module.source, reversed.source);
    assert_eq!(module.etag, reversed.etag);
    assert_eq!(module.source.matches("\"a\":").count(), 1);
    assert!(module.source.contains("globalThis.pp.registerClient({"));
    let a = module.source.find("\"a\":").unwrap();
    let b = module.source.find("\"b + 1\":").unwrap();
    let save = module.source.find("\"save()\":").unwrap();
    assert!(a < b && b < save);
}

#[test]
fn script_data_is_one_escaped_json_array() {
    let mut out = String::new();
    write_script_data(
        &[&"a\"</script>", &"it's & <b>", &3_u8, &Option::<u8>::None],
        &mut out,
    );
    // Single-quoted: a double quote is itself, and a single quote, an
    // ampersand and the angle brackets are references.
    assert_eq!(
        out,
        " pp-data='[\"a\\\"\\u003c/script&gt;\",\"it&#39;s &amp; \\u003cb&gt;\",3,null]'"
    );
}

/// A template patch rewrites where its file's client code is written: the
/// file's compiled origins give way to the patched ones, and every other
/// file keeps its own.
#[test]
fn a_patched_file_places_its_code_where_it_is_written_now() {
    static COMPILED: [ClientOrigin; 2] = [
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "tick",
            file: "src/app/lab/page.rs",
            line: 9,
            component: "page_lab",
            attribute: "",
        },
        ClientOrigin {
            kind: ClientKind::Expression,
            key: "taps",
            file: "src/components/room.rs",
            line: 213,
            component: "room_1",
            attribute: "",
        },
    ];
    static MOVED: ClientOrigin = ClientOrigin {
        kind: ClientKind::Expression,
        key: "tick",
        file: "src/app/lab/page.rs",
        line: 12,
        component: "page_lab",
        attribute: "",
    };
    let patched = [("src/app/lab/page.rs".to_string(), vec![&MOVED])];
    let origins = patched_origins(COMPILED.iter(), &patched);
    let places: Vec<String> = origins
        .iter()
        .map(|origin| format!("{}:{}", origin.file, origin.line))
        .collect();
    assert_eq!(
        places,
        ["src/components/room.rs:213", "src/app/lab/page.rs:12"]
    );
}

#[test]
fn trace_hooks_are_development_only_and_keep_source_positions() {
    let (module, placed) = build_placed(&[ClientCode {
        kind: ClientKind::Expression,
        key: "count",
        js: "scope => scope.count",
        props_only: false,
    }]);
    assert_eq!(
        module.source.contains("rahti.trace"),
        cfg!(debug_assertions)
    );
    let line = module.source.lines().nth(placed[0].first_line - 1).unwrap();
    assert!(line.contains("scope => scope.count"));
    assert!(line.contains("\"count\": scope => scope.count"));
    assert_eq!(
        module.source.contains("__pp_table('expressions'"),
        cfg!(debug_assertions)
    );
}
