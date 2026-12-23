//! Reads an existing data folder the way the Rust build will: config, sync
//! preferences and database, plus Game.log detection. Point it at a COPY of
//! `%APPDATA%\SCBridge`: opening the database creates its tables if missing.
//! Secrets are never printed.
//!
//! cargo run -p gamelog --example check_data -- <copy-of-data-folder> [legacy-config-folder]

use companion_core::config::Config;
use companion_core::store::Store;
use companion_core::sync_prefs::SyncPreferences;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let data = PathBuf::from(args.next().expect("usage: check_data <data-folder> [legacy-config-folder]"));
    let legacy: Vec<PathBuf> = args.map(PathBuf::from).collect();

    println!("Game.log found: {:?}", gamelog::detect_game_log());

    let (cfg, from) = Config::load(&data, &legacy);
    println!("config from {from:?}:\n{cfg:#?}");

    let prefs = SyncPreferences::load(&data);
    let on: Vec<_> = prefs.sync_enabled.iter().filter(|(_, on)| **on).map(|(k, _)| k.as_str()).collect();
    println!("sync preferences: {} types on: {on:?}", on.len());

    let store = Store::open(&data.join(companion_core::store::FILE_NAME)).expect("open database");
    println!("events: {}", store.total_events().unwrap());
    for (kind, n) in store.event_counts().unwrap().iter().take(12) {
        println!("  {kind:<32} {n}");
    }
    let unsynced = store.unsynced_events(100_000).unwrap();
    println!("unsynced: {}", unsynced.len());

    let all = store.events_since(chrono::DateTime::UNIX_EPOCH, &[], 1_000_000).unwrap();
    let unreadable = all
        .iter()
        .filter(|e| serde_json::from_str::<std::collections::BTreeMap<String, String>>(&e.data_json).is_err())
        .count();
    println!("rows whose data the Rust build cannot read: {unreadable} of {}", all.len());
    // Go stores an event with no time of its own as 0001-01-01, which sorts
    // before any real time, so time queries never return it.
    let total = store.total_events().unwrap() as usize;
    println!("rows with no time, left out of time queries: {}", total - all.len());
    for e in all.iter().take(3) {
        println!("  newest: #{} {} {} {}", e.id, e.kind, e.source, e.timestamp);
    }
    let snaps = store.telemetry_snapshots_since(chrono::DateTime::UNIX_EPOCH).unwrap();
    println!("telemetry snapshots: {}", snaps.len());
}
