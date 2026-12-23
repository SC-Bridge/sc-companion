//! Types shared by every part of the SC Bridge Companion: the event, the
//! local database, the config and the sync preferences.

pub mod config;
pub mod dedup;
pub mod store;
pub mod sync_prefs;

use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The data folder: `%APPDATA%\SCBridge`, the same as the Go build.
pub fn data_dir() -> PathBuf {
    if let Some(app_data) = std::env::var_os("APPDATA") {
        return PathBuf::from(app_data).join("SCBridge");
    }
    std::env::home_dir().unwrap_or_default().join(".scbridge")
}

/// Where an event was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// A line of `Game.log`.
    Log,
    /// The game's local telemetry stream.
    Telemetry,
}

impl Source {
    /// The name stored in the database and sent to SC Bridge.
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Log => "log",
            Source::Telemetry => "telemetry",
        }
    }
}

/// One thing that happened in the game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// Event type, e.g. `ship_boarded`. These names are stored and synced,
    /// so they never change once released.
    pub kind: &'static str,
    pub source: Source,
    /// When it happened by the game's clock, when the game said.
    pub timestamp: Option<DateTime<Utc>>,
    pub data: BTreeMap<&'static str, String>,
}

impl Event {
    pub fn new(kind: &'static str, source: Source, timestamp: Option<DateTime<Utc>>) -> Self {
        Self { kind, source, timestamp, data: BTreeMap::new() }
    }

    pub fn with(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.data.insert(key, value.into());
        self
    }

    /// A field's value, or "" when the event has no such field.
    pub fn get(&self, key: &str) -> &str {
        self.data.get(key).map_or("", String::as_str)
    }
}
