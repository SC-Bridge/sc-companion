//! Runs every part of the companion together, as the Go build's `App`
//! does, without a window:
//!
//! - Game.log is found and followed; its events are stored.
//! - Game telemetry gives the live state and its own events.
//! - Every stored event is also appended to `events.log` (JSON lines, read
//!   by WingmanAI) and pushed to `/v1/live`.
//! - Telemetry state is sampled into the database every 5 seconds and kept
//!   for 24 hours.
//! - Events the sync preferences turn on go to SC Bridge, when asked to.
//! - The local API serves all of it on 127.0.0.1.
//! - When the player turns it on, every stored event and the live state go
//!   to their own OpenTelemetry collector.
//!
//! One change from Go: the Go build re-reads the current play session from
//! Game.log every time it starts, so a restart stores and syncs that
//! session's events again. This build saves how far it has read and carries
//! on from there when the file is the same one.

use chrono::Utc;
use companion_core::config::Config;
use companion_core::dedup::{Deduplicator, DEFAULT_COOLDOWN};
use companion_core::store::{go_time, Store};
use companion_core::sync_prefs::SyncPreferences;
use companion_core::Event;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use telemetry::{ConnectionState, Snapshot, UecBalanceTracker};
use tokio::sync::{mpsc, watch};

/// How often Game.log is read.
const LOG_POLL: Duration = Duration::from_millis(500);
/// How often a missing Game.log is looked for again.
const LOG_SEARCH: Duration = Duration::from_secs(30);
const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(5);
const SNAPSHOT_RETENTION: chrono::Duration = chrono::Duration::hours(24);

const STATE_LOG_PATH: &str = "gamelog.path";
const STATE_LOG_FIRST_LINE: &str = "gamelog.first_line";
const STATE_LOG_OFFSET: &str = "gamelog.offset";

pub struct Options {
    /// The folder holding the config, database and sign-in: normally
    /// `%APPDATA%\SCBridge`.
    pub data_dir: PathBuf,
    /// Folders to read the Go build's `config.yaml` from when the data
    /// folder has none.
    pub legacy_config_dirs: Vec<PathBuf>,
    /// Send events to SC Bridge. Off, events are only stored.
    pub sync: bool,
    /// Serve the local API on this port instead of the configured one.
    pub api_port: Option<u16>,
}

/// Completes when `stop` turns true.
async fn stopped(mut stop: watch::Receiver<bool>) {
    let _ = stop.wait_for(|s| *s).await;
}

/// Runs until `stop` turns true.
pub async fn run(opts: Options, stop: watch::Receiver<bool>) -> io::Result<()> {
    std::fs::create_dir_all(&opts.data_dir)?;
    let (cfg, cfg_from) = Config::load(&opts.data_dir, &opts.legacy_config_dirs);
    match &cfg_from {
        Some(path) => tracing::info!(path = %path.display(), "config loaded"),
        None => tracing::info!("no config file; using the defaults"),
    }
    let prefs = Arc::new(SyncPreferences::load(&opts.data_dir));
    let store = Arc::new(Store::open(&opts.data_dir.join(companion_core::store::FILE_NAME)).map_err(io::Error::other)?);

    let (snapshot_tx, snapshot_rx) = watch::channel(Snapshot::default());
    let (event_tx, event_rx) = mpsc::unbounded_channel::<Event>();

    // Found now as well as by the follower, because the 5.0 passphrase is
    // read from the game profile beside it.
    let configured_log = Some(PathBuf::from(&cfg.log_path)).filter(|p| gamelog::is_log_file(p));
    let game_log = configured_log.clone().or_else(gamelog::detect_game_log);

    let telemetry_client = cfg.telemetry_enabled.then(|| {
        Arc::new(telemetry::Client::new(telemetry::Config {
            host: cfg.telemetry_host.clone(),
            port: cfg.telemetry_port,
            passphrase: Some(cfg.telemetry_passphrase.clone()).filter(|p| !p.is_empty()),
            profile_path: game_log.as_deref().and_then(telemetry::passphrase::profile_attributes_path),
        }))
    });

    let api = localapi::Server::new(
        localapi::Config {
            enabled: cfg.local_api_enabled,
            port: opts.api_port.unwrap_or(cfg.local_api_port),
            hazardous_actions_enabled: cfg.local_api_hazardous_actions_enabled,
        },
        localapi::Deps { snapshot: Some(snapshot_rx.clone()), store: Some(store.clone()), actions: telemetry_client.clone() },
    );
    let live = api.live();

    let otel_cfg = otel::Config { enabled: cfg.otel_enabled, endpoint: cfg.otel_endpoint.clone(), headers: cfg.otel_headers.clone() };
    let exporter = match otel::Exporter::start(&otel_cfg) {
        Ok(exporter) => exporter.map(Arc::new),
        Err(e) => {
            tracing::error!(error = %e, "OTEL export is off");
            None
        }
    };

    let mut tasks = tokio::task::JoinSet::new();
    let events_log = opts.data_dir.join("events.log");
    tasks.spawn(record_events(event_rx, store.clone(), events_log, live.clone(), exporter.clone()));

    {
        // Reading Game.log is plain blocking file I/O, so it gets a thread.
        let (store, events, stop) = (store.clone(), event_tx.clone(), stop.clone());
        std::thread::spawn(move || follow_game_log(game_log, configured_log, &store, &events, &stop));
    }

    match telemetry_client {
        Some(client) => {
            tasks.spawn(run_telemetry(client, snapshot_tx, event_tx.clone(), live, exporter.clone(), stop.clone()));
            tasks.spawn(record_snapshots(store.clone(), snapshot_rx, stop.clone()));
        }
        None => tracing::info!("game telemetry is off in the config"),
    }
    drop(event_tx);

    if opts.sync {
        match credential(&opts.data_dir, &cfg) {
            Some(credential) => {
                let endpoint = cfg.endpoint();
                let client = sync::Client::new(endpoint, credential);
                let (store, prefs, stop) = (store.clone(), prefs.clone(), stop.clone());
                tasks.spawn(async move {
                    tracing::info!(endpoint, "syncing to SC Bridge");
                    if let Err(e) = client.run(&store, |kind| prefs.is_enabled(kind), stopped(stop)).await {
                        tracing::warn!(error = %e, "sync stopped: sign in to SC Bridge again");
                    }
                });
            }
            None => tracing::warn!("sync asked for, but not signed in to SC Bridge"),
        }
    } else {
        tracing::info!("sync is off: events are only stored");
    }

    {
        let stop = stop.clone();
        tasks.spawn(async move {
            if let Err(e) = api.run(stopped(stop)).await {
                tracing::error!(error = %e, "local API could not start; everything else carries on");
            }
        });
    }

    stopped(stop).await;
    // Gives sync its last batch and the API its shutdown.
    let _ = tokio::time::timeout(Duration::from_secs(5), async { while tasks.join_next().await.is_some() {} }).await;
    if let Some(exporter) = exporter {
        // Flushing waits on the network, so not on the async runtime.
        let _ = tokio::task::spawn_blocking(move || exporter.shutdown()).await;
    }
    Ok(())
}

fn credential(data_dir: &Path, cfg: &Config) -> Option<sync::Credential> {
    if let Some(auth) = sync::AuthInfo::load(data_dir) {
        return Some(sync::Credential::Session(auth.session_token));
    }
    (!cfg.api_token.is_empty()).then(|| {
        tracing::warn!("using the old api_token from config.yaml; Connect to SC Bridge replaces it");
        sync::Credential::ApiKey(cfg.api_token.clone())
    })
}

async fn record_events(
    mut events: mpsc::UnboundedReceiver<Event>,
    store: Arc<Store>,
    events_log: PathBuf,
    live: localapi::Live,
    exporter: Option<Arc<otel::Exporter>>,
) {
    let mut dedup = Deduplicator::new(DEFAULT_COOLDOWN);
    let mut log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&events_log)
        .inspect_err(|e| tracing::error!(path = %events_log.display(), error = %e, "can't open events.log"))
        .ok();
    while let Some(event) = events.recv().await {
        if dedup.is_duplicate(&event) {
            continue;
        }
        if let Err(e) = store.insert_event(&event) {
            tracing::error!(kind = event.kind, error = %e, "storing event failed");
        }
        if let Some(file) = &mut log_file {
            let line = serde_json::json!({
                "type": event.kind,
                "source": event.source.as_str(),
                "timestamp": go_time(event.timestamp.unwrap_or_else(Utc::now)),
                "data": event.data,
            });
            if let Err(e) = writeln!(file, "{line}") {
                tracing::warn!(error = %e, "writing events.log failed");
            }
        }
        live.publish_event(&event);
        if let Some(exporter) = &exporter {
            exporter.event(&event);
        }
        tracing::info!(kind = event.kind, source = event.source.as_str(), "event");
    }
}

/// The first line of a Game.log. The game starts a new file each launch and
/// its first line holds the launch time, so it tells one file from the next.
fn first_line(path: &Path) -> String {
    let mut line = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = io::BufReader::new(file).read_until(b'\n', &mut line);
    }
    String::from_utf8_lossy(&line).trim_end().to_string()
}

/// Where to start reading: the saved position when it belongs to this very
/// file, otherwise the last login.
fn start_tailer(path: &Path, store: &Store) -> gamelog::Tailer {
    let mut tailer = gamelog::Tailer::new(path);
    let state = |key| store.get_state(key).ok().flatten();
    let same_file = state(STATE_LOG_PATH).as_deref() == Some(&*path.display().to_string())
        && state(STATE_LOG_FIRST_LINE).as_deref() == Some(&*first_line(path));
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let saved = same_file.then(|| state(STATE_LOG_OFFSET)?.parse::<u64>().ok()).flatten().filter(|&at| at <= len);
    match saved {
        Some(at) => {
            tracing::info!(offset = at, "carrying on where the last run stopped");
            tailer.resume_at(at);
        }
        None => {
            if let Err(e) = tailer.seek_to_last_session() {
                tracing::warn!(error = %e, "couldn't find the last session in Game.log; reading new lines only");
            }
        }
    }
    tailer
}

fn follow_game_log(
    found: Option<PathBuf>,
    configured: Option<PathBuf>,
    store: &Store,
    events: &mpsc::UnboundedSender<Event>,
    stop: &watch::Receiver<bool>,
) {
    let running = || !*stop.borrow();
    let mut found = found;
    let path = loop {
        if let Some(path) = found.take() {
            break path;
        }
        tracing::warn!("no Game.log found; looking again in 30 seconds");
        if !sleep_while(running, LOG_SEARCH) {
            return;
        }
        found = configured.clone().or_else(gamelog::detect_game_log);
    };
    tracing::info!(path = %path.display(), "following Game.log");

    let mut tailer = start_tailer(&path, store);
    let mut saved = None;
    while running() {
        match tailer.poll() {
            Ok(new) => {
                for event in new {
                    let _ = events.send(event);
                }
                let at = tailer.offset();
                if saved != Some(at) {
                    // A new launch rewrites the file, and its first line with it.
                    let _ = store.set_state(STATE_LOG_PATH, &path.display().to_string());
                    let _ = store.set_state(STATE_LOG_FIRST_LINE, &first_line(&path));
                    let _ = store.set_state(STATE_LOG_OFFSET, &at.to_string());
                    saved = Some(at);
                }
            }
            Err(e) => tracing::debug!(error = %e, "Game.log unreadable for now"),
        }
        sleep_while(running, LOG_POLL);
    }
}

/// Sleeps for `total`, waking early when `running` turns false. Says whether
/// it is still running.
fn sleep_while(running: impl Fn() -> bool, total: Duration) -> bool {
    let step = Duration::from_millis(100);
    let mut left = total;
    while running() && !left.is_zero() {
        let nap = step.min(left);
        std::thread::sleep(nap);
        left -= nap;
    }
    running()
}

async fn run_telemetry(
    client: Arc<telemetry::Client>,
    snapshots: watch::Sender<Snapshot>,
    events: mpsc::UnboundedSender<Event>,
    live: localapi::Live,
    exporter: Option<Arc<otel::Exporter>>,
    stop: watch::Receiver<bool>,
) {
    let mut uec = UecBalanceTracker::new();
    let on_frame = |frame: telemetry::pb::TelemetryStreamResponse| {
        let snap = Snapshot::from_frame(&frame);
        live.publish_state(&snap);
        if let Some(exporter) = &exporter {
            exporter.state(&snap);
        }
        snapshots.send_replace(snap);
        for event in telemetry::translate_events(&frame) {
            let _ = events.send(event);
        }
        if let Some(event) = uec.observe(&frame) {
            let _ = events.send(event);
        }
    };
    let on_state = |state: ConnectionState| {
        tracing::info!(?state, "game telemetry");
        if state != ConnectionState::Connected {
            snapshots.send_modify(|s| s.connected = false);
        }
    };
    tokio::select! {
        _ = client.run(on_frame, on_state) => {}
        _ = stopped(stop) => {}
    }
}

async fn record_snapshots(store: Arc<Store>, snapshots: watch::Receiver<Snapshot>, stop: watch::Receiver<bool>) {
    let mut ticker = tokio::time::interval(SNAPSHOT_INTERVAL);
    ticker.tick().await;
    let stop = stopped(stop);
    tokio::pin!(stop);
    loop {
        tokio::select! {
            _ = &mut stop => return,
            _ = ticker.tick() => {}
        }
        // Only state from a live connection is worth keeping.
        let snap = snapshots.borrow().clone();
        if !snap.connected {
            continue;
        }
        let now = Utc::now();
        let json = match serde_json::to_string(&snap) {
            Ok(json) => json,
            Err(e) => {
                tracing::error!(error = %e, "telemetry snapshot did not serialise");
                continue;
            }
        };
        if let Err(e) = store.insert_telemetry_snapshot(now, &json) {
            tracing::error!(error = %e, "storing telemetry snapshot failed");
            continue;
        }
        if let Err(e) = store.prune_telemetry_snapshots_older_than(now - SNAPSHOT_RETENTION) {
            tracing::error!(error = %e, "pruning telemetry snapshots failed");
        }
    }
}

#[cfg(test)]
mod tests;
