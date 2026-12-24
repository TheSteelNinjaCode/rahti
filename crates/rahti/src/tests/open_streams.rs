use super::*;

fn stream(browser: &str) -> Response {
    let caller = Caller {
        browser: browser.to_string(),
        page: "/watch".to_string(),
    };
    let waiting = tokio_stream::pending::<Result<axum::body::Bytes, std::io::Error>>();
    let response = Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .body(Body::from_stream(waiting))
        .unwrap();
    counted(caller, response)
}

#[tokio::test]
async fn a_stream_counts_until_it_is_dropped() {
    let held = |browser: &str| open().get(browser).map_or(0, Vec::len);
    let first = stream("one browser");
    let second = stream("one browser");
    let other = stream("another browser");
    assert_eq!(held("one browser"), 2);
    assert_eq!(held("another browser"), 1);
    drop(first);
    assert_eq!(held("one browser"), 1);
    drop((second, other));
    assert_eq!(held("one browser"), 0);
    assert!(!open().contains_key("one browser"));
}

#[tokio::test]
async fn an_answer_that_is_not_a_stream_is_not_counted() {
    let caller = Caller {
        browser: "a plain browser".to_string(),
        page: "/".to_string(),
    };
    let _answer = counted(caller, Response::new(Body::from("7")));
    assert!(!open().contains_key("a plain browser"));
}

/// A script or a load test is not a browser, and has no six connections.
#[test]
fn a_tool_that_calls_is_not_counted() {
    let request = Request::builder()
        .header(crate::rate_limit::RPC_HEADER, "watch")
        .header(header::USER_AGENT, "a script")
        .body(Body::empty())
        .unwrap();
    assert!(caller(&request).is_none());
}
