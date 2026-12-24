use http_body_util::BodyExt;
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::ReceiverStream;

use super::*;

/// A body of `size` bytes a piece, and a flag that its producer has ended.
fn poured(size: usize) -> (Body, tokio::task::JoinHandle<()>) {
    let (tx, rx) = mpsc::channel::<Bytes>(2);
    let producer =
        tokio::spawn(async move { while tx.send(vec![b'x'; size].into()).await.is_ok() {} });
    let pieces = ReceiverStream::new(rx).map(Ok::<_, std::io::Error>);
    (watched(Body::from_stream(pieces)), producer)
}

/// The producer of a stream nobody reads ends, while the connection is still
/// open. The browser that comes back is not told that it has everything.
#[tokio::test(start_paused = true)]
async fn a_stream_nobody_reads_is_let_go() {
    let (mut body, producer) = poured(1024);
    assert!(body.frame().await.unwrap().is_ok());

    tokio::time::sleep(PATIENCE - Duration::from_secs(1)).await;
    assert!(!producer.is_finished());
    tokio::time::sleep(PATIENCE / 4).await;
    assert!(producer.is_finished());

    assert!(body.frame().await.unwrap().is_err());
}

/// A browser that takes a piece now and then is reading.
#[tokio::test(start_paused = true)]
async fn a_slow_reader_keeps_its_stream() {
    let (mut body, producer) = poured(1024);
    for _ in 0..20 {
        assert!(body.frame().await.unwrap().is_ok());
        tokio::time::sleep(PATIENCE - Duration::from_secs(1)).await;
    }
    assert!(!producer.is_finished());
}

/// A large piece is given the time a poor connection needs for it.
#[tokio::test(start_paused = true)]
async fn a_large_piece_is_given_more_time() {
    let (mut body, producer) = poured(60 * SLOWEST_READER);
    assert!(body.frame().await.unwrap().is_ok());
    tokio::time::sleep(PATIENCE + Duration::from_secs(55)).await;
    assert!(!producer.is_finished());
    tokio::time::sleep(PATIENCE / 4).await;
    assert!(producer.is_finished());
}

/// A stream with nothing to say is waited for, however long that takes.
#[tokio::test(start_paused = true)]
async fn a_quiet_stream_is_not_a_stalled_one() {
    let (tx, rx) = mpsc::channel::<Bytes>(1);
    let mut body = watched(Body::from_stream(
        ReceiverStream::new(rx).map(Ok::<_, std::io::Error>),
    ));
    let late = tokio::spawn(async move {
        tokio::time::sleep(PATIENCE * 10).await;
        tx.send("late".into()).await.is_ok()
    });
    let piece = body.frame().await.unwrap().unwrap();
    assert_eq!(piece.into_data().unwrap(), "late");
    assert!(late.await.unwrap());
    // And its end is an end.
    assert!(body.frame().await.is_none());
}
