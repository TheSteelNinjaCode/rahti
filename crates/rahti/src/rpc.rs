//! Calling a Rust function from the browser.
//!
//! The client runtime already knows how to do this. `pp.rpc("greet", { name })`
//! POSTs to the URL the page is already on, names the function in a header,
//! and reads JSON back:
//!
//! ```text
//! POST /greeter
//! X-PP-Function: greet
//! X-CSRF-Token: 6f1c…
//! Content-Type: application/json
//!
//! {"name":"Ada"}
//! ```
//!
//! So the server side is a POST on the page's own URL. `#[rpc]` on a function
//! in a `page.rs` is what puts it there: the attribute writes a shim that
//! reads the arguments out of that payload and serializes what comes back,
//! and `rahti-build` writes the dispatcher that picks the shim by name.
//! Nothing is registered at runtime — by the time the server boots it is a
//! `match` on a `&str`.
//!
//! ## Components
//!
//! A component is markup and a script that render wherever they are called, so
//! `pp.rpc` inside one posts to whatever page that turned out to be. `#[rpc]`
//! in a `src/components/` file is therefore not given a URL: `rahti-build`
//! collects those into one dispatcher and has every page fall through to it
//! after its own names. A button carries its server half in its own file, and
//! the page that uses it says nothing about either.
//!
//! The cost is that a component's names are app-wide rather than file-local,
//! which the build refuses to let go quiet: two components claiming one name,
//! or a page and a component claiming one, is a build error.
//!
//! Two markers keep the response on the wire the client expects. [`RpcBody`]
//! tells the layout and error layers to leave it alone, the way [`PageBody`]
//! tells them to act; and every failure comes back as `{"error": "…"}`,
//! because that is the field the client reads before it throws.
//!
//! ## CSRF
//!
//! The call is a cookie-authenticated POST from the page's own origin, so it
//! needs the double-submit check the client is already written for: [`csrf`]
//! puts a random token in a readable cookie on the way out of a page, the
//! client copies it into `X-CSRF-Token`, and the same layer refuses any call
//! where the two do not agree. A form posted from another site
//! carries the cookie but cannot read it, so it cannot produce the header.
//!
//! The layer is only wired up when the app has an `#[rpc]` somewhere, so an
//! app that never calls one pays nothing and sets no cookie.

use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::convert::Infallible;
use std::pin::Pin;

use axum::RequestExt as _;
use axum::body::to_bytes;
use axum::extract::{FromRequest, Multipart, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::sync::mpsc;
use tokio_stream::{Stream, StreamExt};
use tower::Service;

use super::error::Error;
use super::html::PageBody;
use super::middleware::{Answer, Around, AroundLayer, answered};
use super::upload::{
    Feed, Limits, MAX_FILE_ENV, MAX_UPLOAD_ENV, RpcFile, RpcUpload, Shelf, Spool, SpoolError,
    multer_status, stopped_early,
};

#[cfg(test)]
#[path = "tests/rpc.rs"]
mod tests;

/// Names the function the client wants. Sent by `RpcClient`.
const FUNCTION_HEADER: &str = "x-pp-function";
/// The client's half of the double-submit pair.
const CSRF_HEADER: &str = "x-csrf-token";
/// The cookie's half in development, where pages are plain HTTP: suffixed
/// with the port, so two apps on one host do not overwrite each other's
/// token.
const CSRF_COOKIE: &str = "pp_csrf";
/// The cookie's half everywhere else. The `__Host-` prefix makes the browser
/// accept it only as a `Secure`, `Path=/` cookie with no `Domain`, so it
/// belongs to this exact host and a sibling subdomain cannot plant one. The
/// name is fixed: it does not depend on what a proxy forwards as `Host`.
const HOST_CSRF_COOKIE: &str = "__Host-pp_csrf";

// How large an upload may be lives in `upload.rs` with the rest of the
// limits: `max_upload` for the body as a whole, which the generated router
// hangs on the rpc routes as an `axum::extract::DefaultBodyLimit` so an
// oversized body is refused as it arrives, and `max_file` for any one part,
// which is enforced here as the part is spooled.

/// Marks a response as an RPC answer.
///
/// Layout and error layers sit above every route in their subtree, including
/// this one. Without the marker, JSON returned from a page's URL would come
/// back wrapped in `<!DOCTYPE html>`, and a failure would be replaced by the
/// error boundary's page — neither of which the client can parse.
#[derive(Debug, Clone, Copy)]
pub struct RpcBody;

/// What an `#[rpc]` shim returns. An ordinary response; named so generated
/// code reads as what it is.
pub type RpcResponse = Response;

tokio::task_local! {
    static EXTENSIONS: std::sync::Arc<axum::http::Extensions>;
}

/// A value the request carried in its extensions, read inside an `#[rpc]`.
///
/// Application middleware installed with `rahti::request_pipeline` puts
/// request context — a tenant, a feature flag set — in the request's
/// extensions, where a page or a `route.rs` takes it as `Extension<T>`. An
/// rpc takes no request; it reads the same value with this, while it runs:
///
/// ```
/// # use std::sync::Arc;
/// # use rahti::axum::http::StatusCode;
/// # use rahti::rpc;
/// # #[derive(serde::Serialize)]
/// # pub struct Member { name: String }
/// # pub struct Tenant;
/// # impl Tenant {
/// #     async fn members(&self) -> rahti::Result<Vec<Member>> { Ok(Vec::new()) }
/// # }
/// #[rpc]
/// pub async fn members() -> rahti::Result<Vec<Member>> {
///     let tenant = rahti::rpc_extension::<Arc<Tenant>>()
///         .ok_or_else(|| rahti::Error::new(StatusCode::NOT_FOUND, "no such team"))?;
///     tenant.members().await
/// }
/// ```
///
/// `None` outside an rpc, for a type no layer inserted, and in the body of a
/// stream after the rpc returned it: read what a stream needs first.
pub fn rpc_extension<T: Clone + Send + Sync + 'static>() -> Option<T> {
    EXTENSIONS
        .try_with(|extensions| extensions.get::<T>().cloned())
        .ok()
        .flatten()
}

/// The extensions an rpc's shim scopes its function in; see
/// [`rpc_extension`]. Copied, because reading the call still needs them: an
/// upload's body limit travels there.
#[doc(hidden)]
pub fn __rpc_extensions(request: &Request) -> std::sync::Arc<axum::http::Extensions> {
    std::sync::Arc::new(request.extensions().clone())
}

/// Run an rpc's function with its request's extensions readable.
#[doc(hidden)]
pub async fn __rpc_scope<F: std::future::Future>(
    extensions: std::sync::Arc<axum::http::Extensions>,
    function: F,
) -> F::Output {
    EXTENSIONS.scope(extensions, function).await
}

/// One call, parsed and checked.
///
/// Built by the shim `#[rpc]` wrote, which is the only thing that reads
/// arguments out of it. The dispatcher hands the shim the request rather than
/// the call, because how much of the body to read is the shim's to decide: an
/// rpc that takes an [`RpcUpload`] stops at the file instead of taking it.
#[derive(Debug)]
pub struct RpcCall {
    name: String,
    args: Map<String, Value>,
    /// Uploaded parts, by the field they arrived under. A `FileList` sends
    /// several under one name, which is why this is a list.
    files: HashMap<String, Vec<RpcFile>>,
    /// The file the handler will read itself, when this is a streaming call.
    upload: Option<RpcUpload>,
    /// The field the parse stopped at, when it stopped early. What makes the
    /// difference between "you did not send `note`" and "you sent it after
    /// the file, where it cannot be read".
    stopped_at: Option<String>,
}

impl RpcCall {
    /// The function the client named.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Read one argument by the parameter's own name.
    ///
    /// A missing key reads as JSON `null`, so an `Option<T>` parameter is
    /// optional and everything else is required — the same rule serde
    /// applies to a struct field.
    ///
    /// The error is already a response: the shim returns it as-is, because
    /// there is nothing useful the generated code could add. Which is also
    /// why it is not boxed — clippy would rather it were, but unwrapping a
    /// box is a line generated code would have to carry for every argument.
    #[allow(clippy::result_large_err)]
    pub fn arg<T: RpcArgument>(&self, name: &str) -> Result<T, Response> {
        // Read in place: the payload was parsed once, and an argument that
        // is a long list should not be copied to be looked at.
        let value = self.args.get(name).unwrap_or(&Value::Null);

        if let Ok(value) = T::deserialize(value) {
            return Ok(value);
        }

        // A form part has no types: `FormData` turns every value into a
        // string on the way out, so `{ count: 2 }` arrives as `"2"` and an
        // object arrives as the text of its JSON. Read that back only when
        // the value as it stands does not fit — a `String` parameter still
        // gets the characters the browser sent, and a `serde_json::Value`
        // parameter gets the string, since a string already is one.
        if let Value::String(raw) = value {
            if raw.is_empty()
                && let Ok(value) = T::deserialize(&Value::Null)
            {
                return Ok(value);
            }
            if let Ok(value) = serde_json::from_str::<T>(raw) {
                return Ok(value);
            }
        }

        // A streaming call stopped reading at the file, so an argument that
        // is simply absent here may well have been sent — behind it, where
        // there is no way to reach it. Saying "you did not send `note`" for
        // that would send someone looking in the wrong place.
        if let Some(field) = &self.stopped_at
            && !self.args.contains_key(name)
        {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                format!(
                    "rahti: `{}` did not receive its `{name}` argument before \
                     the `{field}` file.\n  \
                     `{field}` is read as it arrives, so everything sent after \
                     it is unreachable — put the file last in the payload: \
                     `pp.rpc(\"{}\", {{ {name}: …, {field}: input.files[0] }})`.",
                    self.name, self.name
                ),
            ));
        }

        let missing = !self.args.contains_key(name);
        let code = if missing {
            "RAHTI_RPC_MISSING_ARGUMENT"
        } else {
            "RAHTI_RPC_ARGUMENT_TYPE"
        };
        // A form part that holds the text of an object or an array was read
        // as one above, so it is reported as one.
        let decoded = match value {
            Value::String(raw) => serde_json::from_str::<Value>(raw)
                .ok()
                .filter(|value| value.is_object() || value.is_array()),
            _ => None,
        };
        let value = decoded.as_ref().unwrap_or(value);
        let Unfit {
            expected,
            received,
            path,
            problem,
        } = unfit::<T>(name, (!missing).then_some(value));
        let message = format!(
            "rahti[{code}]: `{}` could not read its `{name}` argument: {problem}.\n  Send a value matching the parameter in pp.rpc(\"{}\", {{ {name}: … }}).",
            self.name, self.name
        );
        super::dev::record_server("warn", "rpc-contract", &message);
        Err(json_error_with_details(
            StatusCode::BAD_REQUEST,
            message,
            Some(&serde_json::json!({
                "code": code, "rpc": self.name, "argument": name,
                "path": path,
                "expectedType": expected, "receivedType": received,
                "hint": "Send a value matching the parameter; inspect the RPC contract or source declaration.",
            })),
        ))
    }

    /// One uploaded file, by the field it arrived under.
    ///
    /// Taken out of the call rather than copied: an upload is bytes, and the
    /// shim asks for each one exactly once.
    #[allow(clippy::result_large_err)]
    pub fn file(&mut self, name: &str) -> Result<RpcFile, Response> {
        match self.optional_file(name)? {
            Some(file) => Ok(file),
            None => Err(json_error(
                StatusCode::BAD_REQUEST,
                format!(
                    "rahti: `{}` was called without its `{name}` file.\n  \
                     Send it as `pp.rpc(\"{}\", {{ {name}: input.files[0] }})` — a \
                     `File` in the payload is what makes the call an upload.",
                    self.name, self.name
                ),
            )),
        }
    }

    /// The same, for a parameter the caller may leave out.
    #[allow(clippy::result_large_err)]
    pub fn optional_file(&mut self, name: &str) -> Result<Option<RpcFile>, Response> {
        let files = self.files.get_mut(name);
        Ok(files.and_then(|files| (!files.is_empty()).then(|| files.remove(0))))
    }

    /// Every file sent under one name, which is what a `FileList` becomes.
    /// An empty list is an ordinary answer: nothing was picked.
    #[allow(clippy::result_large_err)]
    pub fn files(&mut self, name: &str) -> Result<Vec<RpcFile>, Response> {
        Ok(self.files.remove(name).unwrap_or_default())
    }

    /// The whole payload, for a function that would rather read it itself.
    pub fn args(&self) -> &Map<String, Value> {
        &self.args
    }

    /// The file this call is streaming, by the field it arrived under.
    ///
    /// Only a call built by [`RpcCall::from_request_streaming`] has one, which
    /// is the calls whose rpc takes an [`RpcUpload`].
    #[allow(clippy::result_large_err)]
    pub fn upload(&mut self, name: &str) -> Result<RpcUpload, Response> {
        match self.upload.take() {
            Some(upload) => Ok(upload),
            None => Err(json_error(
                StatusCode::BAD_REQUEST,
                format!(
                    "rahti: `{}` was called without its `{name}` file.\n  \
                     It takes an `RpcUpload`, so the payload has to carry a \
                     `File` under `{name}` — and it has to be the last thing \
                     in the payload, because the arguments beside it are read \
                     on the way to it.",
                    self.name
                ),
            )),
        }
    }

    /// Take the request apart: check who is calling, then what they sent.
    ///
    /// The `Err` side is the finished response to send back, so a caller does
    /// nothing but return it.
    // The `Err` is the finished response, returned as-is; see `arg`.
    #[allow(clippy::result_large_err)]
    pub async fn from_request(req: Request) -> Result<Self, Response> {
        let (parts, body) = req.into_parts();
        let name = rpc_name(&parts.headers)?;

        let content_type = header_str(&parts.headers, header::CONTENT_TYPE.as_str()).unwrap_or("");
        if content_type.starts_with("multipart/form-data") {
            // The browser sets the boundary itself, so the client never spells
            // this content type — a `File` anywhere in the payload is what
            // switches `RpcClient` from JSON to `FormData`.
            return Self::from_multipart(name, Request::from_parts(parts, body)).await;
        }

        let limit = crate::upload::max_json();
        let bytes = to_bytes(body, limit).await.map_err(|_| {
            json_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                format!(
                    "rahti: the payload for `{name}` is larger than {limit} bytes. Data the \
                     size of a file travels as one: take an `RpcFile` parameter and pass a \
                     `File` or `Blob` to it. `{}` raises this limit.",
                    crate::upload::MAX_JSON_ENV
                ),
            )
        })?;

        // An empty body is a call with no arguments — `pp.rpc("reload")`
        // still sends `{}`, but a hand-written client need not.
        let args = if bytes.is_empty() {
            Map::new()
        } else {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(Value::Object(map)) => map,
                Ok(_) => {
                    return Err(json_error(
                        StatusCode::BAD_REQUEST,
                        format!(
                            "rahti: the payload for `{name}` is not a JSON object.\n  \
                             Arguments are named, so they arrive as `{{ \"count\": 1 }}`."
                        ),
                    ));
                }
                // The parser's words name a place and never the value: JSON
                // cut short, or nested past the 128 levels it reads.
                Err(error) => {
                    return Err(json_error(
                        StatusCode::BAD_REQUEST,
                        format!("rahti: the payload for `{name}` cannot be read as JSON: {error}"),
                    ));
                }
            }
        };

        Ok(RpcCall {
            name,
            args,
            files: HashMap::new(),
            upload: None,
            stopped_at: None,
        })
    }

    /// The upload wire: one part per value, files among them.
    ///
    /// `RpcClient.createFormData` writes every non-file value as a string —
    /// `String(value)`, or its JSON when it is an object — so the parts that
    /// are not files land in `args` as strings and [`RpcCall::arg`] reads them
    /// back. A part with a filename is a file, which is the rule the browser
    /// itself uses.
    /// Read only as far as the file, and leave the file itself on the wire.
    ///
    /// What an rpc taking an [`RpcUpload`] is dispatched through. The parts in
    /// front of `field` are read as arguments the ordinary way; the part named
    /// `field` becomes the [`RpcUpload`] the handler drives; the parts behind
    /// it are never reached, because reading them would mean reading past a
    /// file nobody has consumed yet.
    ///
    /// A payload with the file first is therefore a payload whose arguments
    /// are unreachable. That is not silent: the call remembers where it
    /// stopped, and [`RpcCall::arg`] says so instead of reporting a missing
    /// value.
    // The `Err` is the finished response, returned as-is; see `arg`.
    #[allow(clippy::result_large_err)]
    pub async fn from_request_streaming(req: Request, field: &str) -> Result<Self, Response> {
        // Reading the body by hand rather than through an extractor means
        // applying the router's limit by hand too: without it the parts in
        // front of the file are held however many there are.
        let (parts, body) = req.with_limited_body().into_parts();
        let name = rpc_name(&parts.headers)?;

        let content_type = header_str(&parts.headers, header::CONTENT_TYPE.as_str()).unwrap_or("");
        let boundary = multer::parse_boundary(content_type).map_err(|_| {
            json_error(
                StatusCode::BAD_REQUEST,
                format!(
                    "rahti: `{name}` takes a file it reads as it arrives, so the \
                     call has to be an upload.\n  \
                     Send it as `pp.rpc(\"{name}\", {{ …, {field}: input.files[0] }})` \
                     — a `File` in the payload is what makes the client post \
                     `FormData` instead of JSON."
                ),
            )
        })?;

        // multer rather than `axum::extract::Multipart`: axum's hands out a
        // `Field` borrowed from the parser, and a borrowed field cannot be
        // given to a handler. multer's is owned, which is the whole reason
        // this path exists.
        let feed = Feed::default();
        let body = feed.body(body.into_data_stream());
        let mut parser = Box::new(multer::Multipart::new(body, boundary));

        let mut args = Map::new();
        let limits = Limits::from_env(crate::upload::max_json());
        let mut left = limits.value;

        loop {
            let mut part = match feed.head(parser.next_field()).await {
                None => return Err(head_error(&name)),
                Some(Ok(Some(part))) => part,
                Some(Ok(None)) => break,
                Some(Err(e)) => {
                    let status = multer_status(&e);
                    return Err(json_error(status, stopped_early(&name, status, &e)));
                }
            };

            let Some(part_name) = part.name().map(str::to_string) else {
                continue; // A part with no name belongs to no parameter.
            };

            // The one the handler asked for: stop here and hand it over with
            // the body still open behind it.
            if part_name == field && part.file_name().is_some() {
                // A form sends a part for a file input nobody chose a file
                // in, with no name and nothing in it.
                let mut ahead = None;
                if part.file_name() == Some("") {
                    loop {
                        ahead = feed.next(part.chunk()).await.map_err(|e| {
                            let status = multer_status(&e);
                            json_error(status, stopped_early(&part_name, status, &e))
                        })?;
                        if ahead.as_ref().is_none_or(|piece| !piece.is_empty()) {
                            break;
                        }
                    }
                    if ahead.is_none() {
                        continue;
                    }
                }
                return Ok(RpcCall {
                    name,
                    args,
                    files: HashMap::new(),
                    upload: Some(RpcUpload::new(part, ahead, parser, feed, limits.file)),
                    stopped_at: Some(field.to_string()),
                });
            }

            // Anything else in front of it is an argument. A file that is not
            // the one being streamed is read past and not held: a streaming
            // rpc has no `RpcFile` parameter to hand it to.
            let is_file = part.file_name().is_some();
            if !is_file {
                left = left
                    .checked_sub(part_name.len())
                    .ok_or_else(|| arguments_error(&name, &part_name, limits.value))?;
            }
            let mut spool = Spool::new(left);
            loop {
                match feed.next(part.chunk()).await {
                    Ok(Some(_)) if is_file => {}
                    Ok(Some(chunk)) => {
                        if let Err(e) = spool.push(chunk, usize::MAX).await {
                            return Err(spool_error(&name, &part_name, false, limits, e));
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        let status = multer_status(&e);
                        return Err(json_error(status, stopped_early(&part_name, status, &e)));
                    }
                }
            }

            if !is_file {
                let bytes = spool.into_memory();
                left -= bytes.len();
                args.insert(
                    part_name,
                    Value::String(String::from_utf8_lossy(&bytes).into_owned()),
                );
            }
        }

        // Every part read, and none of them was the file.
        Ok(RpcCall {
            name,
            args,
            files: HashMap::new(),
            upload: None,
            stopped_at: None,
        })
    }

    // The `Err` is the finished response, returned as-is; see `arg`.
    #[allow(clippy::result_large_err)]
    async fn from_multipart(name: String, req: Request) -> Result<Self, Response> {
        Self::from_multipart_within(name, req, Limits::from_env(crate::upload::max_json())).await
    }

    /// The same, against limits the caller chose — which is how the spill is
    /// tested without a 256 KiB body.
    // The `Err` is the finished response, returned as-is; see `arg`.
    #[allow(clippy::result_large_err)]
    async fn from_multipart_within(
        name: String,
        req: Request,
        limits: Limits,
    ) -> Result<Self, Response> {
        let feed = Feed::default();
        let req = req.map(|body| axum::body::Body::from_stream(feed.body(body.into_data_stream())));
        let mut multipart = Multipart::from_request(req, &()).await.map_err(|e| {
            json_error(
                StatusCode::BAD_REQUEST,
                format!("rahti: the upload to `{name}` is not readable — {e}."),
            )
        })?;

        let mut args = Map::new();
        let mut files: HashMap<String, Vec<RpcFile>> = HashMap::new();
        let mut left = limits.value;
        let mut shelf = Shelf::new(limits.spill_at);
        let mut kept = 0;

        loop {
            let mut field = match feed.head(multipart.next_field()).await {
                None => return Err(head_error(&name)),
                Some(Ok(Some(field))) => field,
                Some(Ok(None)) => break,
                // Over the router's limit, or a truncated body. Either way the
                // parts already read are not the call the caller meant to make.
                Some(Err(e)) => {
                    return Err(json_error(e.status(), stopped_early(&name, e.status(), &e)));
                }
            };

            let Some(field_name) = field.name().map(str::to_string) else {
                continue; // A part with no name belongs to no parameter.
            };
            let file_name = field.file_name().map(str::to_string);
            let content_type = field.content_type().map(str::to_string);

            // A part that is a file may be as large as the per-file limit and
            // goes to disk past the threshold. A part that is a value becomes
            // a string, so it is held, and all of them together are capped at
            // what an argument payload is allowed to be. Its name is held too,
            // and counts, or a request of nothing but names would not be.
            let is_file = file_name.is_some();
            if kept == limits.files && file_name.as_ref().is_some_and(|name| !name.is_empty()) {
                return Err(count_error(&name, limits.files));
            }
            if !is_file {
                left = left
                    .checked_sub(field_name.len())
                    .ok_or_else(|| arguments_error(&name, &field_name, limits.value))?;
            }
            let (limit, spill_at) = limits.for_part(is_file, left);

            // The part is read chunk by chunk rather than with `field.bytes()`:
            // what makes an upload cost the threshold instead of its size.
            let mut spool = Spool::new(limit);
            loop {
                match feed.next(field.chunk()).await {
                    Ok(Some(chunk)) => {
                        if let Err(e) = spool.push(chunk, spill_at).await {
                            return Err(spool_error(&name, &field_name, is_file, limits, e));
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        return Err(json_error(
                            e.status(),
                            stopped_early(&field_name, e.status(), &e),
                        ));
                    }
                }
            }

            match file_name {
                Some(file_name) => {
                    let body = match spool.finish().await {
                        Ok(body) => shelf.place(body).await,
                        refused => refused,
                    }
                    .map_err(|e| spool_error(&name, &field_name, true, limits, e))?;
                    let file = RpcFile {
                        name: file_name,
                        content_type,
                        body,
                    };
                    // A form sends a part for a file input nobody chose a
                    // file in, with no name and nothing in it: that is no
                    // file, and an `Option<RpcFile>` of it is `None`.
                    if !file.name.is_empty() || !file.is_empty() {
                        if kept == limits.files {
                            return Err(count_error(&name, limits.files));
                        }
                        kept += 1;
                        files.entry(field_name).or_default().push(file);
                    }
                }
                None => {
                    let bytes = spool.into_memory();
                    left -= bytes.len();
                    args.insert(
                        field_name,
                        Value::String(String::from_utf8_lossy(&bytes).into_owned()),
                    );
                }
            }
        }

        if let Err(e) = shelf.close().await {
            return Err(spool_error(&name, "files", true, limits, e));
        }

        Ok(RpcCall {
            name,
            args,
            files,
            upload: None,
            stopped_at: None,
        })
    }
}

/// Which function is being called.
///
/// Whether the call may be made at all was settled by [`csrf`] before the
/// request got here. The name is a header, so it is known before a byte of the body is read —
/// which is what lets the dispatcher pick a shim and leave reading the body
/// to it.
#[allow(clippy::result_large_err)]
pub fn rpc_name(headers: &HeaderMap) -> Result<String, Response> {
    let name = match header_str(headers, FUNCTION_HEADER) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => {
            return Err(json_error(
                StatusCode::BAD_REQUEST,
                "rahti: this POST named no function.\n  \
                 Call it as `pp.rpc(\"name\", { … })` — the client runtime \
                 sends the name in `X-PP-Function`.",
            ));
        }
    };

    Ok(name)
}

/// The arguments beside a file are larger than `limit` together, and `field`
/// is the one that went over.
fn arguments_error(name: &str, field: &str, limit: usize) -> Response {
    json_error(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "rahti: the arguments sent beside the file to `{name}` are larger \
             than {limit} bytes together, and `{field}` went over.\n  \
             It arrived without a filename, so it is an argument rather than a \
             file. Data the size of a file travels as one: pass a `File` or \
             `Blob`. `{}` raises this limit.",
            crate::upload::MAX_JSON_ENV
        ),
    )
}

/// More files than one request may carry. The browser reads this message, so
/// it says how to send them all.
fn count_error(name: &str, limit: usize) -> Response {
    json_error(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "rahti: the upload to `{name}` carries more than {limit} files.\n  \
             Send them in several calls, `[...files].slice(at, at + {limit})` \
             in each. `{}` raises this limit.",
            crate::upload::MAX_FILE_COUNT_ENV
        ),
    )
}

/// A part whose name does not end.
fn head_error(name: &str) -> Response {
    json_error(
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "rahti: a file or argument in the upload to `{name}` has a name \
             longer than {} KiB.",
            crate::upload::MAX_PART_HEAD / 1024
        ),
    )
}

/// What went wrong spooling one part, as the response to send back.
///
/// A part over its limit is the caller's mistake and says which limit it hit;
/// a failure to write one is the server's, and does not leak the path it was
/// writing to.
fn spool_error(name: &str, field: &str, is_file: bool, limits: Limits, e: SpoolError) -> Response {
    match e {
        SpoolError::TooLarge(limit) if is_file => json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "rahti: the file sent to `{name}` as `{field}` is larger than \
                 {} MiB.\n  One file may be as large as {}, and the upload as a \
                 whole as large as {}.",
                limit / (1024 * 1024),
                MAX_FILE_ENV,
                MAX_UPLOAD_ENV,
            ),
        ),
        SpoolError::TooLarge(_) => arguments_error(name, field, limits.value),
        SpoolError::Io(e) => {
            super::dev::record_server(
                "error",
                "rpc-upload",
                &format!("rahti: could not spool `{field}` of the upload to `{name}`: {e}"),
            );
            json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("rahti: `{field}` could not be written while it arrived."),
            )
        }
    }
}

/// An answer that arrives in pieces, each of them a `T`.
///
/// Return one from an `#[rpc]` and the call becomes a stream: the response is
/// `text/event-stream`, each piece goes out as its own `data:` line, and the
/// browser reads them as they arrive instead of waiting for the last one.
/// The return type is where the build reads what an event is.
///
/// ```
/// # use rahti::{TypedRpcStream, rpc};
/// # #[derive(serde::Serialize)]
/// # pub struct Line { number: usize }
/// #[rpc]
/// pub async fn tail(lines: usize) -> TypedRpcStream<Line> {
///     let (send, stream) = TypedRpcStream::channel(16);
///     tokio::spawn(async move {
///         for i in 0..lines {
///             if !send.send(&Line { number: i }).await {
///                 break; // The reader is gone.
///             }
///         }
///     });
///     stream
/// }
/// ```
///
/// The client side is the third argument to `pp.rpc`:
///
/// ```js
/// await pp.rpc("tail", { lines: 20 }, { onStream: line => …, onStreamComplete: () => … });
/// ```
///
/// Each piece is one JSON value on one line, which is what the client parses.
/// A piece that cannot be serialized ends the stream rather than sending half
/// of it — there is no way to say "this chunk failed" on a wire the client
/// reads as a sequence of values.
pub struct TypedRpcStream<T> {
    chunks: Pin<Box<dyn Stream<Item = String> + Send>>,
    event: std::marker::PhantomData<fn(T)>,
}

impl<T: Serialize> TypedRpcStream<T> {
    /// Stream whatever a `Stream` of `T` yields.
    pub fn new<S>(stream: S) -> Self
    where
        S: Stream<Item = T> + Send + 'static,
    {
        TypedRpcStream {
            chunks: Box::pin(stream.map_while(|value| match serde_json::to_string(&value) {
                Ok(json) => {
                    super::exact::notice::<T>("an rpc streams", &json);
                    Some(json)
                }
                Err(e) => {
                    super::dev::record_server(
                        "error",
                        "rpc-stream",
                        &format!(
                            "rahti: an rpc stream ended — a chunk cannot be written as JSON: {e}"
                        ),
                    );
                    None
                }
            })),
            event: std::marker::PhantomData,
        }
    }

    /// Stream a sequence that is already in hand.
    ///
    /// The pieces still arrive one at a time, so a long list renders as it
    /// comes rather than at the end.
    ///
    /// Not `FromIterator`: that trait has no way to say the items are
    /// serialized, and the name reads the same at the call site.
    #[allow(clippy::should_implement_trait)]
    pub fn from_iter<I>(values: I) -> Self
    where
        I: IntoIterator<Item = T>,
        I::IntoIter: Send + 'static,
    {
        TypedRpcStream::new(tokio_stream::iter(values))
    }

    /// A stream fed by hand, for work that produces pieces as it goes.
    ///
    /// `capacity` is how far the producer may run ahead of the browser;
    /// beyond it [`TypedRpcSender::send`] waits, which is the backpressure
    /// that keeps a fast producer from buffering the whole answer in memory.
    pub fn channel(capacity: usize) -> (TypedRpcSender<T>, Self) {
        let (tx, rx) = mpsc::channel::<String>(capacity.max(1));
        (
            TypedRpcSender(tx, std::marker::PhantomData),
            TypedRpcStream {
                chunks: Box::pin(tokio_stream::wrappers::ReceiverStream::new(rx)),
                event: std::marker::PhantomData,
            },
        )
    }
}

impl<T> std::fmt::Debug for TypedRpcStream<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TypedRpcStream")
    }
}

/// The writing end of [`TypedRpcStream::channel`].
pub struct TypedRpcSender<T>(mpsc::Sender<String>, std::marker::PhantomData<fn(T)>);

impl<T> Clone for TypedRpcSender<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), std::marker::PhantomData)
    }
}

impl<T> std::fmt::Debug for TypedRpcSender<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TypedRpcSender")
    }
}

impl<T: Serialize> TypedRpcSender<T> {
    /// Send one piece. `false` means nobody is reading any more — the browser
    /// navigated away, or the call was aborted — and is the signal to stop
    /// producing rather than an error to report.
    pub async fn send(&self, value: &T) -> bool {
        let json = match serde_json::to_string(value) {
            Ok(json) => {
                super::exact::notice::<T>("an rpc streams", &json);
                json
            }
            Err(e) => {
                super::dev::record_server(
                    "error",
                    "rpc-stream",
                    &format!("rahti: a chunk cannot be written as JSON — {e}"),
                );
                return false;
            }
        };
        self.0.send(json).await.is_ok()
    }

    /// Whether the browser is still reading, without sending anything.
    pub fn is_open(&self) -> bool {
        !self.0.is_closed()
    }

    /// Waits until the browser stops reading: the other arm of the `select!`
    /// a producer waits for its next event in. Without it, a producer whose
    /// source falls silent never sends, so it never learns that nobody is
    /// there, and its task stays for as long as the process does.
    pub async fn closed(&self) {
        self.0.closed().await;
    }
}

/// A [`TypedRpcStream`] as the response the client reads.
///
/// Generated by `#[rpc]` for a function that returns one.
pub fn rpc_stream<T>(stream: TypedRpcStream<T>) -> Response {
    let events = stream
        .chunks
        .map(|json| Ok::<Event, std::convert::Infallible>(Event::default().data(json)));

    // Two ways for the response to end, and it needs both.
    //
    // The pieces run out — that is the ordinary one, and it has to be said
    // explicitly: `merge` ends when *both* sides end, and the shutdown side
    // never does. Without the `chain`, a finished stream would leave the
    // response open and the browser waiting for a piece that is not coming.
    //
    // Or the process is told to stop. `axum::serve` shuts down by waiting for
    // every open connection, so a stream still running would hold Ctrl+C.
    let stop = tokio_stream::once(super::shutdown::watch()).then(|shutdown| async {
        shutdown.fired().await;
        None
    });
    let events = events.map(Some).chain(tokio_stream::once(None));
    let events = events.merge(stop).map_while(|event| event);

    // Keep-alive comments stop an idle proxy from deciding the connection
    // died. The client reads `data:` lines and ignores everything else.
    //
    // A browser that stays connected and stops reading would hold the producer
    // for as long as it did.
    let mut res = Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response()
        .map(super::stalled::watched);
    res.extensions_mut().insert(RpcBody);
    res
}

/// A type an `#[rpc]` parameter can have: anything Serde reads from the
/// call's JSON payload. It exists to say so, in the error a type that cannot
/// be read gets.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be an `#[rpc]` parameter",
    label = "add `#[derive(serde::Deserialize)]` to `{Self}`",
    note = "an rpc parameter is read from the call's JSON payload, so its type is owned and implements `serde::Deserialize`",
    note = "a file is `RpcFile`, `Option<RpcFile>`, `Vec<RpcFile>` or `RpcUpload`; the session is read with `rahti::auth::session()`, not taken as a parameter",
    note = "run: cargo rahti explain RAHTI_RPC_PARAM"
)]
pub trait RpcArgument: DeserializeOwned {}
impl<T: DeserializeOwned> RpcArgument for T {}

/// A type an `#[rpc]` can return: anything Serde writes as JSON.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be returned from an `#[rpc]`",
    label = "add `#[derive(serde::Serialize)]` to `{Self}`",
    note = "an rpc returns a value that implements `serde::Serialize`, a `rahti::Result` of one, or a `TypedRpcStream<T>`",
    note = "run: cargo rahti explain RAHTI_RPC_RETURN"
)]
pub trait RpcReturn: Serialize {}
impl<T: Serialize + ?Sized> RpcReturn for T {}

/// A value on its way back to the browser.
///
/// Generated by `#[rpc]` around whatever the function returned.
pub fn rpc_ok<T: RpcReturn>(value: &T) -> Response {
    match serde_json::to_vec(value) {
        Ok(body) => {
            if super::exact::watching()
                && let Ok(json) = std::str::from_utf8(&body)
            {
                super::exact::notice::<T>("an rpc answers", json);
            }
            let mut res = body.into_response();
            res.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            res.extensions_mut().insert(RpcBody);
            res
        }
        // Reported here rather than at compile time: `Serialize` is satisfied,
        // the value simply cannot be written — a map with non-string keys, a
        // float that is NaN.
        Err(e) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("rahti: the value an rpc returned cannot be written as JSON — {e}."),
        ),
    }
}

/// An `#[rpc]` that returned [`Err`].
///
/// The status is the one the function chose. Expected errors keep their public
/// message; unexpected production failures are redacted before JSON is built.
pub fn rpc_failed(error: Error) -> Response {
    error.record("rpc");
    let development = super::dev::enabled();
    json_error_with_details(
        error.status(),
        error.client_message(development),
        error.client_details(development),
    )
}

/// A name the dispatcher does not know.
pub fn rpc_unknown(name: &str) -> Response {
    json_error(
        StatusCode::NOT_FOUND,
        format!(
            "rahti: no rpc named `{name}` — not on this page, and not on any \
             component.\n  \
             Mark the function `#[rpc]` — the name the client sends is the \
             function's own."
        ),
    )
}

/// Turn a panic inside an rpc into JSON.
///
/// The counterpart of [`panic_response`](super::error::panic_response), which
/// answers with a page. Handed to `CatchPanicLayer::custom` by generated code.
pub fn rpc_panic_response(err: Box<dyn Any + Send + 'static>) -> Response {
    let message = if let Some(s) = err.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = err.downcast_ref::<String>() {
        s.clone()
    } else {
        "panicked".to_string()
    };

    let error = Error::internal(message);
    error.record("rpc-panic");
    json_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        error.client_message(super::dev::enabled()),
    )
}

/// `{"error": "…"}` — the base shape the client reads before it throws.
/// A validation failure also carries its `errors` field beside the summary.
///
/// Shared with `auth.rs`: a call refused for want of a session is refused on
/// the same wire as one refused for want of a token.
/// What a parameter of Rust type `rust` accepts, in JSON's words: the same
/// vocabulary `receivedType` uses, so a caller compares like with like and
/// never reads a compiler path such as `alloc::string::String`.
///
/// An application's own type is named by its last path segment, `Row`, which
/// is the name its declaration and the rpc contract give it. `Option<T>` adds
/// "or null".
pub(crate) fn expected_type(rust: &str) -> String {
    let rust = rust.trim();
    if let Some(inner) = generic_argument(rust, "Option") {
        return format!("{} or null", expected_type(inner));
    }
    if rust.starts_with('[') || rust.starts_with('(') {
        return "array".to_string();
    }
    let base = rust.split('<').next().unwrap_or(rust);
    let base = base
        .rsplit("::")
        .next()
        .unwrap_or(base)
        .trim_start_matches('&');
    match base {
        "String" | "str" | "char" | "Cow" | "Uuid" | "PathBuf" | "Timestamp" | "Zoned" | "Date"
        | "DateTime" | "NaiveDate" | "NaiveDateTime" => "string".to_string(),
        "bool" => "boolean".to_string(),
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" | "i8" | "i16" | "i32" | "i64" | "i128"
        | "isize" | "f32" | "f64" | "Decimal" => "number".to_string(),
        "Vec" | "VecDeque" | "HashSet" | "BTreeSet" | "IndexSet" => "array".to_string(),
        "HashMap" | "BTreeMap" | "IndexMap" | "Map" => "object".to_string(),
        "Value" => "any JSON value".to_string(),
        "Box" | "Arc" | "Rc" => generic_argument(rust, base)
            .map(expected_type)
            .unwrap_or_else(|| base.to_string()),
        other => other.to_string(),
    }
}

/// `T` out of `Name<T>`, when `rust` is that generic.
fn generic_argument<'a>(rust: &'a str, name: &str) -> Option<&'a str> {
    let base = rust.split('<').next()?;
    if base.rsplit("::").next()? != name {
        return None;
    }
    let open = rust.find('<')?;
    rust.strip_suffix('>').map(|inner| &inner[open + 1..])
}

/// The words [`expected_type`] and [`json_kind`] share.
const JSON_KINDS: [&str; 5] = ["string", "number", "boolean", "array", "object"];

/// What kind of JSON a value is, never the value.
fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Why a value the browser sent does not fit the type that reads it, told
/// without the value: an rpc argument, a socket argument or a socket frame.
pub(crate) struct Unfit {
    /// The type, in JSON words: "number", "array or null", "Row".
    pub expected: String,
    /// The kind that arrived, or "missing".
    pub received: &'static str,
    /// `items[1].cost`, or the value's own name.
    pub path: String,
    /// "`items[1].cost`: expected a whole number, received a string".
    pub problem: String,
}

/// Describe a value `T` refused. `None` is a value that was not sent.
pub(crate) fn unfit<T: DeserializeOwned>(name: &str, value: Option<&Value>) -> Unfit {
    let expected = expected_type(std::any::type_name::<T>());
    let received = value.map_or("missing", json_kind);
    let mismatch = value
        .and_then(|value| mismatch::<T>(name, value))
        // Where the value itself is of another kind, the type and the kind
        // that arrived already say it.
        .filter(|found| {
            let kind = expected.trim_end_matches(" or null");
            found.path != name || !JSON_KINDS.contains(&kind) || kind == received
        });
    let (path, problem) = match mismatch {
        Some(found) => (found.path, found.problem),
        None => (
            name.to_string(),
            format!(
                "expected {}, received {}",
                with_article(&expected),
                if value.is_none() { "nothing" } else { received },
            ),
        ),
    };
    Unfit {
        expected,
        received,
        path,
        problem,
    }
}

/// The part of an argument that does not fit the parameter's type.
#[derive(Debug, PartialEq)]
struct Mismatch {
    /// `items[1].cost`, or the argument's own name.
    path: String,
    /// "`items[1].cost`: expected a whole number, received a string".
    problem: String,
}

/// Where in the argument the first value that does not fit is, and what was
/// expected there. Reads the argument a second time, so only a call that is
/// refused pays for it.
///
/// What arrived is told by its kind and never repeated: the answer is logged
/// and shown on pages, and an argument may be private. `None` when the type
/// refuses the value in words of its own, which may hold it.
fn mismatch<T: DeserializeOwned>(name: &str, value: &Value) -> Option<Mismatch> {
    use serde_path_to_error::Segment;
    let error = serde_path_to_error::deserialize::<_, T>(value).err()?;
    let mut path = name.to_string();
    for segment in error.path() {
        match segment {
            Segment::Seq { index } => path.push_str(&format!("[{index}]")),
            Segment::Map { key } if is_name(key) => path.push_str(&format!(".{key}")),
            Segment::Map { .. } => path.push_str(".…"),
            // A variant is Rust's name for the value, not a place in it.
            Segment::Enum { .. } | Segment::Unknown => {}
        }
    }
    let at = |problem: String| Mismatch {
        problem: format!("`{path}`{problem}"),
        path: path.clone(),
    };
    let text = error.inner().to_string();
    if let Some(field) = text
        .strip_prefix("missing field `")
        .and_then(|rest| rest.strip_suffix('`'))
        .filter(|field| is_name(field))
    {
        return Some(at(format!(" has no `{field}`")));
    }
    // What was expected is written in the type; what arrived stands before
    // it and may hold anything, so only its first word is read.
    let expected = &text[text.rfind(", expected ")? + ", expected ".len()..];
    if text.starts_with("unknown variant `") {
        return Some(at(format!(": no such variant, expected {expected}")));
    }
    if text.starts_with("unknown field `") {
        return Some(at(format!(" holds an unknown field, expected {expected}")));
    }
    if text.starts_with("invalid length ") {
        return Some(at(format!(" has the wrong length, expected {expected}")));
    }
    let found = text
        .strip_prefix("invalid type: ")
        .or_else(|| text.strip_prefix("invalid value: "))?;
    let received = match found.split([' ', ',']).next()? {
        "string" | "character" => "a string",
        "integer" if text.starts_with("invalid value") => "a number outside that range",
        "integer" => "a number",
        // JavaScript writes 1e21 for a whole number no integer type holds.
        "floating" if beyond_integers(found) => "a number outside that range",
        "floating" => "a number with a fraction",
        "boolean" => "a boolean",
        "null" | "unit" | "Option" => "null",
        "sequence" => "an array",
        "map" => "an object",
        _ => "another value",
    };
    Some(at(format!(
        ": expected {}, received {received}",
        expected_words(expected)
    )))
}

/// Whether serde's "floating point `1e+21`" is a number past every 64-bit
/// integer.
fn beyond_integers(found: &str) -> bool {
    found
        .split('`')
        .nth(1)
        .and_then(|number| number.parse::<f64>().ok())
        .is_some_and(|number| number.abs() >= 9_223_372_036_854_775_808.0)
}

/// A field name or a map key short and plain enough to repeat.
fn is_name(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// What serde says it expected, in words that fit JSON: `u8` is "a whole
/// number from 0 to 255", and `struct Item` is "an object (`Item`)".
fn expected_words(expected: &str) -> String {
    let range = |least: &str, most: &str| format!("a whole number from {least} to {most}");
    match expected {
        "u8" => range("0", "255"),
        "u16" => range("0", "65535"),
        "u32" => range("0", "4294967295"),
        "i8" => range("-128", "127"),
        "i16" => range("-32768", "32767"),
        "i32" => range("-2147483648", "2147483647"),
        "u64" | "u128" | "usize" => "a whole number, zero or more".to_string(),
        "i64" | "i128" | "isize" => "a whole number".to_string(),
        "f32" | "f64" => "a number".to_string(),
        "a sequence" => "an array".to_string(),
        "a map" => "an object".to_string(),
        other => match other.strip_prefix("struct ") {
            Some(name) => format!("an object (`{name}`)"),
            None => other.to_string(),
        },
    }
}

/// "a string", "an array", "an object", "a `Row`".
fn with_article(kind: &str) -> String {
    match kind {
        "string" | "number" | "boolean" => format!("a {kind}"),
        "array" | "object" => format!("an {kind}"),
        _ if kind.ends_with(" or null") || kind == "any JSON value" => {
            let (head, tail) = kind.split_once(' ').unwrap_or((kind, ""));
            if tail.is_empty() {
                kind.to_string()
            } else if ["string", "number", "boolean", "array", "object"].contains(&head) {
                format!("{} {tail}", with_article(head))
            } else if kind == "any JSON value" {
                kind.to_string()
            } else {
                format!("`{head}` {tail}")
            }
        }
        other => format!("a `{other}`"),
    }
}

pub(crate) fn json_error(status: StatusCode, message: impl std::fmt::Display) -> Response {
    json_error_with_details(status, message, None)
}

fn json_error_with_details(
    status: StatusCode,
    message: impl std::fmt::Display,
    details: Option<&Value>,
) -> Response {
    let mut body = Map::new();
    body.insert("error".to_string(), Value::String(message.to_string()));
    if let Some(Value::Object(fields)) = details {
        for (name, value) in fields {
            if name != "error" && name != "requestId" {
                body.insert(name.clone(), value.clone());
            }
        }
    } else if let Some(details) = details {
        body.insert("details".to_string(), details.clone());
    }
    if let Some(request_id) = super::observability::request_id() {
        body.insert(
            "requestId".to_string(),
            Value::String(request_id.to_string()),
        );
    }
    let mut res = (status, serde_json::to_vec(&body).unwrap_or_default()).into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res.extensions_mut().insert(RpcBody);
    res
}

// ------------------------------------------------------------------ CSRF

/// Hand every page a token the client can read.
///
/// Wired over the whole router by generated code, and only when the app has
/// an `#[rpc]` to protect. The cookie is deliberately not `HttpOnly`: the
/// client has to read it to send it back, and that is the whole mechanism —
/// what an attacker's page cannot do is read a cookie for another origin.
pub fn csrf() -> AroundLayer<Csrf> {
    AroundLayer(Csrf)
}

/// The step behind [`csrf`].
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Csrf;

impl Around for Csrf {
    fn around<S>(&self, req: Request, inner: &mut S) -> Answer
    where
        S: Service<Request, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        S::Future: Send + 'static,
    {
        let secure = !super::dev::enabled();
        let name = cookie_name(req.headers(), secure);
        let existing = cookie(req.headers(), &name).is_some();
        let leftover = secure.then(|| development_cookie(req.headers())).flatten();

        // Refused here, outside the session guard and application
        // middleware, so neither runs for a forged call. This is the one
        // place the token is checked.
        if req.method() == axum::http::Method::POST
            && req.headers().contains_key(FUNCTION_HEADER)
            && let Err(refusal) = check_csrf(req.headers())
        {
            return answered(refusal);
        }

        let caller = super::open_streams::caller(&req);
        let res = inner.call(req);
        Box::pin(async move {
            let mut res = res.await?;
            if let Some(caller) = caller {
                res = super::open_streams::counted(caller, res);
            }

            // Only on a page. A stylesheet or a JSON answer is not where a
            // session starts, and re-issuing on every request would race the
            // calls in flight.
            if (existing && leftover.is_none()) || res.extensions().get::<PageBody>().is_none() {
                return Ok(res);
            }
            if let Some(gone) = leftover
                && let Ok(value) = HeaderValue::from_str(&format!("{gone}=; Path=/; Max-Age=0"))
            {
                res.headers_mut().append(header::SET_COOKIE, value);
            }
            if existing {
                return Ok(res);
            }

            let Some(token) = new_token() else {
                return Ok(res);
            };

            // `SameSite=Lax` still sends the cookie on the top-level
            // navigation that renders the page, which is when the client
            // needs to read it.
            let cookie = csrf_cookie_line(&name, &token, secure);
            if let Ok(value) = HeaderValue::try_from(cookie) {
                res.headers_mut().append(header::SET_COOKIE, value);
            }
            Ok(res)
        })
    }
}

/// The token cookie. Readable by script on purpose, and `Secure` outside
/// development under the same condition as the session cookie.
fn csrf_cookie_line(name: &str, token: &str, secure: bool) -> String {
    const ATTRIBUTES: &str = "; Path=/; SameSite=Lax";
    const SECURE: &str = "; Secure";
    // Exactly its size, which is what lets it become the header's value
    // without being copied.
    let secured = if secure { SECURE.len() } else { 0 };
    let mut line = String::with_capacity(name.len() + 1 + token.len() + ATTRIBUTES.len() + secured);
    line.push_str(name);
    line.push('=');
    line.push_str(token);
    line.push_str(ATTRIBUTES);
    if secure {
        line.push_str(SECURE);
    }
    line
}

/// Refuse a call whose header and cookie do not agree.
///
/// The refusal is the response to send, as in [`RpcCall::arg`].
#[allow(clippy::result_large_err)]
fn check_csrf(headers: &HeaderMap) -> Result<(), Response> {
    let name = cookie_name(headers, !super::dev::enabled());
    let sent = header_str(headers, CSRF_HEADER).unwrap_or("");
    let held = cookie(headers, &name).unwrap_or("");

    if !held.is_empty() && sent == held {
        return Ok(());
    }

    // 403 is what the client turns into "Permission denied", which is the
    // truthful thing to show: the call was refused, not the function.
    Err(json_error(
        StatusCode::FORBIDDEN,
        "rahti: this call carried no valid CSRF token.\n  \
         The token is set on the page it is called from — load the page first, \
         and send its CSRF cookie back in `X-CSRF-Token`.",
    ))
}

/// The cookie name for this request.
///
/// Outside development it is the fixed [`HOST_CSRF_COOKIE`]. In development
/// it follows the port the page was served on, which the client reads from
/// its own address — otherwise two apps on `localhost` would share a token.
fn cookie_name(headers: &HeaderMap, secure: bool) -> Cow<'static, str> {
    if secure {
        return Cow::Borrowed(HOST_CSRF_COOKIE);
    }
    match header_str(headers, header::HOST.as_str())
        .and_then(|host| host.rsplit_once(':'))
        .map(|(_, port)| port)
        .filter(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
    {
        Some(port) => Cow::Owned(format!("{CSRF_COOKIE}_{port}")),
        None => Cow::Borrowed(CSRF_COOKIE),
    }
}

/// The development token this browser still holds for this address, if any.
///
/// The client reads that name first on a plain-HTTP page, since a `__Host-`
/// cookie there may be another port's. Running the release build on the port
/// development used would then have every call refused, so a page served
/// outside development expires it.
fn development_cookie(headers: &HeaderMap) -> Option<Cow<'static, str>> {
    let held = header_str(headers, header::COOKIE.as_str())?;
    if !held
        .split(';')
        .any(|pair| pair.trim_start().starts_with(CSRF_COOKIE))
    {
        return None;
    }
    let name = cookie_name(headers, false);
    cookie(headers, &name).is_some().then_some(name)
}

/// 128 bits of hex, or `None` if the OS would not say.
///
/// A guessable token is not a CSRF defence, so this asks the operating system
/// rather than the clock. Failing is close to impossible and not worth
/// killing the server over: the call it protects is refused instead.
fn new_token() -> Option<String> {
    let mut bytes = [0u8; 16];
    if let Err(e) = getrandom::fill(&mut bytes) {
        super::dev::record_server(
            "error",
            "csrf",
            &format!("rahti: cannot read random bytes for a CSRF token — {e}"),
        );
        return None;
    }

    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit((byte >> 4) as u32, 16)?);
        out.push(char::from_digit((byte & 0x0f) as u32, 16)?);
    }
    Some(out)
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

/// One cookie out of the `Cookie` header, by name.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    header_str(headers, header::COOKIE.as_str())?
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}
