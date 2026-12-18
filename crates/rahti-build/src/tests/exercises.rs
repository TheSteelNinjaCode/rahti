use super::*;
#[test]
fn summaries_are_opt_in_bounded_and_replace_the_last_case() {
    let tree = crate::tree::Tree::new("exercise-summary");
    tree.file(".rahti/manifest.json", "{}");
    assert!(latest(tree.path()).is_err());
    let status = json!({"boot":"abc"});
    let data = json!({"ok":false,"results":[{"kind":"profile","path":"/test","ok":false,
        "args":"private","trace":{"linkedRpcs":1,"documents":[{"possibleRefetches":2,"rpcCount":42,"requests":[{"requestId":"private"}]}]},
        "runs":[{"step":2,"reason":"Step timed out","text":"private"}]}]});
    publish(tree.path(), &status, &data).unwrap();
    let report = latest(tree.path()).unwrap();
    assert_eq!(report["sameBoot"], false);
    assert_eq!(report["cases"][0]["step"], 2);
    assert_eq!(report["cases"][0]["trace"]["rpcCount"], 42);
    assert_eq!(report["cases"][0]["trace"]["linkedRpcs"], 1);
    assert_eq!(report["cases"][0]["trace"]["possibleRefetches"], 2);
    assert!(!report.to_string().contains("private"));
    publish(tree.path(), &status, &json!({"ok":true,"results":[]})).unwrap();
    assert_eq!(latest(tree.path()).unwrap()["ok"], true);
}

#[test]
fn compares_only_matching_cases_and_bounds_history() {
    let tree = crate::tree::Tree::new("exercise-history");
    tree.file(".rahti/manifest.json", "{}");
    let share = |id: &str, ok: bool, elapsed: u64| {
        publish(
            tree.path(),
            &json!({"boot":"boot"}),
            &json!({"ok":ok,
        "results":[{"caseId":id,"ok":ok,"runs":[{"elapsedMs":elapsed}]}]}),
        )
        .unwrap()
    };
    for _ in 0..14 {
        share("a", true, 100);
    }
    assert!(share("b", false, 500)[0].is_null());
    assert_eq!(
        share("a", true, 250)[0]["regressions"],
        json!(["elapsedMs"])
    );
    assert_eq!(share("a", false, 300)[0]["regressions"], json!(["failure"]));
    assert_eq!(
        history(tree.path()).unwrap()["history"]
            .as_array()
            .unwrap()
            .len(),
        11
    );
    assert!(latest(tree.path()).unwrap().get("history").is_none());
}

#[test]
fn database_history_compares_only_fresh_matching_samples() {
    let tree = crate::tree::Tree::new("db-history");
    tree.file(".rahti/manifest.json", "{}");
    let save = |boot: &str, code: u16, count: u64, queries: u64| {
        let case = json!({"route":"/notes","mode":"rpc:list","backend":"sqlite","httpStatus":code,
            "samples":count,"queries":queries});
        publish_cases(
            tree.path(),
            &json!({"boot":boot}),
            Value::Null,
            vec![case],
            true,
        )
        .unwrap()
    };
    assert!(save("a", 200, 1, 8)["cases"][0]["comparison"].is_null());
    assert_eq!(
        save("a", 200, 1, 8)["cases"][0]["comparison"]["newSample"],
        false
    );
    assert_eq!(
        save("b", 200, 1, 2)["cases"][0]["comparison"]["delta"]["queries"],
        -6.
    );
    assert!(save("b", 303, 2, 0)["cases"][0]["comparison"].is_null());
    for i in 3..20 {
        save("b", 200, i, 2);
    }
    assert_eq!(
        list(&database_history(tree.path()).unwrap(), "history").len(),
        11
    );
    assert!(latest(tree.path()).is_err());
}
