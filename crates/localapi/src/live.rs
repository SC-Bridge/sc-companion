//! `GET /v1/live`: every event and state update, pushed over a WebSocket.
//! Each message is `{"kind": "event"|"state", "source": ..., "payload": ...}`,
//! the Go build's envelope.
//!
//! Each connection may fall at most [`BUFFER`] messages behind. A client
//! that falls further is disconnected, so it never holds up the others or
//! the game feed.

use crate::{Actions, Shared};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::response::Response;
use companion_core::store::go_time;
use companion_core::Event;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use telemetry::Snapshot;
use tokio::sync::broadcast;

pub const BUFFER: usize = 32;
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// The sending side, shared with the rest of the app. Cheap to clone.
#[derive(Clone)]
pub struct Live {
    tx: broadcast::Sender<Arc<str>>,
}

#[derive(Serialize)]
struct Envelope<'a, P: Serialize> {
    kind: &'a str,
    source: &'a str,
    payload: P,
}

/// An event in the Go build's JSON, whose keys are its field names.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct EventJson<'a> {
    #[serde(rename = "Type")]
    kind: &'a str,
    source: &'a str,
    timestamp: String,
    data: &'a std::collections::BTreeMap<&'static str, String>,
}

impl Live {
    pub(crate) fn new() -> Self {
        Self { tx: broadcast::channel(BUFFER).0 }
    }

    /// How many `/v1/live` clients are connected.
    pub fn clients(&self) -> usize {
        self.tx.receiver_count()
    }

    pub fn publish_event(&self, event: &Event) {
        if self.clients() == 0 {
            return;
        }
        let payload = EventJson {
            kind: event.kind,
            source: event.source.as_str(),
            timestamp: go_time(event.timestamp.unwrap_or_else(chrono::Utc::now)),
            data: &event.data,
        };
        self.send(&Envelope { kind: "event", source: event.source.as_str(), payload });
    }

    pub fn publish_state(&self, snapshot: &Snapshot) {
        if self.clients() == 0 {
            return;
        }
        self.send(&Envelope { kind: "state", source: "telemetry", payload: snapshot });
    }

    fn send<P: Serialize>(&self, envelope: &Envelope<P>) {
        let text = serde_json::to_string(envelope).expect("envelope serialises");
        let _ = self.tx.send(text.into());
    }
}

pub(crate) async fn handle<A: Actions>(State(s): State<Arc<Shared<A>>>, upgrade: WebSocketUpgrade) -> Response {
    let rx = s.live.tx.subscribe();
    upgrade.on_upgrade(move |socket| pump(socket, rx))
}

async fn pump(mut socket: WebSocket, mut rx: broadcast::Receiver<Arc<str>>) {
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(text) => {
                    let send = socket.send(Message::Text(text.as_ref().into()));
                    if !matches!(tokio::time::timeout(WRITE_TIMEOUT, send).await, Ok(Ok(()))) {
                        return;
                    }
                }
                // Fell too far behind, or the app is closing.
                Err(_) => {
                    let _ = socket.send(Message::Close(None)).await;
                    return;
                }
            },
            // Nothing is expected from the client; reading is how a
            // disconnect shows up.
            incoming = socket.recv() => if !matches!(incoming, Some(Ok(_))) {
                return;
            },
        }
    }
}
