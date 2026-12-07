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
    assert_eq!(window_bits(13_286), 15);
    assert_eq!(window_bits(16_384), 16);
    assert_eq!(window_bits(230_591), 19);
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
            u32::from(QUALITY),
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
    let (bytes, words) = (BYTES.with_borrow(Vec::len), WORDS.with_borrow(Vec::len));
    assert!((1..=KEPT_CELLS).contains(&bytes), "{bytes} byte cells");
    assert!((1..=KEPT_CELLS).contains(&words), "{words} word cells");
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
