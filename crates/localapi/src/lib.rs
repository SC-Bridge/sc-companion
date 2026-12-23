//! The companion's local API: how other apps on this PC (SC-HUD, a future
//! Steam Deck app) read game state without talking to the game themselves.
//! The same routes and JSON as the Go build's `internal/localapi`:
//!
//! - `GET /v1/snapshot`: the latest telemetry, flattened.
//! - `GET /v1/events?types=a,b&since=<RFC3339>&limit=n`: stored events,
//!   newest first; the last 15 minutes and at most 200 by default.
//! - `GET /v1/actions`, `POST /v1/actions/trigger`: the game's actions.
//! - `POST /v1/actions/arm`: a 10-second, single-use token that the
//!   hazardous actions (self-destruct, eject and so on) need. Refused unless
//!   `local_api_hazardous_actions_enabled` is on.
//! - `GET /v1/live`: a WebSocket of every event and state update.
//!
//! It listens on 127.0.0.1 only and has no sign-in. One addition over the
//! Go build until its PR 14: requests must name this PC in `Host`, and a
//! request from a web page must come from a page on this PC or from SC
//! Bridge's own site, which SC-HUD shows inside the game. Without that, any
//! website open in a browser could trigger ordinary game actions, and a
//! website using DNS rebinding could read everything.

mod actions;
mod live;

pub use actions::Actions;
pub use live::Live;

use axum::body::Bytes;
use axum::extract::{Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use companion_core::store::{StoredEvent, Store};
use serde::Serialize;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use telemetry::Snapshot;
use tokio::net::TcpListener;
use tokio::sync::watch;

/// The window `/v1/events` covers when no `since` is given.
const DEFAULT_EVENTS_WINDOW: chrono::Duration = chrono::Duration::minutes(15);
const DEFAULT_EVENTS_LIMIT: usize = 200;

#[derive(Debug, Clone)]
pub struct Config {
    pub enabled: bool,
    pub port: u16,
    pub hazardous_actions_enabled: bool,
}

/// What the API reads from. Anything missing gives an empty answer or
/// "not connected", never an error page.
pub struct Deps<A> {
    pub snapshot: Option<watch::Receiver<Snapshot>>,
    pub store: Option<Arc<Store>>,
    pub actions: Option<Arc<A>>,
}

impl<A> Default for Deps<A> {
    fn default() -> Self {
        Self { snapshot: None, store: None, actions: None }
    }
}

struct Shared<A> {
    cfg: Config,
    deps: Deps<A>,
    live: Live,
    armer: actions::Armer,
    port: u16,
}

pub struct Server<A> {
    cfg: Config,
    deps: Deps<A>,
    live: Live,
}

impl<A: Actions> Server<A> {
    pub fn new(cfg: Config, deps: Deps<A>) -> Self {
        Self { cfg, deps, live: Live::new() }
    }

    /// Where the rest of the app sends events and state for `/v1/live`.
    pub fn live(&self) -> Live {
        self.live.clone()
    }

    /// Listens on 127.0.0.1 at the configured port until `shutdown`
    /// completes. Disabled, it returns at once. A port already in use is an
    /// error for the caller to log; the rest of the app carries on.
    pub async fn run(self, shutdown: impl Future<Output = ()> + Send + 'static) -> std::io::Result<()> {
        if !self.cfg.enabled {
            return Ok(());
        }
        let listener = TcpListener::bind(("127.0.0.1", self.cfg.port)).await?;
        tracing::info!(port = self.cfg.port, "local API listening");
        self.serve(listener, shutdown).await
    }

    /// Serves on a listener already bound to a loopback address.
    pub async fn serve(self, listener: TcpListener, shutdown: impl Future<Output = ()> + Send + 'static) -> std::io::Result<()> {
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared { cfg: self.cfg, deps: self.deps, live: self.live, armer: actions::Armer::default(), port });
        axum::serve(listener, router(shared)).with_graceful_shutdown(shutdown).await
    }
}

fn router<A: Actions>(shared: Arc<Shared<A>>) -> Router {
    Router::new()
        .route("/v1/snapshot", get(snapshot::<A>))
        .route("/v1/events", get(events::<A>))
        .route("/v1/actions", get(actions::list::<A>))
        .route("/v1/actions/arm", post(actions::arm::<A>))
        .route("/v1/actions/trigger", post(actions::trigger::<A>))
        .route("/v1/live", get(live::handle::<A>))
        .layer(middleware::from_fn_with_state(shared.clone(), only_this_pc::<A>))
        .with_state(shared)
}

pub(crate) fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

/// Web origins, other than pages on this PC, allowed to call the API: SC
/// Bridge itself, as SC-HUD shows it inside the game.
const TRUSTED_SITES: &[&str] = &["https://scbridge.app", "https://staging.scbridge.app"];

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// Refuses requests that name another host, which is what DNS rebinding
/// looks like, and requests from web pages not served from this PC.
/// Native clients send no `Origin` and are not affected.
async fn only_this_pc<A: Actions>(State(s): State<Arc<Shared<A>>>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    let host_ok = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.rsplit_once(':'))
        .is_some_and(|(host, port)| is_loopback_host(host) && port == s.port.to_string());
    if !host_ok {
        return error(StatusCode::FORBIDDEN, "requests must be addressed to 127.0.0.1 or localhost");
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        let origin = origin.to_str().unwrap_or_default();
        let origin_ok = TRUSTED_SITES.contains(&origin)
            || origin
                .split_once("://")
                .map(|(_, rest)| rest.rsplit_once(':').map_or(rest, |(host, _)| host))
                .is_some_and(is_loopback_host);
        if !origin_ok {
            return error(StatusCode::FORBIDDEN, "requests from web pages must come from a page on this PC");
        }
    }
    next.run(request).await
}

async fn snapshot<A: Actions>(State(s): State<Arc<Shared<A>>>) -> Response {
    let snap = s.deps.snapshot.as_ref().map(|rx| rx.borrow().clone()).unwrap_or_default();
    Json(snap).into_response()
}

/// A stored event in the Go build's JSON, whose keys are its field names.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct StoredEventJson<'a> {
    #[serde(rename = "ID")]
    id: i64,
    #[serde(rename = "Type")]
    kind: &'a str,
    source: &'a str,
    timestamp: &'a str,
    #[serde(rename = "DataJSON")]
    data_json: &'a str,
}

impl<'a> From<&'a StoredEvent> for StoredEventJson<'a> {
    fn from(e: &'a StoredEvent) -> Self {
        Self { id: e.id, kind: &e.kind, source: &e.source, timestamp: &e.timestamp, data_json: &e.data_json }
    }
}

async fn events<A: Actions>(State(s): State<Arc<Shared<A>>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(store) = &s.deps.store else { return Json(Vec::<()>::new()).into_response() };

    let kinds: Vec<&str> = q.get("types").filter(|t| !t.is_empty()).map(|t| t.split(',').collect()).unwrap_or_default();
    let since = match q.get("since").filter(|v| !v.is_empty()) {
        None => Utc::now() - DEFAULT_EVENTS_WINDOW,
        Some(v) => match DateTime::parse_from_rfc3339(v) {
            Ok(t) => t.with_timezone(&Utc),
            Err(_) => return error(StatusCode::BAD_REQUEST, "invalid 'since': must be RFC3339"),
        },
    };
    let limit = match q.get("limit").filter(|v| !v.is_empty()) {
        None => DEFAULT_EVENTS_LIMIT,
        Some(v) => match v.parse::<usize>() {
            Ok(n) if n > 0 => n,
            _ => return error(StatusCode::BAD_REQUEST, "invalid 'limit': must be a positive integer"),
        },
    };
    match store.events_since(since, &kinds, limit) {
        Ok(rows) => Json(rows.iter().map(StoredEventJson::from).collect::<Vec<_>>()).into_response(),
        Err(e) => {
            tracing::warn!(error = %e, "local API: events query failed");
            error(StatusCode::INTERNAL_SERVER_ERROR, "query failed")
        }
    }
}

/// The body of a POST, as JSON, or a 400 in the Go build's words.
pub(crate) fn json_body<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|_| error(StatusCode::BAD_REQUEST, "invalid JSON body"))
}

#[cfg(test)]
mod tests;
