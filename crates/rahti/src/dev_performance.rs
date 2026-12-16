//! Bounded development evidence, grouped only by manifest page and request mode.
//! Nothing from the concrete URL or the response body goes into the report.
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use axum::response::Response;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(crate) struct Document {
    pub assembly: Duration,
    pub bytes: usize,
}

#[derive(Default)]
struct Window {
    first: Vec<u64>,
    recent: VecDeque<u64>,
    count: u64,
    document: Option<Document>,
    cache: Option<&'static str>,
}

type Windows = BTreeMap<(&'static str, bool), Window>;
static PAGES: Mutex<Windows> = Mutex::new(BTreeMap::new());
const MAX_WINDOWS: usize = 256;
const SAMPLES: usize = 5;

impl Window {
    fn push(&mut self, elapsed: Duration, document: Option<Document>, cache: Option<&'static str>) {
        let us = elapsed.as_micros() as u64;
        self.count += 1;
        if self.first.len() < SAMPLES {
            self.first.push(us);
        }
        if self.recent.len() == SAMPLES {
            self.recent.pop_front();
        }
        self.recent.push_back(us);
        self.document = document;
        self.cache = cache;
    }

    fn summary(&self, route: &str, navigation: bool) -> Value {
        let median = |mut values: Vec<u64>| {
            values.sort_unstable();
            let mid = values.len() / 2;
            (values[mid] as f64 + values[(values.len() - 1) / 2] as f64) / 2000.0
        };
        json!({
            "route":route, "mode":if navigation {"navigation"} else {"document"},
            "requests": self.count, "lastMs":self.recent.back().map(|us| *us as f64 / 1000.0),
            "medianMs":median(self.recent.iter().copied().collect()),
            "baselineMs":(self.count >= 2*SAMPLES as u64).then(|| median(self.first.clone())),
            "lastAssemblyMs":self.document.map(|d| d.assembly.as_micros() as f64 / 1000.0),
            "lastBytes":self.document.map(|d| d.bytes), "lastPageCache":self.cache,
        })
    }
}

pub(super) fn clear() {
    if let Ok(mut pages) = PAGES.lock() {
        pages.clear();
    }
}

pub(super) fn report() -> Vec<Value> {
    PAGES
        .lock()
        .map(|pages| {
            pages
                .iter()
                .map(|(&(route, nav), window)| window.summary(route, nav))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn record<B>(path: &str, navigation: bool, elapsed: Duration, response: &Response<B>) {
    let document = response.extensions().get::<Document>().copied();
    let cache = match response
        .headers()
        .get(crate::cache::CACHE_HEADER)
        .map(|v| v.as_bytes())
    {
        Some(b"HIT") => Some("HIT"),
        Some(b"MISS") => Some("MISS"),
        Some(b"BYPASS") => Some("BYPASS"),
        _ => None,
    };
    if document.is_none() && cache != Some("HIT") {
        return;
    }
    if let Some((pattern, _)) = super::written().page(path)
        && pattern.len() <= 512
        && let Ok(mut pages) = PAGES.lock()
    {
        let key = (pattern.as_str(), navigation);
        if pages.len() < MAX_WINDOWS || pages.contains_key(&key) {
            pages.entry(key).or_default().push(elapsed, document, cache);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_windows_compare_disjoint_samples_and_forget_render_cost_on_hits() {
        let mut data = Window::default();
        for ms in [90, 10, 80, 30, 20, 800, 600, 700, 500] {
            data.push(
                Duration::from_millis(ms),
                Some(Document {
                    assembly: Duration::from_micros(420),
                    bytes: 54,
                }),
                None,
            );
        }
        let before = data.summary("/items/{id}", true);
        assert_eq!(before["lastAssemblyMs"], 0.42);
        assert_eq!(before["lastBytes"], 54);
        assert!(before["baselineMs"].is_null());
        data.push(Duration::from_millis(400), None, Some("HIT"));
        let after = data.summary("/items/{id}", true);
        assert_eq!(after["baselineMs"], 30.0);
        assert_eq!(after["medianMs"], 600.0);
        assert_eq!(after["lastMs"], 400.0);
        assert_eq!(after["mode"], "navigation");
        assert_eq!(after["lastPageCache"], "HIT");
        assert!(after["lastAssemblyMs"].is_null() && after["lastBytes"].is_null());
    }
}
