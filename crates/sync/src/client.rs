//! Sending stored events to SC Bridge: every 10 seconds, up to 100 at a
//! time, to `POST <endpoint>/companion/events`. The same payload and rules
//! as the Go build:
//!
//! - Only the types the sync preferences turn on are sent. The rest are
//!   still marked as sent, so they are never looked at again.
//! - Nothing is marked as sent until SC Bridge answers 200.
//! - A 401 means the session has ended.
//!
//! One change: on a 401 the loop stops, where the Go build kept trying, and
//! being told the session had ended, every 10 seconds.

use companion_core::store::{StoredEvent, Store};
use serde::Serialize;
use std::collections::BTreeMap;
use std::future::Future;
use std::time::Duration;

pub const INTERVAL: Duration = Duration::from_secs(10);
pub const BATCH_SIZE: usize = 100;

/// How the companion proves who it is.
#[derive(Clone)]
pub enum Credential {
    /// The session from "Connect to SC Bridge".
    Session(String),
    /// The old `api_token` from config.yaml.
    ApiKey(String),
}

#[derive(Debug)]
pub enum Error {
    Store(companion_core::store::Error),
    Send(reqwest::Error),
    /// The session has ended: sign in again.
    AuthExpired,
    Status(u16),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Store(e) => write!(f, "local database: {e}"),
            Error::Send(e) => write!(f, "couldn't reach SC Bridge: {e}"),
            Error::AuthExpired => f.write_str("the SC Bridge session has ended"),
            Error::Status(s) => write!(f, "SC Bridge answered {s}"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Serialize)]
struct Payload<'a> {
    events: Vec<PayloadEvent<'a>>,
}

#[derive(Serialize)]
struct PayloadEvent<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    source: &'a str,
    timestamp: &'a str,
    data: BTreeMap<String, String>,
}

impl<'a> From<&'a StoredEvent> for PayloadEvent<'a> {
    fn from(e: &'a StoredEvent) -> Self {
        let data = serde_json::from_str(&e.data_json).unwrap_or_else(|_| [("raw".to_string(), e.data_json.clone())].into());
        PayloadEvent { kind: &e.kind, source: &e.source, timestamp: &e.timestamp, data }
    }
}

pub struct Client {
    endpoint: String,
    credential: Credential,
    http: reqwest::Client,
}

impl Client {
    /// `endpoint` is the API base, such as `https://scbridge.app/api`.
    pub fn new(endpoint: &str, credential: Credential) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent(concat!("SCBridgeCompanion/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("HTTP client builds");
        Self { endpoint: endpoint.trim_end_matches('/').to_string(), credential, http }
    }

    /// Sends one batch. Returns how many events were sent.
    pub async fn sync_batch(&self, store: &Store, is_enabled: impl Fn(&str) -> bool) -> Result<usize, Error> {
        let events = store.unsynced_events(BATCH_SIZE).map_err(Error::Store)?;
        let Some(max_id) = events.iter().map(|e| e.id).max() else { return Ok(0) };

        let send: Vec<PayloadEvent> = events.iter().filter(|e| is_enabled(&e.kind)).map(PayloadEvent::from).collect();
        let sent = send.len();
        if sent > 0 {
            let request = self.http.post(format!("{}/companion/events", self.endpoint)).json(&Payload { events: send });
            let request = match &self.credential {
                Credential::Session(token) => request.bearer_auth(token),
                Credential::ApiKey(key) => request.header("X-API-Key", key),
            };
            let status = request.send().await.map_err(Error::Send)?.status();
            if status == reqwest::StatusCode::UNAUTHORIZED {
                return Err(Error::AuthExpired);
            }
            if status != reqwest::StatusCode::OK {
                return Err(Error::Status(status.as_u16()));
            }
        }
        store.mark_synced(max_id).map_err(Error::Store)?;
        Ok(sent)
    }

    /// Sends a batch now and every [`INTERVAL`] until `shutdown` completes, then
    /// sends once more. Returns early with [`Error::AuthExpired`] when the
    /// session ends. Other failures are logged and retried next time.
    pub async fn run(
        &self,
        store: &Store,
        is_enabled: impl Fn(&str) -> bool,
        shutdown: impl Future<Output = ()>,
    ) -> Result<(), Error> {
        // The first tick is at once: whatever was stored while the app was
        // closed goes straight away.
        let mut ticker = tokio::time::interval(INTERVAL);
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                _ = &mut shutdown => {
                    return match self.sync_batch(store, &is_enabled).await {
                        Err(Error::AuthExpired) => Err(Error::AuthExpired),
                        _ => Ok(()),
                    };
                }
                _ = ticker.tick() => match self.sync_batch(store, &is_enabled).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!(count = n, "synced events"),
                    Err(Error::AuthExpired) => return Err(Error::AuthExpired),
                    Err(e) => tracing::warn!(error = %e, "sync failed"),
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use companion_core::{Event, Source};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// What the fake SC Bridge saw.
    #[derive(Default)]
    struct Seen {
        auth: Vec<String>,
        bodies: Vec<serde_json::Value>,
    }

    /// A fake SC Bridge that answers every request with `status`.
    async fn fake_bridge(status: u16) -> (String, Arc<Mutex<Seen>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/api", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Seen::default()));
        let record = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let body = loop {
                    let n = s.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len: usize = text[..end]
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            let head = &text[..end];
                            let auth = head
                                .lines()
                                .find(|l| l.to_ascii_lowercase().starts_with("authorization:") || l.to_ascii_lowercase().starts_with("x-api-key:"))
                                .unwrap_or("")
                                .to_string();
                            record.lock().unwrap().auth.push(auth);
                            break serde_json::from_slice(&buf[end + 4..end + 4 + len]).unwrap();
                        }
                    }
                };
                record.lock().unwrap().bodies.push(body);
                let reply = format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                s.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        (endpoint, seen)
    }

    fn store_with(kinds: &[&'static str]) -> Store {
        let s = Store::open_in_memory().unwrap();
        for kind in kinds {
            s.insert_event(&Event::new(kind, Source::Log, None).with("ship", "Origin M60")).unwrap();
        }
        s
    }

    fn only_boarded(kind: &str) -> bool {
        kind == "ship_boarded"
    }

    #[tokio::test]
    async fn sends_allowed_types_and_marks_everything_sent() {
        let (endpoint, seen) = fake_bridge(200).await;
        let store = store_with(&["ship_boarded", "player_spawned", "ship_boarded"]);
        let client = Client::new(&endpoint, Credential::Session("tok".into()));

        assert_eq!(client.sync_batch(&store, only_boarded).await.unwrap(), 2);
        assert!(store.unsynced_events(10).unwrap().is_empty());

        let seen = seen.lock().unwrap();
        assert_eq!(seen.auth, ["authorization: Bearer tok"]);
        let events = seen.bodies[0]["events"].as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["type"], "ship_boarded");
        assert_eq!(events[0]["source"], "log");
        assert_eq!(events[0]["data"]["ship"], "Origin M60");
        assert!(events[0]["timestamp"].as_str().unwrap().ends_with('Z'));
    }

    #[tokio::test]
    async fn nothing_allowed_sends_nothing_but_marks_sent() {
        let (endpoint, seen) = fake_bridge(200).await;
        let store = store_with(&["player_spawned"]);
        let client = Client::new(&endpoint, Credential::Session("tok".into()));
        assert_eq!(client.sync_batch(&store, only_boarded).await.unwrap(), 0);
        assert!(store.unsynced_events(10).unwrap().is_empty());
        assert!(seen.lock().unwrap().bodies.is_empty());
    }

    #[tokio::test]
    async fn failure_keeps_events_for_next_time() {
        let (endpoint, _) = fake_bridge(500).await;
        let store = store_with(&["ship_boarded"]);
        let client = Client::new(&endpoint, Credential::Session("tok".into()));
        assert!(matches!(client.sync_batch(&store, only_boarded).await, Err(Error::Status(500))));
        assert_eq!(store.unsynced_events(10).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn unauthorized_ends_the_loop() {
        let (endpoint, _) = fake_bridge(401).await;
        let store = store_with(&["ship_boarded"]);
        let client = Client::new(&endpoint, Credential::Session("tok".into()));
        let result = client.run(&store, only_boarded, std::future::pending()).await;
        assert!(matches!(result, Err(Error::AuthExpired)));
        assert_eq!(store.unsynced_events(10).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn old_api_key_uses_its_header() {
        let (endpoint, seen) = fake_bridge(200).await;
        let store = store_with(&["ship_boarded"]);
        let client = Client::new(&endpoint, Credential::ApiKey("key".into()));
        client.sync_batch(&store, only_boarded).await.unwrap();
        assert_eq!(seen.lock().unwrap().auth, ["x-api-key: key"]);
    }

    #[tokio::test]
    async fn shutdown_sends_one_last_batch() {
        let (endpoint, seen) = fake_bridge(200).await;
        let store = store_with(&["ship_boarded"]);
        let client = Client::new(&endpoint, Credential::Session("tok".into()));
        client.run(&store, only_boarded, async {}).await.unwrap();
        assert_eq!(seen.lock().unwrap().bodies.len(), 1);
    }
}
