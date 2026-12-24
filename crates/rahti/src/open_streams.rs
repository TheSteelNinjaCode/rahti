//! Streams that leave a page no connection to call on.
//!
//! A browser opens six connections to one address over HTTP/1.1, shared by
//! all its tabs, and a streamed rpc keeps one for as long as it runs. Past
//! that every other call waits, with no error on either side. A development
//! server counts what each browser holds open and says so in `cargo rahti
//! status` (`note[open-streams]`); a release build holds none of this.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, header};
use axum::response::Response;
use tokio_stream::StreamExt;

#[cfg(test)]
#[path = "tests/open_streams.rs"]
mod tests;

/// The connections a browser opens to one address over HTTP/1.1.
const CONNECTIONS: usize = 6;

/// How long they have to stay open. A page that reloads opens its streams
/// before the server learns that the last ones are gone.
const HELD: Duration = Duration::from_secs(2);

/// The page each open stream belongs to, by browser.
static OPEN: Mutex<BTreeMap<String, Vec<String>>> = Mutex::new(BTreeMap::new());

fn open() -> MutexGuard<'static, BTreeMap<String, Vec<String>>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The browser that calls an rpc, and the page it calls from.
pub(crate) struct Caller {
    browser: String,
    page: String,
}

/// Whether a browser sent this. A tool that calls an rpc opens as many
/// connections as it likes and says nothing about a page.
pub(crate) fn from_browser(headers: &HeaderMap) -> bool {
    headers.contains_key("sec-fetch-mode")
}

/// Who calls, for an rpc a browser calls while a development server records.
pub(crate) fn caller(request: &Request) -> Option<Caller> {
    let headers = request.headers();
    if !cfg!(debug_assertions)
        || !headers.contains_key(crate::rate_limit::RPC_HEADER)
        || !from_browser(headers)
        || !crate::dev::recording()
    {
        return None;
    }
    let browser = headers.get(header::USER_AGENT)?.to_str().ok()?;
    Some(Caller {
        browser: browser.to_string(),
        page: request.uri().path().to_string(),
    })
}

/// Count `response` for as long as it is open, when it is a stream.
pub(crate) fn counted(caller: Caller, response: Response) -> Response {
    let stream = response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|kind| kind.as_bytes().starts_with(b"text/event-stream"));
    if !stream {
        return response;
    }
    let held = {
        let mut open = open();
        let pages = open.entry(caller.browser.clone()).or_default();
        pages.push(caller.page.clone());
        pages.len()
    };
    if held >= CONNECTIONS - 1 {
        let browser = caller.browser.clone();
        tokio::spawn(async move {
            tokio::time::sleep(HELD).await;
            report(&browser);
        });
    }
    let counted = Counted(caller);
    response.map(|body| {
        Body::from_stream(body.into_data_stream().map(move |piece| {
            let _held = &counted;
            piece
        }))
    })
}

/// Write down each page of `browser` that still holds a stream, once, when
/// together they leave one connection or none.
fn report(browser: &str) {
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let pages = match open().get(browser) {
        Some(pages) if pages.len() >= CONNECTIONS - 1 => pages.clone(),
        _ => return,
    };
    for page in &pages {
        {
            let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
            if said.contains(page) {
                continue;
            }
            said.push(page.clone());
        }
        let held = pages.iter().filter(|other| *other == page).count();
        crate::dev::record_open_streams(page, held);
    }
}

/// One stream that is open, until it is dropped.
struct Counted(Caller);

impl Drop for Counted {
    fn drop(&mut self) {
        let mut open = open();
        let Some(pages) = open.get_mut(&self.0.browser) else {
            return;
        };
        if let Some(at) = pages.iter().position(|page| *page == self.0.page) {
            pages.swap_remove(at);
        }
        if pages.is_empty() {
            open.remove(&self.0.browser);
        }
    }
}
