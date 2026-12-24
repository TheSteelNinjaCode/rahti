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
//!
//! # Three ways a body is compressed
//!
//! A body that is whole in memory and no larger than [`WHOLE_BODY`] — a
//! rendered page, an rpc answer — is compressed in one call, with the
//! encoder's window fitted to it. That is the same output as compressing it
//! as a stream, for about a third less work: an encoder sized for a stream of
//! unknown length prepares four megabytes of window for a 13 KB page.
//!
//! A public file is compressed once. Its response names the version of the
//! file it carries — `Last-Modified` or `ETag` — so the compressed bytes are
//! kept under that name and every later request for the file is answered
//! from memory. The first request is answered as a page is, at
//! [`BROTLI_QUALITY`] or gzip's [`QUALITY`], while the file is compressed again in the background at the
//! highest quality; requests after that get the smaller copy. Development
//! mode keeps nothing, because there the files change under the server.
//!
//! Everything else — a body of unknown length, or one too large to hold —
//! is compressed as it streams. The streaming encoder is set up for that
//! response alone: it carries several kilobytes of state, which a response
//! that is compressed whole, or not at all, never pays for.

use std::collections::HashMap;
use std::convert::Infallible;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, Weak};
use std::time::Duration;

use axum::body::{Body, Bytes, HttpBody, to_bytes};
use axum::extract::Request;
use axum::http::header::{
    ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    ETAG, LAST_MODIFIED, VARY,
};
use axum::http::response::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use brotli::enc::{Allocator, BrotliAlloc, SliceWrapper, SliceWrapperMut, StandardAlloc};
use percent_encoding::percent_decode_str;
use tower::Service;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::compression::{CompressionLayer, CompressionLevel};

use crate::middleware::{Answer, Around, AroundLayer, passed};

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

/// The Brotli level of a body compressed whole as it is served. Level 3
/// uses half the hash table of level 4, 262 KB against 524 KB, which every
/// thread compressing holds whatever the page's size: with 24 threads
/// compressing an 11 KB page, peak memory was 32.9 MB at level 3 and 40.9 MB
/// at level 4. Level 3 also spends about a sixth less processor time on a
/// page, which comes out 9% larger (851 bytes against 781). Level 2 shares
/// level 3's table and writes 895 bytes. From level 5 a hash chain is set up
/// again for each response, about six times slower for a page 6% smaller.
const BROTLI_QUALITY: u8 = 3;

/// The gzip level of a body compressed whole as it is served, and the level
/// of both encodings for a body compressed as it streams. Gzip output barely
/// shrinks past level 4, and level 3 is zlib's faster search, without lazy
/// matching.
const QUALITY: u8 = 4;

/// The quality a public file is compressed at in the background, once.
const KEPT_BROTLI_QUALITY: u8 = 11;
const KEPT_GZIP_LEVEL: u8 = 9;

/// The Brotli encoder's own working buffer.
const ENCODER_BUFFER: usize = 4096;

/// The smallest piece of encoder memory worth keeping, and the largest, in
/// bytes. See [`Scratch`].
const SMALLEST_KEPT_CELL: usize = 16 * 1024;
const LARGEST_KEPT_CELL: usize = 1024 * 1024;
const LARGEST_KEPT_COMMAND_CELL: usize = 256 * 1024;

/// How many pieces of each kind one thread keeps.
const KEPT_CELLS: usize = 4;

/// The smallest body worth compressing.
const SMALLEST: u64 = 32;

/// The largest body compressed in one call, on the thread that serves it.
const WHOLE_BODY: u64 = 256 * 1024;

/// The largest public file whose compressed copy is kept.
const KEPT_FILE: u64 = 1024 * 1024;

/// How much compressed data is kept, across every file and encoding.
const KEPT_BYTES: usize = 64 * 1024 * 1024;

/// How many files have a compressed copy kept.
const KEPT_FILES: usize = 4096;

/// The generated router's compression layer.
///
/// One step: it compresses a body that is in memory, answers for a public
/// file it has kept, and hands a body it cannot hold to [`streamed`].
pub fn layer() -> AroundLayer<Whole> {
    AroundLayer(Whole)
}

/// `response` with its body compressed as it streams, when it is one the
/// streaming encoder takes.
///
/// The encoder is a service around a route, so the response is handed to it
/// as the answer of one: a request that accepts only `encoding` goes in, and
/// what comes out is the response with its body wrapped.
///
/// The encoder asks the body for one more frame after its data has ended,
/// to pass on any trailers, and a body built from a stream passes that on to
/// the stream: a `stream::unfold` panics there. So the body's frames are
/// handed over fused, answering `None` once they have ended.
async fn streamed(response: Response, encoding: Encoding) -> Response {
    let response = response.map(|body| {
        Body::new(http_body_util::StreamBody::new(
            futures_util::StreamExt::fuse(http_body_util::BodyStream::new(body)),
        ))
    });
    let [audio, video, woff, zip, gzip] = COMPRESSED_MEDIA.map(NotForContentType::const_new);
    let layer = CompressionLayer::new()
        .quality(CompressionLevel::Precise(i32::from(QUALITY)))
        .compress_when(
            DefaultPredicate::new()
                .and(audio)
                .and(video)
                .and(woff)
                .and(zip)
                .and(gzip),
        );
    let mut answer = Some(response);
    let route = tower::service_fn(move |_: axum::http::Request<()>| {
        let answer = answer.take();
        async move { Ok::<_, Infallible>(answer.unwrap_or_default()) }
    });
    let mut request = axum::http::Request::new(());
    request
        .headers_mut()
        .insert(ACCEPT_ENCODING, encoding.header());
    match tower::ServiceExt::oneshot(tower::Layer::layer(&layer, route), request).await {
        Ok(response) => response.map(Body::new),
        Err(never) => match never {},
    }
}

/// The step that compresses a response. See the module documentation.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Whole;

impl Around for Whole {
    fn around<S>(&self, request: Request, inner: &mut S) -> Answer
    where
        S: Service<Request, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        S::Future: Send + 'static,
    {
        let Some(encoding) = Encoding::accepted(request.headers()) else {
            return passed(inner.call(request));
        };
        let get = request.method() == Method::GET;
        // A kept copy answers a `GET` for a file as it is now. A URI is a
        // counted reference, so nothing is copied to remember it.
        let file = (get && !crate::dev::enabled()).then(|| request.uri().clone());
        let response = inner.call(request);
        Box::pin(async move { Ok(compress(response.await?, encoding, get, file).await) })
    }
}

/// An encoding this layer writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Encoding {
    Gzip,
    Brotli,
}

impl Encoding {
    /// The encoding a request prefers, of the two written here.
    ///
    /// The highest `q` wins and Brotli wins a tie, which is the choice the
    /// streaming layer makes. `None` when the request accepts neither, or
    /// prefers its answer as it is.
    fn accepted(headers: &HeaderMap) -> Option<Self> {
        // `(q, encoding)`, where `None` is `identity`: an encoding ranks
        // above `identity` at the same `q`, and Brotli above gzip.
        let mut best: Option<(u16, Option<Encoding>)> = None;
        for value in headers.get_all(ACCEPT_ENCODING) {
            let Ok(value) = value.to_str() else {
                continue;
            };
            for offer in value.split(',') {
                let mut parts = offer.split(';');
                let name = parts.next().unwrap_or_default().trim();
                let encoding = if name.eq_ignore_ascii_case("br") {
                    Some(Encoding::Brotli)
                } else if name.eq_ignore_ascii_case("gzip") || name.eq_ignore_ascii_case("x-gzip") {
                    Some(Encoding::Gzip)
                } else if name.eq_ignore_ascii_case("identity") {
                    None
                } else {
                    continue;
                };
                let Some(q) = quality(parts.next()) else {
                    continue;
                };
                if q > 0 && best.is_none_or(|held| (q, encoding) > held) {
                    best = Some((q, encoding));
                }
            }
        }
        best.and_then(|(_, encoding)| encoding)
    }

    fn header(self) -> HeaderValue {
        HeaderValue::from_static(match self {
            Encoding::Gzip => "gzip",
            Encoding::Brotli => "br",
        })
    }

    /// `input`, compressed. `None` when the encoder refuses it.
    fn compress(self, input: &[u8], kept: bool) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(input.len() / 4 + 64);
        match self {
            Encoding::Brotli => {
                let quality = u32::from(if kept {
                    KEPT_BROTLI_QUALITY
                } else {
                    BROTLI_QUALITY
                });
                // The encoder's writer rather than its one-call entry point,
                // which measured half again slower on a 13 KB page and fell
                // further behind with every thread compressing beside it.
                let window = window_bits(input.len());
                if kept {
                    // Once per file, on a blocking thread, with tables far
                    // larger than a page's: nothing here is worth keeping.
                    let mut encoder =
                        brotli::CompressorWriter::new(out, ENCODER_BUFFER, quality, window);
                    encoder.write_all(input).ok()?;
                    encoder.flush().ok()?;
                    out = encoder.into_inner();
                } else {
                    let buffer =
                        <Scratch as Allocator<u8>>::alloc_cell(&mut Scratch, ENCODER_BUFFER);
                    let mut encoder = brotli::enc::writer::CompressorWriterCustomAlloc::new(
                        out, buffer, Scratch, quality, window,
                    );
                    encoder.write_all(input).ok()?;
                    encoder.flush().ok()?;
                    out = encoder.into_inner();
                }
            }
            Encoding::Gzip => {
                let level = u32::from(if kept { KEPT_GZIP_LEVEL } else { QUALITY });
                let mut encoder =
                    flate2::write::GzEncoder::new(out, flate2::Compression::new(level));
                encoder.write_all(input).ok()?;
                out = encoder.finish().ok()?;
            }
        }
        Some(out)
    }
}

/// The Brotli encoder's working memory for a response compressed as it is
/// served, kept by the thread that used it.
///
/// One 11 KB page at [`BROTLI_QUALITY`] takes about 430 KB of it — a 262 KB
/// hash table whatever the page's size, and buffers that grow with it. Asked of the system allocator
/// for every response, that is memory mapped, cleared and unmapped each
/// time, which threads do one at a time: 24 threads compressed 93,000 pages
/// a second that way and 350,000 with the memory kept. A kept piece is
/// cleared before it is used again, so the output is the same; the encoder
/// reads its hash table as it finds it, and one left uncleared sends it out
/// of bounds.
///
/// A thread keeps at most [`KEPT_CELLS`] pieces of bytes, as many of
/// words, and one command buffer. The newest replaces the oldest, so
/// what is kept follows the sizes being served.
///
/// What a thread keeps is given back once it has compressed nothing for
/// [`IDLE_SWEEPS`] sweeps: see [`Shelf`].
#[derive(Clone, Copy, Debug, Default)]
struct Scratch;

type Cell<T> = <StandardAlloc as Allocator<T>>::AllocatedMemory;

/// How often the sweeping thread looks for kept encoder memory to give back.
const SWEEP_EVERY: Duration = Duration::from_secs(1);

/// How many sweeps a thread's kept memory outlives its last use.
const IDLE_SWEEPS: u64 = 5;

/// The sweeps made so far: the clock a [`Shelf`]'s last use is read by.
static SWEEPS: AtomicU64 = AtomicU64::new(0);

/// Every thread's shelf, for the sweeping thread.
static SHELVES: Mutex<Vec<Weak<Shelf>>> = Mutex::new(Vec::new());

/// The sweeping thread, started with the first shelf.
static SWEEPER: OnceLock<()> = OnceLock::new();

/// One thread's kept encoder memory.
///
/// Only its own thread takes and returns cells, so its lock is not waited
/// on; the sweeping thread takes it to empty a shelf that has not been used
/// for [`IDLE_SWEEPS`] sweeps, and passes over one that is in use. Keeping
/// the memory is what lets many threads compress at once (see
/// [`Scratch`]); giving it back when a thread goes quiet keeps that memory
/// from being held by a server that has stopped compressing.
#[derive(Default)]
struct Shelf {
    /// The sweep during which the shelf was last given a cell.
    last_used: AtomicU64,
    cells: Mutex<KeptCells>,
}

#[derive(Default)]
struct KeptCells {
    bytes: Vec<Cell<u8>>,
    words: Vec<Cell<u32>>,
    commands: Vec<Cell<brotli::enc::command::Command>>,
}

impl Shelf {
    fn kept(&self) -> MutexGuard<'_, KeptCells> {
        self.cells.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Empties the shelf when it has not been used since `IDLE_SWEEPS`
    /// before sweep `now`. A shelf in use is passed over.
    fn release_if_idle(&self, now: u64) {
        if now.saturating_sub(self.last_used.load(Ordering::Relaxed)) < IDLE_SWEEPS {
            return;
        }
        let released = match self.cells.try_lock() {
            Ok(mut kept) => std::mem::take(&mut *kept),
            Err(_) => return,
        };
        drop(released);
    }
}

thread_local! {
    static SHELF: Arc<Shelf> = shelf();
}

/// This thread's shelf, registered with the sweeping thread.
fn shelf() -> Arc<Shelf> {
    let shelf = Arc::new(Shelf {
        last_used: AtomicU64::new(SWEEPS.load(Ordering::Relaxed)),
        cells: Mutex::default(),
    });
    SHELVES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Arc::downgrade(&shelf));
    SWEEPER.get_or_init(|| {
        // Without the thread nothing is given back, as before it existed.
        let _ = std::thread::Builder::new()
            .name("rahti-compression-sweep".into())
            .spawn(|| {
                loop {
                    std::thread::sleep(SWEEP_EVERY);
                    sweep(SWEEPS.fetch_add(1, Ordering::Relaxed) + 1);
                }
            });
    });
    shelf
}

/// Empties every idle shelf, and forgets those whose thread has ended.
fn sweep(now: u64) {
    SHELVES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|shelf| {
            let Some(shelf) = shelf.upgrade() else {
                return false;
            };
            shelf.release_if_idle(now);
            true
        });
}

macro_rules! kept_cells {
    ($type:ty, $kept:ident, $largest:expr, $count:expr) => {
        impl Allocator<$type> for Scratch {
            type AllocatedMemory = Cell<$type>;

            fn alloc_cell(&mut self, len: usize) -> Cell<$type> {
                if (SMALLEST_KEPT_CELL..=$largest).contains(&(len * size_of::<$type>())) {
                    let cell = SHELF
                        .try_with(|shelf| {
                            let mut kept = shelf.kept();
                            let at = kept
                                .$kept
                                .iter()
                                .position(|cell| cell.slice().len() == len)?;
                            Some(kept.$kept.remove(at))
                        })
                        .ok()
                        .flatten();
                    if let Some(mut cell) = cell {
                        cell.slice_mut().fill(<$type>::default());
                        return cell;
                    }
                }
                StandardAlloc::default().alloc_cell(len)
            }

            fn free_cell(&mut self, cell: Cell<$type>) {
                if (SMALLEST_KEPT_CELL..=$largest)
                    .contains(&(cell.slice().len() * size_of::<$type>()))
                {
                    // A thread that is ending has no shelf left; its cell is
                    // dropped instead.
                    let _ = SHELF.try_with(move |shelf| {
                        shelf
                            .last_used
                            .store(SWEEPS.load(Ordering::Relaxed), Ordering::Relaxed);
                        let mut kept = shelf.kept();
                        if kept.$kept.len() == $count {
                            kept.$kept.remove(0);
                        }
                        kept.$kept.push(cell);
                    });
                }
            }
        }
    };
}

kept_cells!(u8, bytes, LARGEST_KEPT_CELL, KEPT_CELLS);
kept_cells!(u32, words, LARGEST_KEPT_CELL, KEPT_CELLS);
kept_cells!(
    brotli::enc::command::Command,
    commands,
    LARGEST_KEPT_COMMAND_CELL,
    1
);

/// Every other kind of memory the encoder asks for is small at
/// [`BROTLI_QUALITY`]
/// and comes from the system allocator.
macro_rules! system_cells {
    ($($type:ty),* $(,)?) => {$(
        impl Allocator<$type> for Scratch {
            type AllocatedMemory = Cell<$type>;

            fn alloc_cell(&mut self, len: usize) -> Cell<$type> {
                StandardAlloc::default().alloc_cell(len)
            }

            fn free_cell(&mut self, _cell: Cell<$type>) {}
        }
    )*};
}

system_cells!(
    u16,
    i32,
    u64,
    brotli::enc::floatX,
    brotli::enc::v8,
    brotli::enc::s16,
    brotli::enc::PDF,
    brotli::enc::StaticCommand,
    brotli::enc::histogram::HistogramLiteral,
    brotli::enc::histogram::HistogramCommand,
    brotli::enc::histogram::HistogramDistance,
    brotli::enc::cluster::HistogramPair,
    brotli::enc::histogram::ContextType,
    brotli::enc::entropy_encode::HuffmanTree,
    brotli::enc::ZopfliNode,
);

impl BrotliAlloc for Scratch {}

/// The `q` of one `Accept-Encoding` offer, in thousandths: 1000 when it
/// names none, and `None` when what it names is not a weight.
fn quality(parameter: Option<&str>) -> Option<u16> {
    let Some(parameter) = parameter else {
        return Some(1000);
    };
    let weight = parameter.trim().strip_prefix("q=")?.trim();
    let weight: f32 = weight.parse().ok()?;
    (0.0..=1.0)
        .contains(&weight)
        .then(|| (weight * 1000.0).round() as u16)
}

/// The Brotli window for a body of `len` bytes: the smallest that holds all
/// of it, so every earlier byte stays in reach of a match and no larger
/// window is prepared than the body can use.
fn window_bits(len: usize) -> u32 {
    const SMALLEST_WINDOW: u32 = 14;
    const LARGEST_WINDOW: u32 = 22;
    // A window holds 16 bytes fewer than its size. The bit length of
    // `len + 15` rounds `len + 16` up to the next power of two.
    let bits = usize::BITS - len.saturating_add(15).leading_zeros();
    bits.clamp(SMALLEST_WINDOW, LARGEST_WINDOW)
}

/// Compress `response` when its whole body can be held, and answer from the
/// kept copy when it is a public file this process has compressed before.
async fn compress(
    response: Response,
    encoding: Encoding,
    get: bool,
    file: Option<Uri>,
) -> Response {
    let len = match body_of(&response, get) {
        Payload::No => return response,
        Payload::Unknown => return Box::pin(streamed(response, encoding)).await,
        Payload::Whole(len) => len,
    };
    let name = kept_name(&response, file.as_ref(), len, encoding);
    if name.is_none() && len > WHOLE_BODY {
        return Box::pin(streamed(response, encoding)).await;
    }

    let (parts, body) = response.into_parts();
    if let Some(name) = &name
        && let Some(copy) = kept().get(name)
    {
        return encoded(parts, copy, encoding);
    }

    let Ok(bytes) = to_bytes(body, len as usize).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "rahti: a response body could not be read to compress it",
        )
            .into_response();
    };
    if let Some(name) = name
        && kept().claim(&name)
    {
        let bytes = bytes.clone();
        tokio::task::spawn_blocking(move || {
            let copy = encoding.compress(&bytes, true).map(Bytes::from);
            kept().settle(name, copy);
        });
    }
    if len > WHOLE_BODY {
        // Too large to compress on this thread in one call.
        return Box::pin(streamed(
            Response::from_parts(parts, Body::from(bytes)),
            encoding,
        ))
        .await;
    }
    match encoding.compress(&bytes, false) {
        Some(compressed) => encoded(parts, Bytes::from(compressed), encoding),
        None => Response::from_parts(parts, Body::from(bytes)),
    }
}

/// What this layer can do with a response's body.
#[derive(Debug, PartialEq, Eq)]
enum Payload {
    /// Nothing: too small to be worth it, compressed already, encoded or
    /// partial.
    No,
    /// A body of this many bytes.
    Whole(u64),
    /// A body that does not say how long it is, which is compressed as it
    /// streams.
    Unknown,
}

/// Whether `response` has a body to compress, and how much of one.
fn body_of(response: &Response, get: bool) -> Payload {
    let headers = response.headers();
    if headers.contains_key(CONTENT_ENCODING) || headers.contains_key(CONTENT_RANGE) {
        return Payload::No;
    }
    let kind = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let compressed = kind.starts_with("application/grpc")
        || kind.starts_with("text/event-stream")
        || (kind.starts_with("image/") && !kind.starts_with("image/svg+xml"))
        || COMPRESSED_MEDIA.iter().any(|media| kind.starts_with(media));
    if compressed {
        return Payload::No;
    }
    // A body in memory knows its length. A file read from disk does not, and
    // says it in `Content-Length` — which the answer to a `HEAD` carries too,
    // for a body it does not have.
    let len = response.body().size_hint().exact().or_else(|| {
        get.then(|| headers.get(CONTENT_LENGTH)?.to_str().ok()?.parse().ok())
            .flatten()
    });
    match len {
        Some(len) if len < SMALLEST => Payload::No,
        Some(len) => Payload::Whole(len),
        None => Payload::Unknown,
    }
}

/// The name `response`'s compressed copy is kept under, when it has one.
///
/// A public file says which version of itself it is, and so does a page the
/// page cache answered; a rendered page says nothing of the kind and is
/// compressed each time. `file` is the URL of a `GET` outside development.
fn kept_name(
    response: &Response,
    file: Option<&Uri>,
    len: u64,
    encoding: Encoding,
) -> Option<Kept> {
    let uri = file.filter(|_| response.status() == StatusCode::OK && len <= KEPT_FILE)?;
    let (path, version) = match response.extensions().get::<KeptPage>() {
        Some(page) => (page.page.to_string(), page.version.to_string()),
        None => {
            let version = version(response.headers())?;
            let path = crate::assets::unversioned(uri.path()).unwrap_or(uri.path());
            // Decoded, so one file has one name however its URL was spelled.
            (
                percent_decode_str(path).decode_utf8_lossy().into_owned(),
                version,
            )
        }
    };
    Some(Kept {
        path,
        version,
        len,
        encoding,
    })
}

/// What a response says about which version of a file it carries.
fn version(headers: &HeaderMap) -> Option<String> {
    headers
        .get(ETAG)
        .or_else(|| headers.get(LAST_MODIFIED))
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// `parts` with `body` as its compressed body.
fn encoded(mut parts: Parts, body: Bytes, encoding: Encoding) -> Response {
    parts.headers.remove(CONTENT_LENGTH);
    // A range of the encoded bytes is not a range of the file.
    parts.headers.remove(ACCEPT_RANGES);
    parts.headers.insert(CONTENT_ENCODING, encoding.header());
    let varies = parts
        .headers
        .get_all(VARY)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|name| name.trim().eq_ignore_ascii_case("accept-encoding"));
    if !varies {
        parts
            .headers
            .append(VARY, HeaderValue::from_static("accept-encoding"));
    }
    Response::from_parts(parts, Body::from(body))
}

/// A page the page cache answered, or stored, under `version`: the cache
/// key, which changes whenever the page is revalidated. Its compressed copy
/// is kept as a public file's is, and an older version's is let go.
#[derive(Clone, Debug)]
pub(crate) struct KeptPage {
    /// The page's host and URL, with the query.
    pub(crate) page: Arc<str>,
    pub(crate) version: Arc<str>,
}

/// The name a public file's or cached page's compressed copy is kept under.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Kept {
    path: String,
    /// The file's `ETag` or `Last-Modified`: a changed file is another copy.
    version: String,
    len: u64,
    encoding: Encoding,
}

/// The compressed copies of this process's public files.
#[derive(Default)]
struct Copies {
    held: RwLock<Held>,
}

#[derive(Default)]
struct Held {
    /// `None` while a copy is being compressed, so it is compressed once.
    copies: HashMap<Kept, Option<Bytes>>,
    bytes: usize,
}

fn kept() -> &'static Copies {
    static KEPT: OnceLock<Copies> = OnceLock::new();
    KEPT.get_or_init(Copies::default)
}

impl Copies {
    fn get(&self, name: &Kept) -> Option<Bytes> {
        let held = self
            .held
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        held.copies.get(name).cloned().flatten()
    }

    /// Whether the caller is the one to compress `name`: nobody has, and
    /// there is room to keep it.
    fn claim(&self, name: &Kept) -> bool {
        let mut held = self
            .held
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if held.copies.contains_key(name)
            || held.copies.len() >= KEPT_FILES
            || held.bytes >= KEPT_BYTES
        {
            return false;
        }
        held.copies.insert(name.clone(), None);
        true
    }

    /// Keep the copy a claim produced, or give the claim up.
    fn settle(&self, name: Kept, copy: Option<Bytes>) {
        let mut held = self
            .held
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match copy {
            Some(copy) => {
                // An older version of the same file is never asked for again.
                let stale: Vec<Kept> = held
                    .copies
                    .keys()
                    .filter(|other| {
                        other.path == name.path
                            && other.encoding == name.encoding
                            && other.version != name.version
                    })
                    .cloned()
                    .collect();
                for other in stale {
                    if let Some(Some(old)) = held.copies.remove(&other) {
                        held.bytes -= old.len();
                    }
                }
                held.bytes += copy.len();
                held.copies.insert(name, Some(copy));
            }
            None => {
                held.copies.remove(&name);
            }
        }
    }
}
