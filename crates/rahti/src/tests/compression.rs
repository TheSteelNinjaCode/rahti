use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use axum::response::IntoResponse;
use axum::routing::get;
use tower::ServiceExt;

use super::*;

fn app() -> Router {
    let page = "<p>compressible markup</p>".repeat(200);
    Router::new()
        .route(
            "/page",
            get({
                let page = page.clone();
                move || async move { crate::Html::from_raw(page) }
            }),
        )
        .route("/tiny", get(|| async { "ok" }))
        .route(
            "/stream",
            get({
                let page = page.clone();
                move || async move { ([(header::CONTENT_TYPE, "text/event-stream")], page) }
            }),
        )
        .route(
            "/video",
            get(move || async move { ([(header::CONTENT_TYPE, "video/mp4")], page).into_response() }),
        )
        .layer(layer())
}

async fn encoding(path: &str, accept: Option<&str>) -> (Option<String>, usize) {
    let mut request = Request::builder().uri(path);
    if let Some(accept) = accept {
        request = request.header(header::ACCEPT_ENCODING, accept);
    }
    let response = app()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let encoding = response
        .headers()
        .get(header::CONTENT_ENCODING)
        .map(|value| value.to_str().unwrap().to_string());
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (encoding, body.len())
}

#[tokio::test]
async fn a_page_is_compressed_with_the_encoding_the_browser_accepts() {
    let (plain, plain_len) = encoding("/page", None).await;
    let (brotli, brotli_len) = encoding("/page", Some("gzip, deflate, br")).await;
    let (gzip, gzip_len) = encoding("/page", Some("gzip")).await;

    assert_eq!(plain, None);
    assert_eq!(brotli.as_deref(), Some("br"));
    assert_eq!(gzip.as_deref(), Some("gzip"));
    assert!(brotli_len < plain_len / 10, "{brotli_len} of {plain_len}");
    assert!(gzip_len < plain_len / 10, "{gzip_len} of {plain_len}");
}

#[tokio::test]
async fn streams_small_bodies_and_compressed_media_are_left_alone() {
    for path in ["/tiny", "/stream", "/video"] {
        let (encoding, _) = encoding(path, Some("gzip, br")).await;
        assert_eq!(encoding, None, "{path}");
    }
}

fn accepts(value: &str) -> Option<Encoding> {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_str(value).unwrap());
    Encoding::accepted(&headers)
}

/// The highest weight wins, Brotli wins a tie, and a request that prefers
/// its answer as it is gets it that way.
#[test]
fn the_preferred_encoding_follows_the_weights() {
    assert_eq!(accepts("gzip, deflate, br"), Some(Encoding::Brotli));
    assert_eq!(accepts("gzip"), Some(Encoding::Gzip));
    assert_eq!(accepts("x-gzip"), Some(Encoding::Gzip));
    assert_eq!(accepts("BR;q=0.5, gzip;q=0.9"), Some(Encoding::Gzip));
    assert_eq!(accepts("br;q=0, gzip"), Some(Encoding::Gzip));
    assert_eq!(accepts("br;q=0, gzip;q=0"), None);
    assert_eq!(accepts("identity"), None);
    assert_eq!(accepts("identity, gzip;q=0.5"), None);
    assert_eq!(accepts("identity;q=0.5, gzip;q=0.5"), Some(Encoding::Gzip));
    assert_eq!(accepts("deflate, zstd"), None);
    assert_eq!(accepts("br;q=nonsense, gzip"), Some(Encoding::Gzip));
    assert_eq!(Encoding::accepted(&HeaderMap::new()), None);
}

/// The window is the smallest that holds the whole body, within the range
/// the format allows for it.
#[test]
fn the_window_is_fitted_to_the_body() {
    assert_eq!(window_bits(0), 14);
    assert_eq!(window_bits(13_286), 14);
    assert_eq!(window_bits(16_368), 14);
    assert_eq!(window_bits(16_369), 15);
    assert_eq!(window_bits(20_526), 15);
    assert_eq!(window_bits(32_752), 15);
    assert_eq!(window_bits(32_753), 16);
    assert_eq!(window_bits(230_591), 18);
    assert_eq!(window_bits(usize::MAX), 22);
    for len in [1_usize, 4_000, 16_368, 16_369, 100_000, 1 << 20] {
        let bits = window_bits(len);
        assert!(
            bits == 22 || (1_usize << bits) - 16 >= len,
            "{len} in {bits}"
        );
    }
}

/// Memory the encoder is handed a second time changes nothing it writes:
/// the bytes are those of an encoder that asked the system for everything,
/// for one body after another and for bodies of different sizes in between.
#[test]
fn kept_encoder_memory_writes_the_same_bytes() {
    use std::io::Write;

    let fresh = |body: &[u8]| {
        let mut encoder = brotli::CompressorWriter::new(
            Vec::new(),
            ENCODER_BUFFER,
            u32::from(BROTLI_QUALITY),
            window_bits(body.len()),
        );
        encoder.write_all(body).unwrap();
        encoder.flush().unwrap();
        encoder.into_inner()
    };
    // Every row differs, so each body leaves its own positions in the hash
    // table the next one is handed uncleared.
    let bodies: Vec<String> = [300, 7, 300, 4_000, 1, 300, 2_000, 300]
        .into_iter()
        .enumerate()
        .map(|(at, rows)| {
            (0..rows)
                .map(|row| {
                    let mixed = (row * 2_654_435_761_usize + at * 40_503) % 99_991;
                    format!("<li class=\"row\">row {at}.{row} {mixed:x} &lt;&amp;&gt;</li>")
                })
                .collect()
        })
        .collect();
    for body in &bodies {
        let kept = Encoding::Brotli.compress(body.as_bytes(), false).unwrap();
        assert_eq!(kept, fresh(body.as_bytes()), "{} bytes", body.len());
    }
    // The thread now holds what those encoders gave back, within its bounds.
    let (bytes, words) = kept_here();
    assert!((1..=KEPT_CELLS).contains(&bytes), "{bytes} byte cells");
    assert!((1..=KEPT_CELLS).contains(&words), "{words} word cells");
    SHELF.with(|shelf| {
        let kept = shelf.kept();
        assert_eq!(kept.commands.len(), 1);
        assert!(std::mem::size_of_val(kept.commands[0].slice()) <= LARGEST_KEPT_COMMAND_CELL);
    });
}

/// How many cells of bytes and of words this thread keeps.
fn kept_here() -> (usize, usize) {
    SHELF.with(|shelf| {
        let kept = shelf.kept();
        (kept.bytes.len(), kept.words.len())
    })
}

/// A thread's kept memory outlives its last use by `IDLE_SWEEPS` sweeps,
/// then is given back, and the next page is compressed to the same bytes.
#[test]
fn kept_encoder_memory_is_given_back_once_idle() {
    let page = "<li class=\"row\">a row &lt;&amp;&gt;</li>".repeat(300);
    let first = Encoding::Brotli.compress(page.as_bytes(), false).unwrap();
    let used = SHELF.with(|shelf| shelf.last_used.load(Ordering::Relaxed));
    assert_ne!(kept_here(), (0, 0));
    assert!(SHELF.with(|shelf| !shelf.kept().commands.is_empty()));

    SHELF.with(|shelf| shelf.release_if_idle(used + IDLE_SWEEPS - 1));
    assert_ne!(kept_here(), (0, 0), "released before it was idle");

    SHELF.with(|shelf| shelf.release_if_idle(used + IDLE_SWEEPS));
    assert_eq!(kept_here(), (0, 0), "kept after it was idle");
    assert!(SHELF.with(|shelf| shelf.kept().commands.is_empty()));

    assert_eq!(
        Encoding::Brotli.compress(page.as_bytes(), false).unwrap(),
        first
    );
    assert_ne!(kept_here(), (0, 0));
}

/// A shelf in use is passed over rather than waited for.
#[test]
fn a_shelf_in_use_is_not_emptied() {
    let page = "<p>kept while in use</p>".repeat(1_000);
    Encoding::Brotli.compress(page.as_bytes(), false).unwrap();
    SHELF.with(|shelf| {
        let held = shelf.kept();
        shelf.release_if_idle(u64::MAX);
        assert!(!held.bytes.is_empty() || !held.words.is_empty());
    });
}

/// Both encoders give back what they were given.
#[test]
fn a_whole_body_decodes_to_itself() {
    use std::io::Read;

    let body = "<li class=\"row\">row &lt;&amp;&gt;</li>".repeat(300);
    for kept in [false, true] {
        let brotli = Encoding::Brotli.compress(body.as_bytes(), kept).unwrap();
        let mut decoded = Vec::new();
        brotli::Decompressor::new(&brotli[..], 4096)
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, body.as_bytes());
        assert!(brotli.len() < body.len() / 10);

        let gzip = Encoding::Gzip.compress(body.as_bytes(), kept).unwrap();
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(&gzip[..])
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, body.as_bytes());
    }
}

/// A compressed page says how long it is and that the answer depends on the
/// request's `Accept-Encoding`, once.
#[tokio::test]
async fn a_compressed_page_carries_its_length_and_one_vary() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/page")
                .header(header::ACCEPT_ENCODING, "br")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let varies: Vec<_> = response.headers().get_all(header::VARY).iter().collect();
    assert_eq!(varies, ["accept-encoding"]);
    assert!(!response.headers().contains_key(header::ACCEPT_RANGES));
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let mut decoded = Vec::new();
    std::io::Read::read_to_end(
        &mut brotli::Decompressor::new(&body[..], 4096),
        &mut decoded,
    )
    .unwrap();
    assert_eq!(decoded, "<p>compressible markup</p>".repeat(200).as_bytes());
}

/// The answer to a `HEAD` carries a file's length and no body: there is
/// nothing to compress, and the length it reports stays the file's.
#[tokio::test]
async fn a_head_request_is_not_compressed() {
    let app = Router::new()
        .route(
            "/file.js",
            get(|| async {
                let mut response = Body::empty().into_response();
                response
                    .headers_mut()
                    .insert(header::CONTENT_LENGTH, HeaderValue::from_static("5000"));
                response
            }),
        )
        .layer(layer());
    let response = app
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri("/file.js")
                .header(header::ACCEPT_ENCODING, "br")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
}

fn name(version: &str) -> Kept {
    Kept {
        path: "/js/app.js".to_string(),
        version: version.to_string(),
        len: 4096,
        encoding: Encoding::Brotli,
    }
}

/// A file is compressed by whoever claims it first, answered from the copy
/// once that is settled, and replaced when the file changes.
#[test]
fn a_kept_copy_is_claimed_once_and_replaced_by_a_newer_version() {
    let copies = Copies::default();
    let first = name("\"v1\"");

    assert!(copies.get(&first).is_none());
    assert!(copies.claim(&first));
    // Claimed and not yet compressed: nobody else starts, and nothing is
    // served from it.
    assert!(!copies.claim(&first));
    assert!(copies.get(&first).is_none());

    copies.settle(first.clone(), Some(Bytes::from_static(b"compressed v1")));
    assert_eq!(copies.get(&first).unwrap(), "compressed v1");

    let second = name("\"v2\"");
    assert!(copies.claim(&second));
    copies.settle(second.clone(), Some(Bytes::from_static(b"v2")));
    assert_eq!(copies.get(&second).unwrap(), "v2");
    assert!(copies.get(&first).is_none(), "the older version is dropped");
    let held = copies.held.read().unwrap();
    assert_eq!(held.bytes, 2);
    assert_eq!(held.copies.len(), 1);
}

/// A claim whose compression failed is given up, so the file can be tried
/// again.
#[test]
fn a_failed_copy_gives_its_claim_up() {
    let copies = Copies::default();
    let file = name("\"v1\"");
    assert!(copies.claim(&file));
    copies.settle(file.clone(), None);
    assert!(copies.claim(&file));
}

/// A body of unknown length is compressed as it streams, and the encoder may
/// ask the body for a frame after it has ended. A `stream::unfold` panics if
/// it is polled again then ("Unfold must not be polled after it returned
/// `Poll::Ready(None)`"), which took the worker down and cut the download.
#[tokio::test]
async fn a_streamed_body_that_ended_is_not_polled_again() {
    use futures_util::StreamExt;
    let app = Router::new()
        .route(
            "/export",
            get(|| async {
                let rows = futures_util::stream::unfold(0u32, |row| async move {
                    (row < 500).then(|| {
                        let line = format!("{row},compressible,csv,row\n");
                        (Ok::<_, std::io::Error>(line), row + 1)
                    })
                });
                let head = futures_util::stream::once(async {
                    Ok::<_, std::io::Error>("id,a,b,c\n".to_string())
                });
                (
                    [(header::CONTENT_TYPE, "text/csv")],
                    Body::from_stream(head.chain(rows)),
                )
            }),
        )
        .layer(layer());
    for accept in ["gzip", "br"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/export")
                    .header(header::ACCEPT_ENCODING, accept)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.headers()[header::CONTENT_ENCODING], accept);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
        assert!(body.is_ok_and(|bytes| !bytes.is_empty()), "{accept}");
    }
}

/// A page the page cache answered is kept under its URL and the cache key
/// it was answered from, so a revalidated page replaces its older copy; a
/// page rendered afresh, and anything in development, is not kept.
#[test]
fn a_cached_page_is_named_by_its_cache_key() {
    let uri: Uri = "/status?x=1".parse().unwrap();
    let page = |version: &str| {
        let mut response = crate::Html::from_raw("<p>page</p>".to_string()).into_response();
        response.extensions_mut().insert(KeptPage {
            page: "example.test/status?x=1".into(),
            version: version.into(),
        });
        response
    };
    let named = kept_name(&page("page:a"), Some(&uri), 11, Encoding::Brotli).unwrap();
    assert_eq!(named.path, "example.test/status?x=1");
    assert_eq!(named.version, "page:a");
    let revalidated = kept_name(&page("page:b"), Some(&uri), 11, Encoding::Brotli).unwrap();
    assert_eq!(revalidated.path, named.path);
    assert_ne!(revalidated.version, named.version);

    let copies = Copies::default();
    assert!(copies.claim(&named));
    copies.settle(named.clone(), Some(Bytes::from_static(b"a")));
    assert!(copies.claim(&revalidated));
    copies.settle(revalidated.clone(), Some(Bytes::from_static(b"b")));
    assert!(copies.get(&named).is_none(), "the older version is dropped");

    let rendered = crate::Html::from_raw("<p>page</p>".to_string()).into_response();
    assert!(kept_name(&rendered, Some(&uri), 11, Encoding::Brotli).is_none());
    assert!(kept_name(&page("page:a"), None, 11, Encoding::Brotli).is_none());
}
