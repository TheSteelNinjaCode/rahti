//! Response compression: Brotli or gzip, chosen from `Accept-Encoding`.
//!
//! The generated router applies [`layer`] once, outside every route, public
//! file and framework endpoint, so a page, an rpc answer, the client registry
//! and the runtime bundle all travel compressed. A request that names no
//! encoding it accepts is answered as before, which is what an in-process
//! caller — a router test, the static exporter — sends.
//!
//! What is left alone:
//!
//! - a body under 32 bytes, where the framing costs more than it saves;
//! - `text/event-stream`, because a streamed rpc and the development reload
//!   stream deliver each chunk as it is written, and a compressor holds
//!   chunks back until it has a block to emit;
//! - media that is already compressed — images other than SVG, audio, video,
//!   WOFF fonts and archives;
//! - a response that already carries `Content-Encoding` or `Content-Range`.
//!
//! Every compressed response carries `Vary: Accept-Encoding`.

use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::compression::{CompressionLayer, CompressionLevel};

#[cfg(test)]
#[path = "tests/compression.rs"]
mod tests;

/// Content types whose bytes are compressed already.
const COMPRESSED_MEDIA: [&str; 5] = [
    "audio/",
    "video/",
    "font/woff",
    "application/zip",
    "application/gzip",
];

/// Level 4 for both encodings, because every response is compressed as it is
/// served. Level 4 is the last Brotli level before the hash-chain search,
/// whose larger tables are set up again for each response: at level 5 a 13 KB
/// page is 6% smaller but serves about six times fewer requests per second,
/// and the 230 KB runtime bundle is 7% smaller at about two thirds the
/// throughput. Gzip output barely shrinks past level 4.
const QUALITY: CompressionLevel = CompressionLevel::Precise(4);

/// The generated router's compression layer.
pub fn layer() -> CompressionLayer<impl Predicate + Send + Sync + 'static> {
    let [audio, video, woff, zip, gzip] = COMPRESSED_MEDIA.map(NotForContentType::const_new);
    CompressionLayer::new().quality(QUALITY).compress_when(
        DefaultPredicate::new()
            .and(audio)
            .and(video)
            .and(woff)
            .and(zip)
            .and(gzip),
    )
}
