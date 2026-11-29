use std::path::PathBuf;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::middleware::from_fn_with_state;
use axum::routing::get;
use http_body_util::BodyExt;
use tower::ServiceExt;

use super::*;

static TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn test_state(policy: Observability) -> ObservabilityState {
    ObservabilityState {
        policy: Observability {
            service_name: "test-service".into(),
            ..policy
        },
        public_dir: PathBuf::from("a-public-directory-that-does-not-exist"),
    }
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
        .layer(from_fn_with_state(state, middleware))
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
        .layer(from_fn_with_state(state, middleware));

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
    let line = encode_record(&record);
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
    let (sender, receiver) = mpsc::sync_channel(16);
    let written = Written::default();
    let sink = written.clone();
    let thread = std::thread::spawn(move || write_lines(receiver, sink));

    for line in ["{\"n\":1}\n", "{\"n\":2}\n", "{\"n\":3}\n"] {
        sender.send(Line::Record(line.as_bytes().to_vec())).unwrap();
    }
    let (done, finished) = mpsc::channel();
    sender.send(Line::Flush(done)).unwrap();
    finished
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

    // A record after the flush is written too, and the thread ends with the
    // channel.
    sender.send(Line::Record(b"{\"n\":4}\n".to_vec())).unwrap();
    drop(sender);
    thread.join().unwrap();
    assert!(written.0.lock().unwrap().concat().ends_with(b"{\"n\":4}\n"));
}

#[test]
fn a_generated_request_id_is_32_lowercase_hex_characters() {
    let id = generated_request_id();
    assert_eq!(id.len(), 32);
    assert!(
        id.bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{id}"
    );
    assert_ne!(id, generated_request_id());
}
