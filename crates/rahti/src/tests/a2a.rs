use super::*;
use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use tokio::sync::Notify;
use tower::ServiceExt;

const TOKEN: &str = "example-test-token-1234567890123456";
const PARTNER: &str = "partner-test-token-123456789012345678";

const SKILLS: &[Skill] = &[
    Skill {
        id: "reply",
        name: "Reply",
        description: "Replies with text",
        tags: &["test"],
        examples: &["Say hello"],
    },
    Skill {
        id: "status",
        name: "Status",
        description: "Reports status",
        tags: &[],
        examples: &[],
    },
];

fn agent() -> Agent {
    Agent {
        name: "Test Agent",
        description: "Replies with text",
        version: "0.1.0",
        skills: SKILLS,
        provider: Some(Provider {
            organization: "Example",
            url: "https://example.test",
        }),
        documentation_url: Some("https://example.test/docs"),
        icon_url: None,
    }
}

fn credentials() -> Vec<(Arc<str>, String)> {
    callers(Some(TOKEN), Some(&format!("partner={PARTNER}"))).unwrap()
}

fn serve<F, Fut, R>(reply: F) -> Router
where
    F: Fn(Message) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = crate::Result<R>> + Send + 'static,
    R: Into<Reply> + 'static,
{
    configured_routes(
        agent(),
        Some("https://example.test".to_owned()),
        credentials(),
        reply,
    )
}

fn make_router() -> Router {
    serve(|message: Message| async move { Ok(format!("Reply: {}", message.text)) })
}

/// A handler whose long work waits on `gate`, so a test decides when a task
/// ends.
fn task_router(gate: Arc<Notify>) -> Router {
    serve(move |message: Message| {
        let gate = gate.clone();
        async move {
            Ok(match message.text.as_str() {
                "wait" => Reply::task(move |progress| async move {
                    progress.report("Halfway");
                    gate.notified().await;
                    Ok(Reply::text("done").with_data(json!({"rows": 3})))
                }),
                "fail" => {
                    Reply::task(|_| async { Err(crate::Error::internal("a private detail")) })
                }
                "panic" => Reply::task(|_| async { panic!("a private panic") }),
                "quick" => Reply::task(|_| async { Ok(Reply::text("quick result")) }),
                other => Reply::text(format!("Reply: {other}")),
            })
        }
    })
}

fn rpc_request(token: Option<&str>, version: &str, method: &str, params: Value) -> Request<Body> {
    let mut request = Request::post("/a2a")
        .header(header::CONTENT_TYPE, "application/json")
        .header("A2A-Version", version);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request
        .body(Body::from(
            json!({"jsonrpc":"2.0", "id":7, "method":method, "params":params}).to_string(),
        ))
        .unwrap()
}

async fn body(response: Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

/// One call as the default caller, answered with its JSON-RPC envelope.
async fn call(router: &Router, method: &str, params: Value) -> Value {
    call_as(router, TOKEN, method, params).await
}

async fn call_as(router: &Router, token: &str, method: &str, params: Value) -> Value {
    let response = router
        .clone()
        .oneshot(rpc_request(Some(token), "1.0", method, params))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    body(response).await
}

/// A streamed call, read to its end: the `result` of every event.
async fn events(router: &Router, method: &str, params: Value) -> Vec<Value> {
    let response = router
        .clone()
        .oneshot(rpc_request(Some(TOKEN), "1.0", method, params))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|json| {
            let event: Value = serde_json::from_str(json.trim()).unwrap();
            assert_eq!(event["jsonrpc"], "2.0");
            assert_eq!(event["id"], 7);
            event["result"].clone()
        })
        .collect()
}

fn text_message(text: &str) -> Value {
    json!({"message":{"role":"ROLE_USER","messageId":"incoming","parts":[{"text":text}]}})
}

/// Poll a task until it leaves the working state.
async fn finished(router: &Router, id: &str) -> Value {
    for _ in 0..200 {
        let task = call(router, "GetTask", json!({"id": id})).await["result"].clone();
        if task["status"]["state"] != "TASK_STATE_WORKING" {
            return task;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("task {id} never finished");
}

#[tokio::test]
async fn discovery_and_bearer_authenticated_direct_reply_follow_the_wire_contract() {
    let router = make_router();
    let card = router
        .clone()
        .oneshot(
            Request::get("/.well-known/agent-card.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(card.status(), StatusCode::OK);
    let card = body(card).await;
    assert_eq!(
        card["supportedInterfaces"][0]["url"],
        "https://example.test/a2a"
    );
    assert_eq!(card["supportedInterfaces"][0]["protocolVersion"], "1.0");
    assert_eq!(
        card["securitySchemes"]["bearer"]["httpAuthSecurityScheme"]["scheme"],
        "Bearer"
    );
    assert_eq!(
        card["securityRequirements"],
        json!([{"schemes": {"bearer": {"list": []}}}])
    );
    assert_eq!(card["capabilities"]["streaming"], true);
    assert_eq!(card["capabilities"]["pushNotifications"], false);
    assert_eq!(
        card["defaultInputModes"],
        json!(["text/plain", "application/json"])
    );
    assert_eq!(card["provider"]["organization"], "Example");
    assert_eq!(card["documentationUrl"], "https://example.test/docs");
    assert!(card.get("iconUrl").is_none());
    let ids: Vec<&str> = card["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|skill| skill["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["reply", "status"]);
    assert_eq!(card["skills"][0]["examples"], json!(["Say hello"]));
    assert!(card["skills"][1].get("examples").is_none());
    assert!(!card.to_string().contains(TOKEN) && !card.to_string().contains(PARTNER));

    let params = text_message("hello");
    for token in [None, Some("incorrect")] {
        let denied = router
            .clone()
            .oneshot(rpc_request(token, "1.0", "SendMessage", params.clone()))
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
        assert!(denied.headers().contains_key(header::WWW_AUTHENTICATE));
    }

    let response = router
        .oneshot(rpc_request(Some(TOKEN), "1.0", "SendMessage", params))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let response = body(response).await;
    assert_eq!(response["id"], 7);
    let message = &response["result"]["message"];
    assert_eq!(message["role"], "ROLE_AGENT");
    assert_eq!(message["parts"][0]["text"], "Reply: hello");
    assert!(nonempty(message.get("messageId")).is_some());
    assert!(nonempty(message.get("contextId")).is_some());
}

#[tokio::test]
async fn the_version_is_read_from_the_header_or_the_query() {
    let router = make_router();
    let old = router
        .clone()
        .oneshot(rpc_request(
            Some(TOKEN),
            "0.3",
            "SendMessage",
            text_message("hello"),
        ))
        .await
        .unwrap();
    let old = body(old).await;
    assert_eq!(old["error"]["code"], -32009);
    assert_eq!(old["error"]["data"][0]["domain"], "a2a-protocol.org");

    let post = |uri: &str| {
        Request::post(uri)
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({"jsonrpc":"2.0","id":1,"method":"SendMessage","params":text_message("hello")})
                    .to_string(),
            ))
            .unwrap()
    };
    // No version at all is not version 1.0.
    let missing = body(router.clone().oneshot(post("/a2a")).await.unwrap()).await;
    assert_eq!(missing["error"]["code"], -32009);
    let queried = body(router.oneshot(post("/a2a?A2A-Version=1.0")).await.unwrap()).await;
    assert_eq!(
        queried["result"]["message"]["parts"][0]["text"],
        "Reply: hello"
    );
}

#[tokio::test]
async fn request_failures_use_the_documented_json_rpc_codes() {
    let router = make_router();
    let with = |extra: Value| {
        let mut params = text_message("hello");
        for (key, value) in extra.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    for (method, params, code) in [
        ("Unknown", json!({}), -32601),
        ("SendMessage", json!({}), -32602),
        ("SendMessage", text_message("  "), -32602),
        ("GetTask", json!({}), -32602),
        ("ListTasks", json!({"pageSize": 0}), -32602),
        ("ListTasks", json!({"status": "done"}), -32602),
        ("ListTasks", json!({"pageToken": "later"}), -32602),
        ("GetTask", json!({"id": "absent"}), -32001),
        ("CancelTask", json!({"id": "absent"}), -32001),
        ("SubscribeToTask", json!({"id": "absent"}), -32001),
        (
            "SendMessage",
            json!({"message":{"role":"ROLE_USER","messageId":"incoming","taskId":"absent","parts":[{"text":"hello"}]}}),
            -32001,
        ),
        ("GetTaskPushNotificationConfig", json!({}), -32003),
        (
            "SendMessage",
            with(
                json!({"configuration":{"taskPushNotificationConfig":{"url":"https://example.test/hook"}}}),
            ),
            -32003,
        ),
        ("GetExtendedAgentCard", json!({}), -32004),
        (
            "SendMessage",
            json!({"message":{"role":"ROLE_USER","messageId":"incoming","parts":[{"url":"https://example.test/file"}]}}),
            -32005,
        ),
        (
            "SendMessage",
            with(json!({"configuration":{"acceptedOutputModes":["image/png"]}})),
            -32005,
        ),
    ] {
        let response = call(&router, method, params).await;
        assert_eq!(response["id"], 7);
        assert_eq!(response["error"]["code"], code, "{method}");
    }

    let tasks = call(&router, "ListTasks", json!({})).await;
    assert_eq!(tasks["result"]["tasks"], json!([]));
    assert_eq!(tasks["result"]["pageSize"], 50);
    assert_eq!(tasks["result"]["nextPageToken"], "");
}

/// A handler says whose mistake a failure was with the status it returns: a
/// 4xx is the caller's and carries its message, anything else is ours and
/// carries only what the application made public.
#[tokio::test]
async fn a_handler_error_is_the_callers_or_ours_by_its_status() {
    let failing = serve(|message: Message| async move {
        Err::<Reply, _>(match message.text.as_str() {
            "invalid" => crate::Error::new(StatusCode::BAD_REQUEST, "Name an order"),
            "missing" => crate::Error::new(StatusCode::NOT_FOUND, "No such order"),
            "maintenance" => crate::Error::public(StatusCode::SERVICE_UNAVAILABLE, "Back at noon"),
            _ => crate::Error::internal("a private detail"),
        })
    });
    for (text, code, shown) in [
        ("invalid", -32602, "Name an order"),
        ("missing", -32602, "No such order"),
        ("maintenance", -32603, "Back at noon"),
        ("crash", -32603, "An unexpected error occurred."),
    ] {
        let failed = call(&failing, "SendMessage", text_message(text)).await;
        assert_eq!(failed["error"]["code"], code, "{text}");
        assert_eq!(failed["error"]["message"], shown, "{text}");
        assert!(!failed.to_string().contains("private detail"));
    }
}

/// The handler is given the text and data parts, the conversation, the
/// caller's message id and metadata, and which credential was used.
#[tokio::test]
async fn the_handler_receives_the_parts_the_conversation_and_the_verified_caller() {
    let echo = serve(|message: Message| async move {
        let skill = message
            .metadata
            .as_ref()
            .and_then(|metadata| metadata["skill"].as_str())
            .unwrap_or("none")
            .to_owned();
        Ok(Reply::text(format!(
            "{}|{}|{}|{skill}|{}",
            message.text, message.context_id, message.message_id, message.caller
        ))
        .with_data(json!({"received": message.data})))
    });

    let continued = call_as(
        &echo,
        PARTNER,
        "SendMessage",
        json!({"message":{
            "role":"ROLE_USER",
            "messageId":"m-1",
            "contextId":"conversation-1",
            "metadata":{"skill":"echo", "caller":"default"},
            "parts":[{"text":"first"},{"data":{"order":7}},{"text":"second"}],
        }}),
    )
    .await;
    let message = &continued["result"]["message"];
    assert_eq!(message["contextId"], "conversation-1");
    assert_eq!(
        message["parts"][0]["text"],
        "first\nsecond|conversation-1|m-1|echo|partner"
    );
    assert_eq!(
        message["parts"][1]["data"],
        json!({"received": [{"order": 7}]})
    );
    assert_eq!(message["parts"][1]["mediaType"], "application/json");

    // Data alone is a message; with no context of the caller's, the handler
    // sees the one the reply carries.
    let started = call(
        &echo,
        "SendMessage",
        json!({"message":{
            "role":"ROLE_USER",
            "messageId":"m-2",
            "metadata":"not an object",
            "parts":[{"data":[1, 2]}],
        }}),
    )
    .await;
    let message = &started["result"]["message"];
    let context = message["contextId"].as_str().unwrap();
    assert!(!context.is_empty());
    assert_eq!(
        message["parts"][0]["text"],
        format!("|{context}|m-2|none|default").as_str()
    );
}

#[tokio::test]
async fn a_task_runs_past_its_request_and_is_read_listed_and_owned_by_its_caller() {
    let gate = Arc::new(Notify::new());
    let router = task_router(gate.clone());

    let mut params = text_message("wait");
    params["configuration"] = json!({"returnImmediately": true});
    let started = call(&router, "SendMessage", params).await;
    let task = &started["result"]["task"];
    let id = task["id"].as_str().unwrap().to_owned();
    assert_eq!(task["status"]["state"], "TASK_STATE_WORKING");
    assert_eq!(task["history"][0]["parts"][0]["text"], "wait");

    // Progress is the status message a polling caller reads.
    let mut working = call(&router, "GetTask", json!({"id": id})).await["result"].clone();
    for _ in 0..200 {
        if !working["status"]["message"].is_null() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        working = call(&router, "GetTask", json!({"id": id})).await["result"].clone();
    }
    assert_eq!(working["status"]["message"]["parts"][0]["text"], "Halfway");
    assert!(
        working["status"]["timestamp"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );

    // Another credential cannot see, list or cancel it.
    for method in ["GetTask", "CancelTask", "SubscribeToTask"] {
        let other = call_as(&router, PARTNER, method, json!({"id": id})).await;
        assert_eq!(other["error"]["code"], -32001, "{method}");
    }
    let theirs = call_as(&router, PARTNER, "ListTasks", json!({})).await;
    assert_eq!(theirs["result"]["totalSize"], 0);

    // A message cannot be addressed to it, and it can be referred to.
    let mut addressed = text_message("more");
    addressed["message"]["taskId"] = json!(id);
    assert_eq!(
        call(&router, "SendMessage", addressed).await["error"]["code"],
        -32004
    );
    let mut referring = text_message("about that");
    referring["message"]["referenceTaskIds"] = json!([id]);
    assert!(call(&router, "SendMessage", referring).await["error"].is_null());

    gate.notify_one();
    let done = finished(&router, &id).await;
    assert_eq!(done["status"]["state"], "TASK_STATE_COMPLETED");
    assert_eq!(done["artifacts"][0]["parts"][0]["text"], "done");
    assert_eq!(done["artifacts"][0]["parts"][1]["data"], json!({"rows": 3}));

    let late = call(&router, "CancelTask", json!({"id": id})).await;
    assert_eq!(late["error"]["code"], -32002);
    let ended = call(&router, "SubscribeToTask", json!({"id": id})).await;
    assert_eq!(ended["error"]["code"], -32004);

    let brief = call(&router, "GetTask", json!({"id": id, "historyLength": 0})).await;
    assert_eq!(brief["result"]["history"], json!([]));

    let listed = call(
        &router,
        "ListTasks",
        json!({"status": "TASK_STATE_COMPLETED", "contextId": done["contextId"]}),
    )
    .await;
    assert_eq!(listed["result"]["totalSize"], 1);
    assert_eq!(listed["result"]["tasks"][0]["id"], id.as_str());
    assert!(listed["result"]["tasks"][0].get("artifacts").is_none());
    let none = call(
        &router,
        "ListTasks",
        json!({"status": "TASK_STATE_WORKING"}),
    )
    .await;
    assert_eq!(none["result"]["totalSize"], 0);
}

#[tokio::test]
async fn a_waiting_call_returns_the_finished_task_and_failures_stay_private() {
    let router = task_router(Arc::new(Notify::new()));

    let quick = call(&router, "SendMessage", text_message("quick")).await;
    let task = &quick["result"]["task"];
    assert_eq!(task["status"]["state"], "TASK_STATE_COMPLETED");
    assert_eq!(task["artifacts"][0]["parts"][0]["text"], "quick result");

    for text in ["fail", "panic"] {
        let failed = call(&router, "SendMessage", text_message(text)).await;
        let task = &failed["result"]["task"];
        assert_eq!(task["status"]["state"], "TASK_STATE_FAILED", "{text}");
        assert_eq!(
            task["status"]["message"]["parts"][0]["text"],
            "An unexpected error occurred."
        );
        assert!(!failed.to_string().contains("private"));
    }
}

#[tokio::test]
async fn a_running_task_is_canceled_and_stops() {
    let gate = Arc::new(Notify::new());
    let router = task_router(gate.clone());
    let mut params = text_message("wait");
    params["configuration"] = json!({"returnImmediately": true});
    let started = call(&router, "SendMessage", params).await;
    let id = started["result"]["task"]["id"].as_str().unwrap().to_owned();

    let canceled = call(&router, "CancelTask", json!({"id": id})).await;
    assert_eq!(canceled["result"]["status"]["state"], "TASK_STATE_CANCELED");

    // Releasing the work afterwards changes nothing: it was stopped.
    gate.notify_one();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let after = call(&router, "GetTask", json!({"id": id})).await;
    assert_eq!(after["result"]["status"]["state"], "TASK_STATE_CANCELED");
    assert_eq!(after["result"]["artifacts"], json!([]));
}

#[tokio::test]
async fn a_streamed_call_sends_the_reply_or_the_task_and_its_updates() {
    let gate = Arc::new(Notify::new());
    let router = task_router(gate.clone());

    let direct = events(&router, "SendStreamingMessage", text_message("hello")).await;
    assert_eq!(direct.len(), 1);
    assert_eq!(direct[0]["message"]["parts"][0]["text"], "Reply: hello");

    // The permit is stored, so the work passes its gate as soon as it runs.
    gate.notify_one();
    let updates = events(&router, "SendStreamingMessage", text_message("wait")).await;
    let kinds: Vec<&str> = updates
        .iter()
        .map(|update| update.as_object().unwrap().keys().next().unwrap().as_str())
        .collect();
    assert_eq!(
        kinds,
        ["task", "statusUpdate", "artifactUpdate", "statusUpdate"]
    );
    let id = updates[0]["task"]["id"].as_str().unwrap();
    assert_eq!(
        updates[1]["statusUpdate"]["status"]["message"]["parts"][0]["text"],
        "Halfway"
    );
    assert_eq!(updates[2]["artifactUpdate"]["taskId"], id);
    assert_eq!(updates[2]["artifactUpdate"]["lastChunk"], true);
    assert_eq!(
        updates[2]["artifactUpdate"]["artifact"]["parts"][0]["text"],
        "done"
    );
    assert_eq!(
        updates[3]["statusUpdate"]["status"]["state"],
        "TASK_STATE_COMPLETED"
    );
}

#[tokio::test]
async fn a_subscriber_joins_a_running_task_and_reads_it_to_its_end() {
    let gate = Arc::new(Notify::new());
    let router = task_router(gate.clone());
    let mut params = text_message("wait");
    params["configuration"] = json!({"returnImmediately": true});
    let started = call(&router, "SendMessage", params).await;
    let id = started["result"]["task"]["id"].as_str().unwrap().to_owned();

    let reader = {
        let router = router.clone();
        let id = id.clone();
        tokio::spawn(async move { events(&router, "SubscribeToTask", json!({"id": id})).await })
    };
    // Let the subscriber attach before the task is released.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    gate.notify_one();
    let updates = reader.await.unwrap();
    assert_eq!(updates[0]["task"]["id"], id.as_str());
    let last = updates.last().unwrap();
    assert_eq!(
        last["statusUpdate"]["status"]["state"],
        "TASK_STATE_COMPLETED"
    );
}

#[tokio::test]
async fn transport_failures_are_http_statuses_and_envelope_failures_are_json_rpc() {
    let router = make_router();
    let post = |content_type: Option<&str>, payload: String| {
        let mut request = Request::post("/a2a")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header("A2A-Version", "1.0");
        if let Some(content_type) = content_type {
            request = request.header(header::CONTENT_TYPE, content_type);
        }
        request.body(Body::from(payload)).unwrap()
    };

    let untyped = router
        .clone()
        .oneshot(post(None, "{}".into()))
        .await
        .unwrap();
    assert_eq!(untyped.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let oversized = format!(r#"{{"padding":"{}"}}"#, "x".repeat(33 * 1024));
    let oversized = router
        .clone()
        .oneshot(post(Some("application/json"), oversized))
        .await
        .unwrap();
    assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);

    for (payload, code) in [
        ("{not json", -32700),
        (r#"{"jsonrpc":"2.0","method":"SendMessage"}"#, -32600),
        (r#"{"jsonrpc":"1.0","id":1,"method":"SendMessage"}"#, -32600),
    ] {
        let response = router
            .clone()
            .oneshot(post(Some("application/json"), payload.into()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = body(response).await;
        assert_eq!(response["error"]["code"], code, "{payload}");
        assert_eq!(response["id"], Value::Null);
    }
}

#[test]
fn configuration_requires_well_formed_credentials() {
    assert!(valid_token(TOKEN));
    assert!(!valid_token("a-placeholder"));

    let names = |token: Option<&str>, named: Option<&str>| {
        callers(token, named).map(|callers| {
            callers
                .iter()
                .map(|(name, _)| name.to_string())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(names(Some(TOKEN), None).unwrap(), ["default"]);
    assert_eq!(
        names(Some(TOKEN), Some(&format!(" partner = {PARTNER} , "))).unwrap(),
        ["default", "partner"]
    );
    assert_eq!(
        names(None, Some(&format!("partner={PARTNER}"))).unwrap(),
        ["partner"]
    );
    assert_eq!(names(None, None).unwrap(), Vec::<String>::new());
    for refused in [
        format!("partner={PARTNER},partner={TOKEN}"),
        format!("default={PARTNER}"),
        format!("Partner={PARTNER}"),
        "partner=short".to_string(),
        "partner".to_string(),
        // The same secret under two names would say nothing about who called.
        format!("partner={TOKEN}"),
    ] {
        assert!(names(Some(TOKEN), Some(&refused)).is_none(), "{refused}");
    }
    assert!(names(Some("short"), None).is_none());
}

#[cfg(feature = "a2a-client")]
mod client {
    use super::*;

    /// A real listener: the client speaks HTTP, which `oneshot` cannot stand
    /// in for.
    async fn listening(gate: Arc<Notify>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let router = configured_routes(agent(), Some(origin.clone()), credentials(), {
            move |message: Message| {
                let gate = gate.clone();
                async move {
                    Ok(match message.text.as_str() {
                        "wait" => Reply::task(move |_| async move {
                            gate.notified().await;
                            Ok(Reply::text("done"))
                        }),
                        "refuse" => {
                            return Err(crate::Error::new(StatusCode::BAD_REQUEST, "Not that"));
                        }
                        _ => Reply::text(format!(
                            "{} from {} in {}",
                            message.text, message.caller, message.context_id
                        ))
                        .with_data(json!({"echo": message.data})),
                    })
                }
            }
        });
        tokio::spawn(async move { axum::serve(listener, router).await });
        origin
    }

    #[tokio::test]
    async fn the_client_discovers_an_agent_and_exchanges_messages_and_tasks() {
        let gate = Arc::new(Notify::new());
        let origin = listening(gate.clone()).await;

        // Loopback HTTP is a development convenience only.
        assert!(Client::discover_in(&origin, false).await.is_err());

        let client = Client::discover_in(&origin, true)
            .await
            .unwrap()
            .bearer(PARTNER);
        assert_eq!(client.card()["name"], "Test Agent");

        let answer = client
            .send(Outgoing {
                text: "hello".into(),
                data: vec![json!({"order": 7})],
                context_id: Some("conversation-1".into()),
                metadata: None,
            })
            .await
            .unwrap();
        assert_eq!(answer.text, "hello from partner in conversation-1");
        assert_eq!(answer.data, [json!({"echo": [{"order": 7}]})]);
        assert_eq!(answer.context_id, "conversation-1");
        assert!(answer.task_id.is_none());

        let started = client.start("wait").await.unwrap();
        assert!(started.is_running());
        let id = started.task_id.unwrap();
        gate.notify_one();
        let mut task = client.task(&id).await.unwrap();
        for _ in 0..200 {
            if !task.is_running() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            task = client.task(&id).await.unwrap();
        }
        assert_eq!(task.state.as_deref(), Some("TASK_STATE_COMPLETED"));
        assert_eq!(task.text, "done");
        assert!(client.cancel(&id).await.is_err());

        // A remote failure is a private diagnostic, never a public message.
        let refused = client.send("refuse").await.unwrap_err();
        assert!(refused.message().contains("Not that"));
        assert!(refused.status().is_server_error());

        let anonymous = Client::discover_in(&origin, true).await.unwrap();
        assert!(anonymous.send("hello").await.is_err());
    }
}
