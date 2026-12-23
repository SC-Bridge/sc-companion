use super::*;
use companion_core::Source;
use crate::testing::fake_collector;

fn cfg(endpoint: &str) -> Config {
    Config {
        enabled: true,
        endpoint: endpoint.into(),
        headers: [("x-api-key".to_string(), "test-key".to_string())].into(),
    }
}

#[test]
fn off_or_without_an_endpoint_starts_nothing() {
    assert!(Exporter::start(&Config::default()).unwrap().is_none());
    assert!(Exporter::start(&Config { enabled: true, endpoint: "  ".into(), ..Config::default() }).unwrap().is_none());
    assert!(Exporter::start(&Config { enabled: false, ..cfg("http://127.0.0.1:1") }).unwrap().is_none());
}

#[test]
fn base_url_takes_signal_paths_back_to_the_base() {
    assert_eq!(base_url("http://host:4318"), "http://host:4318");
    assert_eq!(base_url("http://host:4318/"), "http://host:4318");
    assert_eq!(base_url("http://host:4318/v1/logs"), "http://host:4318");
    assert_eq!(base_url("https://otlp.example/otlp/v1/metrics/"), "https://otlp.example/otlp");
}

#[test]
fn events_and_state_reach_the_collector_on_their_own_paths() {
    let (url, got) = fake_collector();
    let exporter = Exporter::start(&cfg(&format!("{url}/"))).unwrap().expect("export is on");

    let at = chrono::DateTime::parse_from_rfc3339("2026-12-19T05:00:00Z").unwrap().to_utc();
    exporter.event(&Event::new("ship_boarded", Source::Log, Some(at)).with("ship", "Test Ship"));
    exporter.state(&Snapshot { connected: true, speed: 33.0, uec_balance: 12345, ..Snapshot::default() });
    exporter.shutdown();

    let got = got.lock().unwrap().clone();
    let logs = got.iter().find(|r| r.path == "/v1/logs").expect("a log export");
    let metrics = got.iter().find(|r| r.path == "/v1/metrics").expect("a metric export");
    for r in [logs, metrics] {
        assert_eq!(r.header("x-api-key"), Some("test-key"));
        assert_eq!(r.header("content-type"), Some("application/x-protobuf"));
        assert!(r.body_has(SERVICE_NAME));
    }
    for text in ["ship_boarded", "event.source", "event.data.ship", "Test Ship"] {
        assert!(logs.body_has(text), "log export lacks {text}");
    }
    for (name, _) in GAUGES {
        assert!(metrics.body_has(name), "metric export lacks {name}");
    }
}

#[test]
fn an_unreachable_collector_never_blocks_the_caller() {
    let exporter = Exporter::start(&cfg("http://127.0.0.1:1")).unwrap().expect("export is on");
    let started = std::time::Instant::now();
    for _ in 0..1000 {
        exporter.event(&Event::new("ship_boarded", Source::Log, None));
        exporter.state(&Snapshot::default());
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    exporter.shutdown();
}
