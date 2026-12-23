use super::*;
use std::fs;

const LOGIN: &str = "<2026-12-19T04:55:41.662Z> [Notice] <Expect Incoming Connection> nickname=\"TestPilot\" playerGEID=200000000001 [Team_Network]\r\n";
const ARMISTICE_IN: &str = "<2026-12-19T05:00:00.000Z> Added notification \"Entering Armistice Zone\"\r\n";
const ARMISTICE_OUT: &str = "<2026-12-19T05:01:00.000Z> Added notification \"Leaving Armistice Zone\"\r\n";

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("runtime-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A data folder whose config points at `log`, with telemetry and the local
/// API off so the test touches nothing outside it.
fn data_dir_for(dir: &TempDir, log: &Path) -> PathBuf {
    let data = dir.0.join("data");
    fs::create_dir_all(&data).unwrap();
    let cfg = Config {
        log_path: log.display().to_string(),
        telemetry_enabled: false,
        local_api_enabled: false,
        ..Config::default()
    };
    cfg.save(&data).unwrap();
    data
}

/// Runs everything until `until` holds for the store, or gives up.
async fn run_until(data: &Path, until: impl Fn(&Store) -> bool) {
    let (stop_tx, stop) = watch::channel(false);
    let opts = Options { data_dir: data.to_path_buf(), legacy_config_dirs: Vec::new(), sync: false, api_port: None };
    let runner = tokio::spawn(run(opts, stop));
    let store = Store::open(&data.join(companion_core::store::FILE_NAME)).unwrap();
    for _ in 0..100 {
        if until(&store) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop_tx.send(true).unwrap();
    runner.await.unwrap().unwrap();
}

fn kinds(data: &Path) -> Vec<String> {
    let store = Store::open(&data.join(companion_core::store::FILE_NAME)).unwrap();
    let mut kinds: Vec<_> = store.event_counts().unwrap().into_iter().flat_map(|(k, n)| std::iter::repeat_n(k, n as usize)).collect();
    kinds.sort();
    kinds
}

#[tokio::test(flavor = "multi_thread")]
async fn stores_game_log_events_and_writes_events_log() {
    let dir = TempDir::new("store");
    let log = dir.0.join("Game.log");
    fs::write(&log, format!("{LOGIN}{ARMISTICE_IN}")).unwrap();
    let data = data_dir_for(&dir, &log);

    run_until(&data, |s| s.total_events().unwrap() >= 2).await;

    assert_eq!(kinds(&data), ["armistice_entered", "player_login"]);
    let lines = fs::read_to_string(data.join("events.log")).unwrap();
    let first: serde_json::Value = serde_json::from_str(lines.lines().next().unwrap()).unwrap();
    assert_eq!(first["type"], "player_login");
    assert_eq!(first["source"], "log");
    assert_eq!(first["timestamp"], "2026-12-19T04:55:41.662Z");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_does_not_store_the_session_again() {
    let dir = TempDir::new("restart");
    let log = dir.0.join("Game.log");
    fs::write(&log, format!("{LOGIN}{ARMISTICE_IN}")).unwrap();
    let data = data_dir_for(&dir, &log);
    run_until(&data, |s| s.total_events().unwrap() >= 2).await;

    // Played on while the companion was closed.
    fs::write(&log, format!("{LOGIN}{ARMISTICE_IN}{ARMISTICE_OUT}")).unwrap();
    run_until(&data, |s| s.total_events().unwrap() >= 3).await;

    assert_eq!(kinds(&data), ["armistice_entered", "armistice_exited", "player_login"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_game_log_is_read_from_its_last_login() {
    let dir = TempDir::new("newlog");
    let log = dir.0.join("Game.log");
    fs::write(&log, format!("{LOGIN}{ARMISTICE_IN}{ARMISTICE_OUT}")).unwrap();
    let data = data_dir_for(&dir, &log);
    run_until(&data, |s| s.total_events().unwrap() >= 3).await;

    // The game launched again: a new file, longer than where the last run
    // stopped, whose first line is different.
    let relaunch = LOGIN.replace("04:55:41.662", "09:00:00.000");
    fs::write(&log, format!("<2026-12-19T08:59:00.000Z> Log started\r\n{relaunch}{ARMISTICE_IN}{ARMISTICE_IN}")).unwrap();
    run_until(&data, |s| s.total_events().unwrap() >= 5).await;

    assert_eq!(
        kinds(&data),
        ["armistice_entered", "armistice_entered", "armistice_exited", "player_login", "player_login"],
        "the second Entering line is within the dedup cooldown"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn otel_export_gets_every_stored_event() {
    let (collector, got) = otel::testing::fake_collector();
    let dir = TempDir::new("otel");
    let log = dir.0.join("Game.log");
    fs::write(&log, format!("{LOGIN}{ARMISTICE_IN}")).unwrap();
    let data = dir.0.join("data");
    fs::create_dir_all(&data).unwrap();
    let cfg = Config {
        log_path: log.display().to_string(),
        telemetry_enabled: false,
        local_api_enabled: false,
        otel_enabled: true,
        otel_endpoint: collector,
        ..Config::default()
    };
    cfg.save(&data).unwrap();

    // Stopping flushes the export, so the events are there once run ends.
    run_until(&data, |s| s.total_events().unwrap() >= 2).await;

    let got = got.lock().unwrap().clone();
    let logs: Vec<_> = got.iter().filter(|r| r.path == "/v1/logs").collect();
    assert!(!logs.is_empty(), "no log export arrived");
    for kind in ["player_login", "armistice_entered"] {
        assert!(logs.iter().any(|r| r.body_has(kind)), "{kind} was not exported");
    }
}
