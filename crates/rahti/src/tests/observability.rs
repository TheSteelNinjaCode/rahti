use std::path::PathBuf;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use http_body_util::BodyExt;
use tower::ServiceExt;

use super::*;

static TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn test_state(policy: Observability) -> ObservabilityState {
    ObservabilityState::new(
        Observability {
            service_name: "test-service".into(),
            ..policy
        },
        PathBuf::from("a-public-directory-that-does-not-exist"),
    )
}

fn app(policy: Observability) -> Router {
    let state = test_state(policy);
    Router::new()
        .route(
            "/",
            get(|| async {
                let scoped = request_id().expect("the task-local request id");
                format!("{}:{}", scoped, metrics().active_requests)
            }),
        )
        .layer(layer(state))
}

#[tokio::test]
async fn a_valid_incoming_id_reaches_the_handler_and_response() {
    let _serial = TESTS.lock().await;
    reset_metrics();
    let response = app(Observability::default().enabled(true).request_logs(false))
        .oneshot(
            Request::get("/")
                .header(REQUEST_ID_HEADER, "edge-123")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.headers()[REQUEST_ID_HEADER], "edge-123");
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], b"edge-123:1");
    assert_eq!(metrics().requests, 1);
    assert_eq!(metrics().active_requests, 0);
}

#[tokio::test]
async fn invalid_or_untrusted_ids_are_replaced() {
    let _serial = TESTS.lock().await;
    for policy in [
        Observability::default().enabled(true).request_logs(false),
        Observability::default()
            .enabled(true)
            .request_logs(false)
            .accept_request_ids(false),
    ] {
        let response = app(policy)
            .oneshot(
                Request::get("/")
                    .header(REQUEST_ID_HEADER, "bad id")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let id = response.headers()[REQUEST_ID_HEADER].to_str().unwrap();
        assert_ne!(id, "bad id");
        assert!(valid_request_id(id), "{id}");
    }
}

#[tokio::test]
async fn metrics_classify_status_and_slow_responses_without_route_labels() {
    let _serial = TESTS.lock().await;
    reset_metrics();
    let state = test_state(
        Observability::default()
            .enabled(true)
            .request_logs(false)
            .slow_request(Duration::from_nanos(1)),
    );
    let app = Router::new()
        .route("/bad", get(|| async { StatusCode::UNPROCESSABLE_ENTITY }))
        .route(
            "/failed",
            get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        )
        .layer(layer(state));

    for path in ["/bad", "/failed"] {
        app.clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
    }
    let metrics = metrics();
    assert_eq!(metrics.requests, 2);
    assert_eq!(metrics.client_errors, 1);
    assert_eq!(metrics.server_errors, 1);
    assert_eq!(metrics.slow_requests, 2);
    assert!(metrics.duration_micros <= metrics.max_duration_micros.saturating_mul(2));
}

#[tokio::test]
async fn health_is_live_and_readiness_reports_failed_and_timed_out_checks() {
    let _serial = TESTS.lock().await;
    let policy = Observability::default()
        .enabled(true)
        .request_logs(false)
        .readiness_timeout(Duration::from_millis(5))
        .with_readiness("database", || async { Err::<(), _>("connection refused") })
        .with_readiness("queue", || async {
            tokio::time::sleep(Duration::from_millis(25)).await;
            Ok::<(), String>(())
        });
    let state = test_state(policy);
    let app = routes(state);

    let health = app
        .clone()
        .oneshot(Request::get(HEALTH_PATH).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(health.headers()["cache-control"], "no-store");

    let ready = app
        .oneshot(Request::get(READY_PATH).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = ready.into_body().collect().await.unwrap().to_bytes();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains(r#""database","status":"failed""#), "{body}");
    assert!(body.contains(r#""queue","status":"timeout""#), "{body}");
    assert!(!body.contains("connection refused"), "{body}");
}

#[test]
#[should_panic(expected = "duplicate readiness check")]
fn readiness_names_are_unique() {
    Observability::default()
        .with_readiness("database", || async { Ok::<(), String>(()) })
        .with_readiness("database", || async { Ok::<(), String>(()) });
}

#[test]
fn event_text_is_utf8_safe_when_truncated() {
    let text = "é".repeat(MAX_EVENT_TEXT);
    let truncated = limit(&text);
    assert!(truncated.ends_with('…'));
    assert!(truncated.is_char_boundary(truncated.len()));
}

#[test]
fn a_record_is_encoded_as_one_complete_line() {
    let record = serde_json::json!({
        "kind": "event",
        "message": "line one\nline two",
        "fields": { "attempt": 1 },
    });
    let mut line = Vec::new();
    encode_record(&record, &mut line);
    assert_eq!(line.last(), Some(&b'\n'));
    let body = &line[..line.len() - 1];
    assert!(!body.contains(&b'\n'), "{}", String::from_utf8_lossy(&line));
    let parsed: serde_json::Value = serde_json::from_slice(body).unwrap();
    assert_eq!(parsed, record);
}

/// A sink the writer thread and the test can both see.
#[derive(Clone, Default)]
struct Written(Arc<std::sync::Mutex<Vec<Vec<u8>>>>);

impl std::io::Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().push(bytes.to_vec());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_writer_keeps_records_whole_and_in_order_and_answers_a_flush() {
    let queue: &'static LogQueue = Box::leak(Box::new(LogQueue::new()));
    let written = Written::default();
    let sink = written.clone();
    let thread = std::thread::spawn(move || queue.write_to(sink));

    for line in ["{\"n\":1}\n", "{\"n\":2}\n", "{\"n\":3}\n"] {
        queue.push(line.as_bytes());
    }
    queue
        .flush()
        .recv_timeout(Duration::from_secs(5))
        .expect("the flush is answered once the records are out");

    let all: Vec<u8> = written.0.lock().unwrap().concat();
    assert_eq!(
        String::from_utf8(all).unwrap(),
        "{\"n\":1}\n{\"n\":2}\n{\"n\":3}\n"
    );
    // Every write ends on a record boundary, so a collector reading between
    // two writes never sees half a line.
    assert!(
        written
            .0
            .lock()
            .unwrap()
            .iter()
            .all(|write| write.ends_with(b"\n"))
    );

    // A record after the flush is written too, with no flush to ask for it,
    // and the thread ends once the queue is closed.
    queue.push(b"{\"n\":4}\n");
    queue.close();
    thread.join().unwrap();
    assert!(written.0.lock().unwrap().concat().ends_with(b"{\"n\":4}\n"));
}

/// Records that arrive together leave together: the writer is woken by the
/// first and writes the batch in one call.
#[test]
fn records_that_arrive_together_are_written_in_one_call() {
    let queue: &'static LogQueue = Box::leak(Box::new(LogQueue::new()));
    for n in 0..50 {
        queue.push(format!("{{\"n\":{n}}}\n").as_bytes());
    }
    let written = Written::default();
    let sink = written.clone();
    let thread = std::thread::spawn(move || queue.write_to(sink));
    queue
        .flush()
        .recv_timeout(Duration::from_secs(5))
        .expect("the flush is answered");
    queue.close();
    thread.join().unwrap();

    let writes = written.0.lock().unwrap();
    assert_eq!(writes.len(), 1, "{} writes", writes.len());
    assert_eq!(writes[0].iter().filter(|byte| **byte == b'\n').count(), 50);
}

/// The request record is written from a struct, so its keys are held to the
/// order and the names every other record's keys take.
#[test]
fn a_request_record_is_one_line_with_its_keys_in_order() {
    let mut line = Vec::new();
    encode_record(
        &RequestRecord {
            duration_ms: 1.5,
            kind: "request",
            level: "info",
            method: "GET",
            path: "/a \"quoted\" path",
            request_id: "edge-123",
            service: "test-service",
            slow: false,
            status: 200,
            timestamp_ms: 7,
        },
        &mut line,
    );
    let text = String::from_utf8(line).unwrap();
    assert!(text.ends_with('\n'));
    let keys = [
        "durationMs",
        "kind",
        "level",
        "method",
        "path",
        "requestId",
        "service",
        "slow",
        "status",
        "timestampMs",
    ];
    let places: Vec<usize> = keys
        .iter()
        .map(|key| text.find(&format!("\"{key}\":")).expect(key))
        .collect();
    assert!(places.is_sorted(), "{text}");
    let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed["path"], "/a \"quoted\" path");
    assert_eq!(parsed["status"], 200);
    assert_eq!(parsed["durationMs"], 1.5);
}

#[test]
fn a_generated_request_id_is_32_lowercase_hex_characters() {
    let id = generated_request_id();
    assert_eq!(id.as_str().len(), 32);
    assert!(
        id.as_str()
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{id}"
    );
    assert_ne!(id, generated_request_id());
}

/// Random bytes are asked of the operating system a pool at a time, and no
/// part of a pool is handed out twice, across the refill included.
#[test]
fn request_ids_stay_distinct_across_a_refill_of_the_random_pool() {
    let ids: std::collections::HashSet<String> = (0..RANDOM_POOL / 16 * 3 + 5)
        .map(|_| generated_request_id().as_str().to_string())
        .collect();
    assert_eq!(ids.len(), RANDOM_POOL / 16 * 3 + 5);
}

/// A redirect is a 3xx that names where to go. `304 Not Modified` answers a
/// revalidated file and sends the browser nowhere.
#[test]
fn only_a_response_with_a_location_is_a_redirect() {
    let response = |status: StatusCode, location: Option<&str>| {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = status;
        if let Some(location) = location {
            response.headers_mut().insert(
                axum::http::header::LOCATION,
                HeaderValue::from_str(location).unwrap(),
            );
        }
        response
    };
    assert_eq!(
        redirect_target(&response(StatusCode::SEE_OTHER, Some("/signin"))),
        Some("/signin")
    );
    assert_eq!(
        redirect_target(&response(StatusCode::NOT_MODIFIED, None)),
        None
    );
    assert_eq!(redirect_target(&response(StatusCode::OK, Some("/x"))), None);
}

#[tokio::test]
async fn navigation_plans_and_request_ids_are_scoped_to_their_own_requests() {
    let _serial = TESTS.lock().await;
    const PLAN: &str = "0123456789abcdef0123456789abcdef";
    for enabled in [true, false] {
        let state = test_state(
            Observability::default()
                .enabled(enabled)
                .request_logs(false),
        );
        let router = Router::new()
            .route(
                "/",
                get(|| async {
                    tokio::task::yield_now().await;
                    let nav = crate::ssr::is_navigation();
                    format!(
                        "{nav}:{}:{}",
                        crate::ssr::negotiated(Some(PLAN)),
                        request_id().is_some()
                    )
                }),
            )
            .layer(layer(state));
        for (nav, expected) in [("true", true), ("false", false)] {
            let response = router
                .clone()
                .oneshot(
                    Request::get("/")
                        .header("x-pp-navigation", nav)
                        .header("x-pp-plans", PLAN)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.headers().contains_key(REQUEST_ID_HEADER), enabled);
            let body = response.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(body, format!("{expected}:{expected}:{enabled}"));
            assert!(!crate::ssr::is_navigation());
            assert!(request_id().is_none());
        }
    }
}
