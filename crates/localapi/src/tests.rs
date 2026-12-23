//! The Go build's `server_test.go`, ported, plus the host and origin checks.

use super::*;
use companion_core::{Event, Source};
use futures_util::StreamExt;
use std::sync::Mutex;
use telemetry::pb::{TriggerGameActionResponse, TriggerGameActionStatus, TriggerableAction};
use tokio_tungstenite::tungstenite::Message;

#[derive(Default)]
struct FakeGame {
    last_action: Mutex<String>,
}

impl Actions for FakeGame {
    async fn list(&self) -> Result<Vec<TriggerableAction>, ()> {
        Ok(vec![TriggerableAction { action_name: "v_lights_on".into(), category: "vehicle".into(), holdable: false }])
    }
    async fn trigger(&self, name: &str, _hold_ms: u32) -> Result<TriggerGameActionResponse, ()> {
        *self.last_action.lock().unwrap() = name.to_string();
        Ok(TriggerGameActionResponse { status: TriggerGameActionStatus::Ok as i32, message: String::new() })
    }
}

struct Running {
    base: String,
    port: u16,
    live: Live,
    http: reqwest::Client,
}

impl Running {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
    async fn get(&self, path: &str) -> reqwest::Response {
        self.http.get(self.url(path)).send().await.unwrap()
    }
    async fn post(&self, path: &str, body: serde_json::Value) -> reqwest::Response {
        self.http.post(self.url(path)).body(body.to_string()).send().await.unwrap()
    }
}

async fn start<A: Actions>(hazardous: bool, deps: Deps<A>) -> Running {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = Server::new(Config { enabled: true, port, hazardous_actions_enabled: hazardous }, deps);
    let live = server.live();
    tokio::spawn(server.serve(listener, std::future::pending()));
    Running { base: format!("http://127.0.0.1:{port}"), port, live, http: reqwest::Client::new() }
}

fn with_game() -> Deps<FakeGame> {
    Deps { actions: Some(Arc::new(FakeGame::default())), ..Deps::default() }
}

#[tokio::test]
async fn snapshot_without_telemetry_is_empty() {
    let api = start::<FakeGame>(false, Deps::default()).await;
    let resp = api.get("/v1/snapshot").await;
    assert_eq!(resp.status(), 200);
    let json: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(json["connected"], false);
}

#[tokio::test]
async fn snapshot_returns_the_latest_state() {
    let snap = Snapshot { connected: true, ship_name: "ANVL_Liberator_1".into(), ..Snapshot::default() };
    let (_tx, rx) = watch::channel(snap);
    let api = start::<FakeGame>(false, Deps { snapshot: Some(rx), ..Deps::default() }).await;
    let json: serde_json::Value = api.get("/v1/snapshot").await.json().await.unwrap();
    assert_eq!(json["shipName"], "ANVL_Liberator_1");
}

#[tokio::test]
async fn events_filter_by_type_and_limit() {
    let store = Store::open_in_memory().unwrap();
    for kind in ["ship_boarded", "ship_exited", "money_sent", "ship_boarded"] {
        store.insert_event(&Event::new(kind, Source::Log, None).with("ship", "M60")).unwrap();
    }
    let api = start::<FakeGame>(false, Deps { store: Some(Arc::new(store)), ..Deps::default() }).await;

    let resp = api.get("/v1/events?types=ship_boarded,ship_exited&limit=2").await;
    assert_eq!(resp.status(), 200);
    let rows: Vec<serde_json::Value> = resp.json().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["Type"], "ship_boarded");
    assert_eq!(rows[0]["ID"], 4);
    assert_eq!(rows[1]["Type"], "ship_exited");
    assert_eq!(rows[0]["Source"], "log");
    assert_eq!(rows[0]["DataJSON"], r#"{"ship":"M60"}"#);

    let rows: Vec<serde_json::Value> = api.get("/v1/events").await.json().await.unwrap();
    assert_eq!(rows.len(), 4);
}

#[tokio::test]
async fn events_without_a_store_is_an_empty_list() {
    let api = start::<FakeGame>(false, Deps::default()).await;
    assert_eq!(api.get("/v1/events").await.text().await.unwrap(), "[]");
}

#[tokio::test]
async fn bad_since_or_limit_is_a_bad_request() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    let api = start::<FakeGame>(false, Deps { store: Some(store), ..Deps::default() }).await;
    assert_eq!(api.get("/v1/events?since=yesterday").await.status(), 400);
    assert_eq!(api.get("/v1/events?limit=0").await.status(), 400);
    assert_eq!(api.get("/v1/events?since=2026-12-24T00:00:00Z").await.status(), 200);
}

#[tokio::test]
async fn actions_without_the_game_are_not_connected() {
    let api = start::<FakeGame>(false, Deps::default()).await;
    assert_eq!(api.get("/v1/actions").await.status(), 503);
    assert_eq!(api.post("/v1/actions/trigger", serde_json::json!({"action_name": "v_lights_on"})).await.status(), 503);
}

#[tokio::test]
async fn actions_are_listed() {
    let api = start(false, with_game()).await;
    let list: Vec<serde_json::Value> = api.get("/v1/actions").await.json().await.unwrap();
    assert_eq!(list[0]["action_name"], "v_lights_on");
}

#[tokio::test]
async fn ordinary_action_needs_no_token() {
    let deps = with_game();
    let game = deps.actions.clone().unwrap();
    let api = start(false, deps).await;
    let resp = api.post("/v1/actions/trigger", serde_json::json!({"action_name": "v_lights_on"})).await;
    assert_eq!(resp.status(), 200);
    let json: serde_json::Value = resp.json().await.unwrap();
    assert_eq!(json["status"], "TRIGGER_GAME_ACTION_STATUS_OK");
    assert_eq!(*game.last_action.lock().unwrap(), "v_lights_on");
}

#[tokio::test]
async fn hazardous_action_needs_a_single_use_token() {
    let deps = with_game();
    let game = deps.actions.clone().unwrap();
    let api = start(true, deps).await;

    let resp = api.post("/v1/actions/trigger", serde_json::json!({"action_name": "v_self_destruct"})).await;
    assert_eq!(resp.status(), 428);
    assert_eq!(*game.last_action.lock().unwrap(), "");

    let armed: serde_json::Value =
        api.post("/v1/actions/arm", serde_json::json!({"action_name": "v_self_destruct"})).await.json().await.unwrap();
    assert_eq!(armed["expires_in_ms"], 10_000);
    let token = armed["confirm_token"].as_str().unwrap().to_string();

    // A token armed for one action doesn't fire another, and is spent trying.
    let other = serde_json::json!({"action_name": "v_eject", "confirm_token": token});
    assert_eq!(api.post("/v1/actions/trigger", other).await.status(), 428);

    let armed: serde_json::Value =
        api.post("/v1/actions/arm", serde_json::json!({"action_name": "v_self_destruct"})).await.json().await.unwrap();
    let fire = serde_json::json!({"action_name": "v_self_destruct", "confirm_token": armed["confirm_token"]});
    assert_eq!(api.post("/v1/actions/trigger", fire.clone()).await.status(), 200);
    assert_eq!(*game.last_action.lock().unwrap(), "v_self_destruct");
    assert_eq!(api.post("/v1/actions/trigger", fire).await.status(), 428);
}

#[tokio::test]
async fn hazardous_actions_off_refuses_arm_and_trigger() {
    let api = start(false, with_game()).await;
    assert_eq!(api.post("/v1/actions/arm", serde_json::json!({"action_name": "v_self_destruct"})).await.status(), 403);
    assert_eq!(api.post("/v1/actions/trigger", serde_json::json!({"action_name": "v_eject"})).await.status(), 403);
}

#[tokio::test]
async fn arming_an_ordinary_action_is_a_bad_request() {
    let api = start(true, with_game()).await;
    assert_eq!(api.post("/v1/actions/arm", serde_json::json!({"action_name": "v_lights_on"})).await.status(), 400);
    assert_eq!(api.http.post(api.url("/v1/actions/arm")).body("not json").send().await.unwrap().status(), 400);
}

#[tokio::test]
async fn disabled_never_listens() {
    let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let server = Server::<FakeGame>::new(Config { enabled: false, port, hazardous_actions_enabled: false }, Deps::default());
    server.run(std::future::pending()).await.unwrap();
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test]
async fn other_hosts_are_refused() {
    let api = start::<FakeGame>(false, Deps::default()).await;
    let rebound = api.http.get(api.url("/v1/snapshot")).header("Host", format!("evil.example:{}", api.port)).send().await.unwrap();
    assert_eq!(rebound.status(), 403);
    let named = api.http.get(api.url("/v1/snapshot")).header("Host", format!("localhost:{}", api.port)).send().await.unwrap();
    assert_eq!(named.status(), 200);
}

#[tokio::test]
async fn web_pages_from_elsewhere_are_refused() {
    let api = start(false, with_game()).await;
    let body = serde_json::json!({"action_name": "v_lights_on"}).to_string();
    let foreign = api.http.post(api.url("/v1/actions/trigger")).header("Origin", "https://evil.example").body(body.clone());
    assert_eq!(foreign.send().await.unwrap().status(), 403);
    let local = api.http.post(api.url("/v1/actions/trigger")).header("Origin", "http://localhost:5173").body(body.clone());
    assert_eq!(local.send().await.unwrap().status(), 200);
    for (origin, want) in [
        ("https://scbridge.app", 200),
        ("https://staging.scbridge.app", 200),
        ("https://scbridge.app.evil.example", 403),
        ("http://scbridge.app", 403),
        ("null", 403),
    ] {
        let req = api.http.post(api.url("/v1/actions/trigger")).header("Origin", origin).body(body.clone());
        assert_eq!(req.send().await.unwrap().status(), want, "Origin {origin}");
    }
}

async fn connect_live(api: &Running) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    let (ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{}/v1/live", api.port)).await.unwrap();
    // The server subscribes before the upgrade completes; wait for it.
    while api.live.clients() == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    ws
}

async fn next_json(ws: &mut (impl StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin)) -> serde_json::Value {
    let msg = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap().unwrap().unwrap();
    serde_json::from_str(msg.to_text().unwrap()).unwrap()
}

use std::time::Duration;

#[tokio::test]
async fn live_sends_events_and_state() {
    let api = start::<FakeGame>(false, Deps::default()).await;
    let mut ws = connect_live(&api).await;

    api.live.publish_event(&Event::new("ship_boarded", Source::Log, None).with("ship", "M60"));
    let msg = next_json(&mut ws).await;
    assert_eq!(msg["kind"], "event");
    assert_eq!(msg["source"], "log");
    assert_eq!(msg["payload"]["Type"], "ship_boarded");
    assert_eq!(msg["payload"]["Data"]["ship"], "M60");

    api.live.publish_state(&Snapshot { connected: true, speed: 33.0, ..Snapshot::default() });
    let msg = next_json(&mut ws).await;
    assert_eq!(msg["kind"], "state");
    assert_eq!(msg["payload"]["speed"], 33.0);
}

#[tokio::test]
async fn a_client_that_never_reads_does_not_hold_up_others() {
    let api = start::<FakeGame>(false, Deps::default()).await;
    let _stalled = connect_live(&api).await;
    let mut fast = connect_live(&api).await;
    while api.live.clients() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    for i in 0..200 {
        api.live.publish_state(&Snapshot { connected: true, uec_balance: i + 1, ..Snapshot::default() });
        assert_eq!(next_json(&mut fast).await["payload"]["uecBalance"], i + 1);
    }
}
