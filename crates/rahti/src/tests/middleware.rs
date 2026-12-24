use axum::response::IntoResponse;

use super::*;

fn address(answer: &Answer) -> *const () {
    let future: &(dyn Future<Output = Result<Response, Infallible>> + Send) = &**answer;
    std::ptr::from_ref(future).cast()
}

#[tokio::test]
async fn an_answer_passed_on_is_the_answer_it_was() {
    let answer: Answer = Box::pin(async { Ok("inner".into_response()) });
    let made = address(&answer);
    let passed = passed(answer);
    assert_eq!(address(&passed), made);
    let response = passed.await.unwrap();
    let body = axum::body::to_bytes(response.into_body(), 64)
        .await
        .unwrap();
    assert_eq!(&body[..], b"inner");
}

#[tokio::test]
async fn another_future_passed_on_is_boxed() {
    let response = passed(async { Ok("plain".into_response()) }).await.unwrap();
    let body = axum::body::to_bytes(response.into_body(), 64)
        .await
        .unwrap();
    assert_eq!(&body[..], b"plain");
}
