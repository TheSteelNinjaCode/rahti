use super::*;

#[test]
fn plans_accept_only_bounded_lookups() {
    assert!(request(&["explain", "job", "status", "run_at"]).is_ok());
    for args in [
        &["explain", "job", "name;DROP"][..],
        &["explain", "job"],
        &["explain", "job", "id", "id"],
        &["verify", "production"],
    ] {
        assert!(request(args).is_err());
    }
}

#[test]
fn differences_include_type_nullability_and_missing_constraints() {
    let catalog = json!({"tables":[{"name":"invoice","columns":[{"name":"reference","primaryKey":false,"optional":false,"rustType":"String","unique":true}]}]});
    let actual = json!({"tables":[{"name":"invoice","columns":[{"name":"reference","pk":0,"required":false,"type":"INTEGER"}]}]});
    let report = verify(&catalog, &actual);
    assert_eq!(report["ok"], false);
    assert_eq!(list(&report, "differences").len(), 3);
    assert_eq!(
        verify(&catalog, &json!({"tables":[]}))["differences"][0]["issue"],
        "missing-table"
    );
}

#[test]
fn offline_plans_report_access_paths_without_predicates() {
    let pg=br#"[{"Plan":{"Node Type":"Nested Loop","Plans":[{"Node Type":"Seq Scan","Relation Name":"invoice","Filter":"secret","Plan Rows":1200,"Actual Rows":1.00,"Actual Loops":12}]}}]"#;
    let mysql=br#"{"query_block":{"nested_loop":[{"table":{"table_name":"invoice","access_type":"ref","key":"customer_id","attached_condition":"secret"}}]}}"#;
    let a = plan("postgres", &pg[..]).unwrap();
    let b = plan("mysql", &mysql[..]).unwrap();
    assert_eq!(a["nodes"][1]["scan"], true);
    assert_eq!(a["nodes"][1]["estimateMismatch"], true);
    assert_eq!(a["nodes"][1]["actualRows"], 1.0);
    assert_eq!(a["nodes"][1]["suggestions"].as_array().unwrap().len(), 3);
    assert_eq!(b["nodes"][0]["index"], "customer_id");
    assert!(!a.to_string().contains("secret") && !b.to_string().contains("secret"));
    assert!(plan("mysql", &pg[..]).is_err());
    assert!(plan("postgres", &b"{}"[..]).is_err());
}

#[test]
fn postgres_verification_uses_a_named_database_and_real_key_columns() {
    for name in [
        "",
        "postgres://user:pw@localhost/db",
        "service=other",
        "db\n",
    ] {
        assert!(!postgres_database(name));
    }
    assert!(postgres_database("test-db.1"));
    let catalog = json!({"tables":[{"name":"T","columns":[
        {"name":"key","primaryKey":true,"optional":false,"rustType":"i64"},
        {"name":"data","primaryKey":false,"optional":true,"rustType":"Option<Vec<u8>>","unique":true}
    ]}]});
    let mut actual = json!({"engine":"postgres","tables":[{"name":"T","columns":[
        {"name":"key","pk":1,"required":true,"type":"bigint"},
        {"name":"data","pk":0,"required":false,"type":"bytea"}
    ],"indexes":[{"unique":true,"partial":false,"columns":["data"]}]}]});
    assert_eq!(verify(&catalog, &actual)["ok"], true);
    actual["tables"][0]["indexes"][0]["partial"] = json!(true);
    assert_eq!(
        verify(&catalog, &actual)["differences"][0]["issue"],
        "missing-unique"
    );
}

#[test]
fn postgres_types_distinguish_timestamps_and_integer_widths() {
    assert_eq!(
        compatible(
            "Option < DateTime >",
            "timestamp(3) without time zone",
            true
        ),
        Some(true)
    );
    assert_eq!(
        compatible("DateTime", "timestamp with time zone", true),
        Some(false)
    );
    assert_eq!(
        compatible("String", "character varying(48)", true),
        Some(true)
    );
    assert_eq!(compatible("i32", "bigint", true), Some(false));
    assert_eq!(compatible("i32", "interval", true), Some(false));
}
