//! One temporary browser tab, never the application's production runtime.
use super::Browser;
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

#[derive(Default)]
pub(super) struct Trace {
    documents: Vec<Value>,
    missed: usize,
}
impl Trace {
    pub(super) fn install(browser: &mut Browser, base: &str) -> Result<Self, String> {
        let source = format!("{}({});", include_str!("trace.js").trim(), json!(base));
        browser.command(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source":source}),
            true,
        )?;
        Ok(Self::default())
    }

    // A full navigation discards the old JS realm. Retain the latest
    // snapshot of each document, including evidence before a failing step.
    pub(super) fn capture(&mut self, browser: &mut Browser, step: usize, timeout: Duration) {
        let script = format!("globalThis[Symbol.for('rahti.trace')]?.snapshot({step})");
        let Ok(snapshot) = browser.evaluate(&script, timeout.min(Duration::from_secs(2))) else {
            self.missed += 1;
            return;
        };
        if !snapshot["document"].is_number() {
            self.missed += 1;
        } else if let Some(last) = self
            .documents
            .last_mut()
            .filter(|d| d["document"] == snapshot["document"])
        {
            *last = snapshot;
        } else if self.documents.len() < 12 {
            self.documents.push(snapshot);
        } else {
            self.missed += 1;
        }
    }

    pub(super) fn report(self, manifest: &Value) -> Value {
        let mut observed = BTreeSet::new();
        for doc in &self.documents {
            for event in doc["events"].as_array().into_iter().flatten() {
                observed.insert((event["kind"].as_str(), event["id"].as_str()));
            }
        }
        let socket_names: BTreeSet<_> = self
            .documents
            .iter()
            .flat_map(|d| d["sockets"].as_array().into_iter().flatten())
            .filter_map(|s| s["name"].as_str())
            .collect();
        let socket_sites: Vec<_> = manifest["sockets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["name"].as_str().is_some_and(|n| socket_names.contains(n)))
            .map(|s| {
                let name=s["name"].as_str().unwrap();
                json!({"name":name,"file":s["file"],"line":manifest["context"]["sockets"][name]["line"]})
            })
            .collect();
        let mut sites = vec![];
        for (file, info) in manifest["context"]["files"]
            .as_object()
            .into_iter()
            .flatten()
        {
            for site in info["traceSites"].as_array().into_iter().flatten() {
                if observed.contains(&(site["kind"].as_str(), site["id"].as_str())) {
                    let mut found = site.clone();
                    found["file"] = json!(file);
                    if info["definitions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|d| d["name"].is_string() && d["name"] == site["function"])
                    {
                        found["component"] = site["function"].clone();
                    }
                    sites.push(found);
                }
            }
        }
        json!({"documents":self.documents,"sourceCandidates":sites,"socketCandidates":socket_sites,"missedSnapshots":self.missed,
            "correlation":"First observed script after RPC response headers in this document. Timing alone cannot establish causality."})
    }
}

#[cfg(test)]
pub(super) fn test_report() -> Value {
    let entry = json!({"kind":"scripts","id":"id","function":"Card"});
    let trace = Trace {
        documents: vec![json!({"events":[entry],"sockets":[{"name":"echo"}]})],
        missed: 0,
    };
    trace.report(&json!({"sockets":[{"name":"echo","file":"page.rs"},{"name":"unrelated"}],"context":{"sockets":{"echo":{"line":42}},"files":{
        "page.rs":{"definitions":[{"name":"Card"}],"traceSites":[entry,{"kind":"handlers","id":"id","function":"unrelated"}]},
        "other.rs":{"traceSites":[entry]}}}}))
}
