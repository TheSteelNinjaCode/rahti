use super::*;

#[test]
fn local_cases_require_bounded_load_and_strict_steps() {
    for path in ["//host", "/\\host", "/a#b", "/a?secret", "http://remote"] {
        assert!(parse("profile", &[path]).is_err());
    }
    for args in [
        vec!["rpc", "save", "--clients", "0"],
        vec!["rpc", "save", "--count", "10001"],
        vec!["rpc", "save", "--args", "[]"],
        vec!["rpc", "save", "--frame", "1"],
        vec!["socket", "gate"],
        vec![
            "socket",
            "gate",
            "--frame",
            "1",
            "--count",
            "10000",
            "--replies",
            "256",
        ],
    ] {
        assert!(parse("stress", &args).is_err(), "{args:?}");
    }
    assert!(steps(&json!([{"click":"button","code":"alert()"}])).is_err());
    assert!(steps(&json!([{"selector":"p","text":"ok"}])).is_ok());
    assert!(steps(&json!([{"navigate":"//outside"}])).is_err());
    assert!(steps(&json!([{"waitPath":"/ok?token=x"}])).is_err());
    let case = parse(
        "stress",
        &[
            "socket",
            "gate",
            "--args",
            r#"{"copies":8}"#,
            "--frame",
            "0",
            "--replies",
            "8",
        ],
    )
    .unwrap();
    assert_eq!(case[0]["args"]["copies"], 8);
    assert_eq!(case[0]["replies"], 8);
}

#[test]
fn a_browser_exercise_checks_outcomes_without_returning_values() {
    if find_browser().is_none() {
        assert!(!std::env::var("RAHTI_BROWSER_REQUIRED").is_ok_and(|s| s == "1"));
        return;
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for mut stream in listener.incoming().flatten() {
            let mut buffer = [0; 2048];
            let _ = stream.read(&mut buffer);
            if buffer.starts_with(b"GET /data ") {
                let _=stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{\"text\":\"ready\"}");
                continue;
            }
            let body = r#"<!doctype html><a href="/next">Next</a><button>Run</button><p></p><script>
            document.querySelector('button').onclick=()=>document.querySelector('p').textContent='ready';
            window.pp={rpc: async (name,args)=>args.value};
            const recorder=window[Symbol.for("rahti.trace")];
            if(recorder){
                document.querySelector("button").onclick=recorder.table("handlers",{a: async ()=>{
                    recorder.read("submit");
                    const data=await (await fetch(location.origin+"/data",{headers:{"X-PP-Function":"save"}})).json();
                    new WebSocket("ws://"+location.host+"/__pulsepoint/ws?name=example&token=private");
                    const scope=recorder.table("scripts",{b:()=>({greeting:data,copy:{...data},untouched:123})}).b();
                    document.querySelector("p").textContent=scope.greeting.text+scope.copy.text;
                }}).a;
            }
            </script>"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let run = |command, args: &[&str]| {
        let spec = parse(command, args).unwrap().remove(0);
        exercise(&base, spec, command == "profile", &Value::Null).unwrap()
    };
    let journey = run(
        "profile",
        &[
            "/",
            "--steps",
            r#"[{"click":"button"},{"selector":"p","text":"ready"}]"#,
        ],
    );
    assert_eq!(journey["ok"], true);
    assert_eq!(journey["samples"].as_array().unwrap().len(), 2);
    let across = run(
        "profile",
        &[
            "/",
            "--steps",
            r#"[{"click":"a"},{"waitPath":"/next"},{"navigate":"/third"},{"click":"button"},{"selector":"p","text":"ready"}]"#,
        ],
    );
    assert_eq!(across["ok"], true, "{across}");
    let wrong = run(
        "profile",
        &[
            "/",
            "--timeout-ms",
            "1000",
            "--steps",
            r#"[{"waitPath":"/wrong"}]"#,
        ],
    );
    assert_eq!(wrong["runs"][0]["step"], 1);
    let traced = run(
        "profile",
        &[
            "/",
            "--trace",
            "--steps",
            r#"[{"click":"button"},{"selector":"p","text":"ready"}]"#,
        ],
    );
    let doc = &traced["trace"]["documents"][0];
    assert_eq!(doc["requests"][0]["flow"]["name"], "greeting", "{doc}");
    assert_eq!(
        doc["requests"][0]["flow"]["sequence"],
        doc["events"][1]["sequence"]
    );
    assert_eq!(doc["sockets"][0]["name"], "example");
    assert!(!doc.to_string().contains("private"));
    assert_eq!(doc["events"][0]["reads"][0], "submit", "{traced}");
    assert_eq!(
        doc["events"][1]["scopeAccesses"],
        json!(["greeting", "copy"])
    );
    assert_eq!(
        doc["events"][1]["responseReads"],
        json!([{"rpc":1,"name":"greeting"}])
    );
    assert_eq!(
        doc["requests"][0]["initiator"],
        doc["events"][0]["sequence"]
    );
    assert_eq!(doc["requests"][0]["method"], "save");
    assert_eq!(doc["requests"][0]["script"], "af63df4c8601f1a5");
    assert!(doc["requests"][0]["domMs"].is_number());
    assert!(!traced.to_string().contains("ready"));
    let mismatch = run(
        "stress",
        &[
            "rpc",
            "echo",
            "--args",
            r#"{"value":"private-value"}"#,
            "--expect",
            "1",
        ],
    );
    assert_eq!(mismatch["ok"], false);
    assert!(!mismatch.to_string().contains("private-value"));
}

#[test]
fn reproduction_is_opt_in_bounded_and_keeps_the_original_failure() {
    let spec = parse("profile", &["/", "--trace", "--repro"])
        .unwrap()
        .remove(0);
    assert_eq!(spec["trace"], true);
    let failure = json!({"ok":false,"runs":[{"step":2,"reason":"Step timed out"}]});
    for (second, expected) in [
        (failure.clone(), "reproduced"),
        (json!({"ok":true}), "passedOnReplay"),
        (
            json!({"ok":false,"runs":[{"step":3,"reason":"Step timed out"}]}),
            "differentFailure",
        ),
    ] {
        let mut calls = 0;
        let result = reproduce(&spec, || {
            calls += 1;
            Ok(if calls == 1 {
                failure.clone()
            } else {
                second.clone()
            })
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(result["ok"], false);
        assert_eq!(result["reproduction"]["outcome"], expected);
    }
    let mut calls = 0;
    reproduce(&json!({}), || {
        calls += 1;
        Ok(failure.clone())
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert!(parse("stress", &["rpc", "go", "--repro", "--repro"]).is_err());
}

#[test]
fn server_trace_joins_only_unique_matching_rpc_tokens() {
    let mut report = json!({"documents":[{"requests":[{"traceId":"a","method":"list"},{"traceId":"b","method":"list"},{"traceId":"c","method":"list"},{"method":"list"}]}]});
    let db = json!({"traces":[{"id":"a","mode":"rpc:list","timeline":[{}]},{"id":"b","mode":"rpc:other"},{"id":"c","mode":"rpc:list"},{"id":"c","mode":"rpc:list"}]});
    trace::correlate(&mut report, &db);
    assert_eq!(report["linkedRpcs"], 1);
    assert_eq!(report["documents"][0]["requests"][0]["server"]["id"], "a");
}

#[test]
fn traces_keep_duplicate_source_candidates_without_unrelated_sites() {
    let report = trace::test_report();
    let doc = &report["documents"][0];
    assert_eq!(doc["possibleRefetches"], 1);
    assert_eq!(doc["requests"][2]["possibleRefetchOf"], 1);
    assert_eq!(report["sourceCandidates"].as_array().unwrap().len(), 2);
    assert_eq!(report["socketCandidates"][0]["name"], "echo");
    assert_eq!(report["socketCandidates"][0]["line"], 42);
    assert!(
        report["sourceCandidates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["component"] == "Card")
    );
    assert!(!report.to_string().contains("unrelated"));
}

#[test]
fn minimization_keeps_the_original_failing_action_and_necessary_setup() {
    let spec = json!({"steps":[{"click":"irrelevant"},{"click":"needed"},{"click":"noise"},{"selector":"p","text":"secret"},{"click":"after"}]});
    let fail = |step: usize| json!({"ok":false,"runs":[{"reason":"Step timed out","step":step}]});
    let reduced = minimize(&spec, &fail(4), |input| {
        let steps = input["steps"].as_array().unwrap();
        assert_eq!(steps.last().unwrap()["text"], "secret");
        Ok(if steps.iter().any(|s| s["click"] == "needed") {
            fail(steps.len())
        } else {
            json!({"ok":true})
        })
    });
    assert_eq!(reduced["keepSteps"], json!([2, 4]));
    assert!(reduced["attempts"].as_u64().unwrap() <= 8);
    assert!(!reduced.to_string().contains("secret"));
}

#[test]
fn diagnoses_use_nearby_failed_requests_only() {
    let mut report = json!({"runs":[{"reason":"Text mismatch","step":3}],
        "trace":{"documents":[{"requests":[{"rpc":1,"step":2,"status":422,"method":"save"}]}]}});
    assert_eq!(diagnose(&report)["category"], "validation");
    report["runs"][0]["step"] = json!(5);
    assert_eq!(diagnose(&report)["category"], "assertion");
    report["runs"][0] = json!({"reason":"RPC failed","statuses":{"429":2}});
    assert_eq!(diagnose(&report)["category"], "rateLimit");
}

#[test]
fn a_profile_takes_a_bounded_delay_and_an_account_it_never_repeats() {
    let spec = parse("profile", &["/orders", "--db-delay", "50"]).unwrap();
    assert_eq!(spec[0]["dbDelay"], 50);
    assert!(parse("profile", &["/orders", "--db-delay", "5000"]).is_err());
    assert!(parse("profile", &["/orders", "--db-delay", "0"]).is_err());
    assert!(parse("stress", &["rpc", "save", "--db-delay", "50"]).is_err());

    let account = r#"{"password":"synthetic"}"#;
    let spec = parse(
        "profile",
        &["/orders", "--sign-in", "/login", "sign_in", account],
    )
    .unwrap();
    assert_eq!(spec[0]["signIn"][0]["rpc"], "sign_in");
    let refused = parse(
        "profile",
        &["/orders", "--sign-in", "/login", "sign_in", "synthetic"],
    );
    assert!(!refused.unwrap_err().contains("synthetic"));
}

#[test]
fn a_distance_report_separates_the_trips_from_the_work() {
    let ran = |far: Value, queries: u64| {
        json!({"instrumented":true,"samples":[{"route":"/orders","mode":"document",
            "sample":{"elapsedMs":212.04,"queries":queries,"simulated":far}}]})
    };
    let report = distance(&ran(json!({"trips":6,"inARow":4,"waitedMs":200.}), 6), 50);
    assert_eq!(
        report["requests"][0],
        json!({"route":"/orders","mode":"document","queries":6,"trips":6,"inARow":4,
            "elapsedMs":212.0,"withoutDelayMs":12.0})
    );
    assert!(report["next"].as_str().unwrap().contains("try_join!"));
    let next = |ran: Value| distance(&ran, 50)["next"].as_str().unwrap().to_string();
    assert!(next(ran(Value::Null, 3)).contains("No query passed through the delay"));
    assert!(next(ran(Value::Null, 0)).contains("A cache may have answered"));
    assert!(next(json!({"instrumented":false})).contains("metric callback"));
}
