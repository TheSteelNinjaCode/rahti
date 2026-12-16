//! Development-only browser session handoff.
//!
//! When a coding agent needs to visit or visually inspect a protected route on
//! the local development server, it cannot read the user's browser cookies and
//! should never ask the user to paste credentials into chat. Instead:
//!
//! 1. Local tooling holding `.rahti/dev-server.json`'s token requests a
//!    temporary session handoff (`POST /__rahti/dev/session/request`).
//! 2. The dev server broadcasts the pending request over `/__rahti/dev` SSE to
//!    open browser tabs (and exposes a fallback approval page at
//!    `/__rahti/dev/session/approve/{id}`).
//! 3. The user clicks "Share session" in their own signed-in browser tab. The
//!    browser sends its `HttpOnly` session cookie automatically on the
//!    same-origin `POST /__rahti/dev/session/respond`.
//! 4. The server verifies the cookie via [`crate::auth::verified_cookie`] and
//!    keeps it in memory only for a short TTL (15 minutes, or until revoked or
//!    the server restarts). The cookie value is never returned to tooling,
//!    printed, or logged.
//! 5. Tooling mints a single-use, 30-second redeem token
//!    (`POST /__rahti/dev/session/mint`), and its local headless browser opens
//!    `/__rahti/dev/session/redeem?token=…` to receive the `HttpOnly` cookie
//!    directly from the dev server.

use std::sync::Mutex;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use super::{Signal, authorized, now_millis};

pub(super) const STATUS_PATH: &str = "/__rahti/dev/session";
pub(super) const REQUEST_PATH: &str = "/__rahti/dev/session/request";
pub(super) const MINT_PATH: &str = "/__rahti/dev/session/mint";
pub(super) const REVOKE_PATH: &str = "/__rahti/dev/session/revoke";
pub(super) const APPROVE_PAGE_PATH: &str = "/__rahti/dev/session/approve/{id}";
pub(super) const RESPOND_PATH: &str = "/__rahti/dev/session/respond";
pub(super) const REDEEM_PATH: &str = "/__rahti/dev/session/redeem";

/// How long a pending browser approval prompt stays open.
const REQUEST_TTL: Duration = Duration::from_secs(120);
/// How long an approved browser session grant stays active in server memory.
const GRANT_TTL: Duration = Duration::from_secs(15 * 60);
/// How long a single-use redeem token stays valid for the headless browser.
const REDEEM_TTL: Duration = Duration::from_secs(30);
/// How long a recent decision is remembered so a polling CLI sees "denied".
const DECISION_TTL: Duration = Duration::from_secs(60);
/// Maximum number of requested paths kept on a prompt.
const MAX_PATHS: usize = 20;
/// Maximum size of a session control request body.
const MAX_BODY: usize = 16 * 1024;
/// Unambiguous characters for the human-readable verification code.
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

static STATE: Mutex<SessionState> = Mutex::new(SessionState::new());

struct SessionState {
    pending: Option<PendingRequest>,
    grant: Option<ActiveGrant>,
    redeem_tokens: Vec<RedeemToken>,
    last_decision: Option<DecisionRecord>,
}

impl SessionState {
    const fn new() -> Self {
        Self {
            pending: None,
            grant: None,
            redeem_tokens: Vec::new(),
            last_decision: None,
        }
    }

    fn prune(&mut self, now: u128) {
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.expires_at_ms <= now)
        {
            self.pending = None;
        }
        if self.grant.as_ref().is_some_and(|g| g.expires_at_ms <= now) {
            self.grant = None;
        }
        self.redeem_tokens.retain(|t| t.expires_at_ms > now);
        if self
            .last_decision
            .as_ref()
            .is_some_and(|d| d.expires_at_ms <= now)
        {
            self.last_decision = None;
        }
    }
}

#[derive(Clone)]
struct PendingRequest {
    id: String,
    code: String,
    paths: Vec<String>,
    expires_at_ms: u128,
}

struct ActiveGrant {
    cookie_name: String,
    cookie_value: String,
    cookie_expires: u64,
    expires_at_ms: u128,
    paths: Vec<String>,
}

struct RedeemToken {
    token: String,
    expires_at_ms: u128,
}

#[derive(Clone)]
struct DecisionRecord {
    id: String,
    decision: &'static str,
    expires_at_ms: u128,
}

/// Summary included in `/__rahti/dev/status`. Never exposes any cookie value.
pub(super) fn summary() -> Value {
    let now = now_millis();
    let Ok(mut state) = STATE.lock() else {
        return json!({ "active": false });
    };
    state.prune(now);
    match &state.grant {
        Some(grant) => json!({
            "active": true,
            "expiresAtMs": grant.expires_at_ms,
            "paths": grant.paths,
        }),
        None => json!({ "active": false }),
    }
}

/// Event payload pushed over `/__rahti/dev` SSE for `event: session`.
pub(super) fn sse_data() -> String {
    let now = now_millis();
    let Ok(mut state) = STATE.lock() else {
        return json!({ "state": "idle" }).to_string();
    };
    state.prune(now);
    if let Some(pending) = &state.pending {
        return json!({
            "state": "pending",
            "id": pending.id,
            "code": pending.code,
            "paths": pending.paths,
            "expiresAtMs": pending.expires_at_ms,
        })
        .to_string();
    }
    if let Some(grant) = &state.grant {
        return json!({
            "state": "active",
            "expiresAtMs": grant.expires_at_ms,
            "paths": grant.paths,
        })
        .to_string();
    }
    json!({ "state": "idle" }).to_string()
}

/// Initial SSE payload when a tab connects, only when there is something to show.
pub(super) fn initial_sse_data() -> Option<String> {
    let now = now_millis();
    let Ok(mut state) = STATE.lock() else {
        return None;
    };
    state.prune(now);
    (state.pending.is_some() || state.grant.is_some()).then(|| {
        drop(state);
        sse_data()
    })
}

/// `GET /__rahti/dev/session` — current handoff status for local tooling.
pub(super) async fn status(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let now = now_millis();
    let Ok(mut state) = STATE.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    state.prune(now);
    let pending = state.pending.as_ref().map(|p| {
        json!({
            "id": p.id,
            "code": p.code,
            "paths": p.paths,
            "expiresAtMs": p.expires_at_ms,
            "approvePath": format!("/__rahti/dev/session/approve/{}", p.id),
        })
    });
    let last_decision = state.last_decision.as_ref().map(|d| {
        json!({
            "id": d.id,
            "decision": d.decision,
        })
    });
    let active = state.grant.is_some();
    let expires_at_ms = state.grant.as_ref().map(|g| g.expires_at_ms);
    let mut res = Json(json!({
        "active": active,
        "expiresAtMs": expires_at_ms,
        "pending": pending,
        "lastDecision": last_decision,
    }))
    .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// `POST /__rahti/dev/session/request` — create a pending approval prompt and
/// broadcast it to all open browser tabs.
pub(super) async fn request(
    tx: broadcast::Sender<Signal>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if body.len() > MAX_BODY {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let paths: Vec<String> = if body.is_empty() {
        Vec::new()
    } else {
        let Ok(parsed) = serde_json::from_slice::<Value>(&body) else {
            return (StatusCode::BAD_REQUEST, "rahti dev: expected JSON body").into_response();
        };
        parsed["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|p| p.starts_with('/') && p.len() <= 256)
            .take(MAX_PATHS)
            .map(str::to_string)
            .collect()
    };

    let now = now_millis();
    let pending = PendingRequest {
        id: random_hex(16),
        code: random_code(),
        paths,
        expires_at_ms: now + REQUEST_TTL.as_millis(),
    };
    let approve_path = format!("/__rahti/dev/session/approve/{}", pending.id);
    let response_body = json!({
        "id": pending.id,
        "code": pending.code,
        "paths": pending.paths,
        "expiresAtMs": pending.expires_at_ms,
        "approvePath": approve_path,
    });

    if let Ok(mut state) = STATE.lock() {
        state.prune(now);
        state.pending = Some(pending);
        state.last_decision = None;
    }
    let _ = tx.send(Signal::Session);

    let mut res = Json(response_body).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// `POST /__rahti/dev/session/mint` — mint a single-use, short-lived redeem
/// path for the local headless browser. Never returns the session cookie.
pub(super) async fn mint(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let now = now_millis();
    let Ok(mut state) = STATE.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    state.prune(now);
    if state.grant.is_none() {
        return (
            StatusCode::CONFLICT,
            "rahti dev: no approved browser session is active",
        )
            .into_response();
    }
    let token = random_hex(32);
    let expires_at_ms = now + REDEEM_TTL.as_millis();
    state.redeem_tokens.push(RedeemToken {
        token: token.clone(),
        expires_at_ms,
    });
    let mut res = Json(json!({
        "redeemPath": format!("{REDEEM_PATH}?token={token}"),
        "expiresAtMs": expires_at_ms,
    }))
    .into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// `POST /__rahti/dev/session/revoke` — revoke any active grant or pending
/// prompt. Callable by either local tooling (`x-rahti-dev-token`) or a
/// same-origin browser tab.
pub(super) async fn revoke(tx: broadcast::Sender<Signal>, headers: HeaderMap) -> Response {
    if !authorized(&headers) && !same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Ok(mut state) = STATE.lock() {
        state.pending = None;
        state.grant = None;
        state.redeem_tokens.clear();
        state.last_decision = None;
    }
    let _ = tx.send(Signal::Session);
    StatusCode::NO_CONTENT.into_response()
}

/// `GET /__rahti/dev/session/approve/{id}` — fallback HTML approval page when
/// the user had no dev tab open. Uses plain forms and zero inline `<script>`.
pub(super) async fn approve_page(AxumPath(id): AxumPath<String>, headers: HeaderMap) -> Response {
    let now = now_millis();
    let pending = STATE.lock().ok().and_then(|mut state| {
        state.prune(now);
        state.pending.clone().filter(|p| p.id == id)
    });
    let Some(pending) = pending else {
        return html_response(
            StatusCode::NOT_FOUND,
            "Request expired",
            "<p>This session approval request does not exist or has expired. \
             Ask the agent to request access again if it still needs it.</p>",
        );
    };

    let signed_in = crate::auth::verified_cookie(&headers).await.is_some();
    let paths_html = if pending.paths.is_empty() {
        "<em>protected routes</em>".to_string()
    } else {
        pending
            .paths
            .iter()
            .map(|p| format!("<code>{}</code>", escape_html(p)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let code = escape_html(&pending.code);
    let escaped_id = escape_html(&pending.id);

    let body = if signed_in {
        format!(
            "<p>A local <code>cargo rahti</code> command asked to reuse your current \
             development session for {paths_html}.</p>\
             <p>Verification code: <strong><code>{code}</code></strong></p>\
             <p>Approving shares your local dev session cookie in server memory for 15 minutes \
             (or until you revoke it or restart the server). The cookie is never printed, logged, \
             or shown to the agent.</p>\
             <div style=\"display:flex;gap:12px;margin-top:20px\">\
               <form method=\"post\" action=\"{RESPOND_PATH}\">\
                 <input type=\"hidden\" name=\"id\" value=\"{escaped_id}\">\
                 <input type=\"hidden\" name=\"decision\" value=\"approve\">\
                 <button type=\"submit\" style=\"padding:8px 16px;background:#111827;color:#fff;border:0;border-radius:6px;cursor:pointer;font-weight:600\">Share session</button>\
               </form>\
               <form method=\"post\" action=\"{RESPOND_PATH}\">\
                 <input type=\"hidden\" name=\"id\" value=\"{escaped_id}\">\
                 <input type=\"hidden\" name=\"decision\" value=\"deny\">\
                 <button type=\"submit\" style=\"padding:8px 16px;background:#fff;color:#111827;border:1px solid #d1d5db;border-radius:6px;cursor:pointer\">Deny</button>\
               </form>\
             </div>"
        )
    } else {
        let signin = escape_html(&crate::auth::settings().signin);
        format!(
            "<p>Verification code: <strong><code>{code}</code></strong> (for {paths_html})</p>\
             <p>This browser is not currently signed in. Sign in at \
             <a href=\"{signin}\">{signin}</a> first, then refresh this page to share your session.</p>"
        )
    };

    html_response(StatusCode::OK, "Share local dev session?", &body)
}

/// `POST /__rahti/dev/session/respond` — approve or deny a pending request
/// from the user's own browser tab.
pub(super) async fn respond(
    tx: broadcast::Sender<Signal>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !same_origin(&headers) {
        return (
            StatusCode::FORBIDDEN,
            "rahti dev: session approval must come from the same origin",
        )
            .into_response();
    }
    if body.len() > MAX_BODY {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }

    let wants_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.contains("application/json"));

    let (id, decision) = if wants_json {
        let Ok(parsed) = serde_json::from_slice::<Value>(&body) else {
            return (StatusCode::BAD_REQUEST, "rahti dev: invalid JSON").into_response();
        };
        let id = parsed["id"].as_str().unwrap_or_default().to_string();
        let decision = parsed["decision"].as_str().unwrap_or_default().to_string();
        (id, decision)
    } else {
        parse_form(&body)
    };

    if id.is_empty() || !matches!(decision.as_str(), "approve" | "deny") {
        return (StatusCode::BAD_REQUEST, "rahti dev: missing id or decision").into_response();
    }

    let now = now_millis();
    let pending = STATE.lock().ok().and_then(|mut state| {
        state.prune(now);
        state.pending.clone().filter(|p| p.id == id)
    });
    let Some(pending) = pending else {
        return if wants_json {
            (
                StatusCode::GONE,
                Json(json!({ "error": "This approval request has expired." })),
            )
                .into_response()
        } else {
            html_response(
                StatusCode::GONE,
                "Request expired",
                "<p>This session approval request has expired.</p>",
            )
        };
    };

    if decision == "deny" {
        if let Ok(mut state) = STATE.lock() {
            state.pending = None;
            state.last_decision = Some(DecisionRecord {
                id: pending.id,
                decision: "denied",
                expires_at_ms: now + DECISION_TTL.as_millis(),
            });
        }
        let _ = tx.send(Signal::Session);
        return if wants_json {
            Json(json!({ "status": "denied" })).into_response()
        } else {
            html_response(
                StatusCode::OK,
                "Session request denied",
                "<p>The agent's request was denied. You can close this tab.</p>",
            )
        };
    }

    // Approve: verify the browser's real HttpOnly session cookie on the server.
    let Some((cookie_name, cookie_value, cookie_expires)) =
        crate::auth::verified_cookie(&headers).await
    else {
        let message = "This browser tab is not signed in. Sign in first, then click Share session.";
        return if wants_json {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": message }))).into_response()
        } else {
            html_response(
                StatusCode::BAD_REQUEST,
                "Not signed in",
                &format!("<p>{}</p>", escape_html(message)),
            )
        };
    };

    let grant_deadline = now + GRANT_TTL.as_millis();
    let cookie_deadline = u128::from(cookie_expires) * 1000;
    let expires_at_ms = grant_deadline.min(cookie_deadline);

    if let Ok(mut state) = STATE.lock() {
        state.prune(now);
        state.pending = None;
        state.grant = Some(ActiveGrant {
            cookie_name,
            cookie_value,
            cookie_expires,
            expires_at_ms,
            paths: pending.paths,
        });
        state.last_decision = Some(DecisionRecord {
            id: pending.id,
            decision: "approved",
            expires_at_ms: now + DECISION_TTL.as_millis(),
        });
    }
    let _ = tx.send(Signal::Session);

    if wants_json {
        Json(json!({ "status": "approved", "expiresAtMs": expires_at_ms })).into_response()
    } else {
        html_response(
            StatusCode::OK,
            "Session shared",
            "<p>Your local dev session is now shared for up to 15 minutes. \
             You can close this tab or revoke access at any time from any open dev page.</p>",
        )
    }
}

#[derive(Deserialize)]
pub(super) struct RedeemQuery {
    token: Option<String>,
}

/// `GET /__rahti/dev/session/redeem?token=…` — redeem a single-use token from
/// a local headless browser to receive the approved `HttpOnly` session cookie.
pub(super) async fn redeem(headers: HeaderMap, Query(query): Query<RedeemQuery>) -> Response {
    if !is_local_host(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(token) = query.token.filter(|t| !t.is_empty()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let now = now_millis();
    let cookie = {
        let Ok(mut state) = STATE.lock() else {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        state.prune(now);
        let Some(index) = state
            .redeem_tokens
            .iter()
            .position(|entry| constant_time_eq(entry.token.as_bytes(), token.as_bytes()))
        else {
            return StatusCode::FORBIDDEN.into_response();
        };
        // Single-use: consume immediately.
        state.redeem_tokens.remove(index);
        let Some(grant) = &state.grant else {
            return StatusCode::FORBIDDEN.into_response();
        };
        let grant_expires_secs = (grant.expires_at_ms / 1000) as u64;
        let capped_expires = grant.cookie_expires.min(grant_expires_secs);
        crate::auth::session_cookie_line(&grant.cookie_name, &grant.cookie_value, capped_expires)
    };

    let mut res = (StatusCode::OK, "ok").into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        res.headers_mut().append(header::SET_COOKIE, value);
    }
    res
}

fn same_origin(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())
        && site != "same-origin"
    {
        return false;
    }
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
            return false;
        };
        let origin_host = origin
            .split_once("://")
            .map(|(_, rest)| rest.split('/').next().unwrap_or_default())
            .unwrap_or_default();
        return origin_host.eq_ignore_ascii_case(host);
    }
    // Require at least `Sec-Fetch-Site: same-origin` when `Origin` is absent.
    headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) == Some("same-origin")
}

fn is_local_host(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    }
    .to_ascii_lowercase();
    name == "127.0.0.1" || name == "::1" || name == "localhost" || name.ends_with(".localhost")
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn random_hex(len: usize) -> String {
    let mut bytes = vec![0_u8; len];
    getrandom::fill(&mut bytes).expect("the operating system's random source");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_code() -> String {
    let mut bytes = [0_u8; 6];
    getrandom::fill(&mut bytes).expect("the operating system's random source");
    let chars: Vec<char> = bytes
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(*b) % CODE_ALPHABET.len()] as char)
        .collect();
    format!(
        "{}{}{}-{}{}{}",
        chars[0], chars[1], chars[2], chars[3], chars[4], chars[5]
    )
}

fn parse_form(body: &[u8]) -> (String, String) {
    let text = std::str::from_utf8(body).unwrap_or_default();
    let mut id = String::new();
    let mut decision = String::new();
    for pair in text.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "id" => id = v.to_string(),
            "decision" => decision = v.to_string(),
            _ => {}
        }
    }
    (id, decision)
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn html_response(status: StatusCode, title: &str, body_html: &str) -> Response {
    let doc = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <title>{title} — Rahti Dev</title></head>\
         <body style=\"font-family:system-ui,-apple-system,sans-serif;max-width:520px;margin:48px auto;padding:0 20px;color:#111827;line-height:1.5\">\
         <h1 style=\"font-size:20px;margin-bottom:12px\">{title}</h1>\
         {body_html}\
         </body></html>",
        title = escape_html(title),
    );
    let mut res = (status, Html(doc)).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// Reset state between unit tests.
#[cfg(test)]
pub(super) fn reset_for_tests() {
    if let Ok(mut state) = STATE.lock() {
        state.pending = None;
        state.grant = None;
        state.redeem_tokens.clear();
        state.last_decision = None;
    }
}
