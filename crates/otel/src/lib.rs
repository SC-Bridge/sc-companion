//! Optional export to the player's own OpenTelemetry collector. Off by
//! default. When on, every event goes out as an OTLP log record and the
//! live game state as gauges, unfiltered by the SC Bridge sync
//! preferences: the collector is the player's, so it gets everything.
//!
//! OTLP over HTTP with protobuf bodies. Batching, retry and the export
//! threads are the OpenTelemetry SDK's own, as in the Go build.
//!
//! The endpoint is the collector's base URL, as with
//! `OTEL_EXPORTER_OTLP_ENDPOINT`: logs go to `<endpoint>/v1/logs` and
//! metrics to `<endpoint>/v1/metrics`. An endpoint already ending in one of
//! those paths is taken back to its base. The Go build hands the URL to both
//! exporters as it is, so `http://host:4318` sends both to `/`.

use companion_core::Event;
use opentelemetry::logs::{AnyValue, LogRecord, Logger, LoggerProvider};
use opentelemetry::metrics::{Gauge, MeterProvider};
use opentelemetry_otlp::{LogExporter, MetricExporter, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::logs::{SdkLogger, SdkLoggerProvider};
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::Resource;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, SystemTime};
use telemetry::Snapshot;

const SCOPE: &str = "sc-companion";
const SERVICE_NAME: &str = "sc-companion";
/// How long one export may take, so quitting with the collector down waits
/// this long at most. The SDK's default is 10 seconds.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub enabled: bool,
    pub endpoint: String,
    /// Sent with every export, e.g. a managed backend's API key. Never logged.
    pub headers: BTreeMap<String, String>,
}

#[derive(Debug)]
pub enum Error {
    Logs(opentelemetry_otlp::ExporterBuildError),
    Metrics(opentelemetry_otlp::ExporterBuildError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Logs(e) => write!(f, "can't set up OTLP log export: {e}"),
            Error::Metrics(e) => write!(f, "can't set up OTLP metric export: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// The live game state exported as gauges: the Go build's nine, plus the
/// aUEC balance and crime stat.
/// Reads one gauge's value from the game state.
type Reading = fn(&Snapshot) -> f64;

const GAUGES: &[(&str, Reading)] = &[
    ("sc_telemetry_vehicle_shield_level", |s| s.shield_level.into()),
    ("sc_telemetry_vehicle_health", |s| s.ship_health.into()),
    ("sc_telemetry_vehicle_fuel_hydrogen", |s| s.fuel_hydrogen.into()),
    ("sc_telemetry_vehicle_fuel_quantum", |s| s.fuel_quantum.into()),
    ("sc_telemetry_vehicle_speed", |s| s.speed.into()),
    ("sc_telemetry_actor_health", |s| s.player_health.into()),
    ("sc_telemetry_actor_oxygen", |s| s.player_oxygen.into()),
    ("sc_telemetry_actor_uec_balance", |s| s.uec_balance as f64),
    ("sc_telemetry_actor_crime_stat", |s| s.crime_stat.into()),
    ("sc_telemetry_game_fps", |s| s.fps.into()),
    ("sc_telemetry_game_ping_ms", |s| s.ping_ms.into()),
];

/// The collector's base URL: trailing `/`, `/v1/logs` or `/v1/metrics` removed.
pub fn base_url(endpoint: &str) -> &str {
    let trimmed = endpoint.trim().trim_end_matches('/');
    trimmed
        .strip_suffix("/v1/logs")
        .or_else(|| trimmed.strip_suffix("/v1/metrics"))
        .unwrap_or(trimmed)
}

/// Sends events and game state to the player's collector. Built with
/// [`Exporter::start`]; `None` when export is off.
pub struct Exporter {
    logs: SdkLoggerProvider,
    logger: SdkLogger,
    metrics: SdkMeterProvider,
    gauges: Vec<(Gauge<f64>, Reading)>,
}

impl Exporter {
    /// Sets up export, or gives `None` when it is off or has no endpoint.
    /// Connects nothing yet: an unreachable collector shows up later as
    /// failed exports, never as a failure to start.
    pub fn start(cfg: &Config) -> Result<Option<Self>, Error> {
        if !cfg.enabled || cfg.endpoint.trim().is_empty() {
            return Ok(None);
        }
        let base = base_url(&cfg.endpoint);
        let headers: HashMap<String, String> = cfg.headers.clone().into_iter().collect();
        let resource = Resource::builder().with_service_name(SERVICE_NAME).build();

        let log_exporter = LogExporter::builder()
            .with_http()
            .with_endpoint(format!("{base}/v1/logs"))
            .with_timeout(EXPORT_TIMEOUT)
            .with_headers(headers.clone())
            .build()
            .map_err(Error::Logs)?;
        let logs = SdkLoggerProvider::builder()
            .with_batch_exporter(log_exporter)
            .with_resource(resource.clone())
            .build();
        let logger = logs.logger(SCOPE);

        let metric_exporter = MetricExporter::builder()
            .with_http()
            .with_endpoint(format!("{base}/v1/metrics"))
            .with_timeout(EXPORT_TIMEOUT)
            .with_headers(headers)
            .build()
            .map_err(Error::Metrics)?;
        let metrics = SdkMeterProvider::builder().with_periodic_exporter(metric_exporter).with_resource(resource).build();
        let meter = metrics.meter(SCOPE);
        let gauges = GAUGES.iter().map(|&(name, value)| (meter.f64_gauge(name).build(), value)).collect();

        tracing::info!(endpoint = base, "OTEL export on");
        Ok(Some(Self { logs, logger, metrics, gauges }))
    }

    /// Queues one event as a log record. Never blocks on the network.
    pub fn event(&self, event: &Event) {
        let mut record = self.logger.create_log_record();
        let now = SystemTime::now();
        record.set_timestamp(event.timestamp.map_or(now, SystemTime::from));
        record.set_observed_timestamp(now);
        record.set_event_name(event.kind);
        record.set_body(AnyValue::from(event.kind));
        record.add_attribute("event.type", event.kind);
        record.add_attribute("event.source", event.source.as_str());
        for (key, value) in &event.data {
            record.add_attribute(format!("event.data.{key}"), value.clone());
        }
        self.logger.emit(record);
    }

    /// Records the game state. Only the latest value of each gauge is kept
    /// between exports, so calling this on every frame costs nothing extra.
    pub fn state(&self, snapshot: &Snapshot) {
        for (gauge, value) in &self.gauges {
            gauge.record(value(snapshot), &[]);
        }
    }

    /// Sends what is still queued and stops the export threads. Blocks on
    /// the network, up to one export timeout, so call it off the async
    /// runtime. Logs and metrics flush at the same time.
    pub fn shutdown(&self) {
        std::thread::scope(|s| {
            s.spawn(|| {
                if let Err(e) = self.logs.shutdown() {
                    tracing::warn!(error = %e, "OTEL log export did not finish cleanly");
                }
            });
            if let Err(e) = self.metrics.shutdown() {
                tracing::warn!(error = %e, "OTEL metric export did not finish cleanly");
            }
        });
    }
}

#[cfg(any(test, feature = "testing"))]
pub mod testing;

#[cfg(test)]
mod tests;
