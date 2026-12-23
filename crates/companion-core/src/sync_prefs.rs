//! Which event types sync to SC Bridge. Everything else stays on this PC.
//!
//! The player's choices live in `sync-preferences.json` in the data folder,
//! the same file and shape the Go build uses. This is the only list that
//! decides syncing: the Go build also had a `SyncWorthyTypes` list, but
//! nothing read it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

pub const FILE_NAME: &str = "sync-preferences.json";

/// Types that sync until the player says otherwise: the Go build's defaults,
/// plus the aUEC balance change that plan 07 of the telemetry bridge added
/// to the allowlist but never to these defaults.
pub const DEFAULT_SYNCED: &[&str] = &[
    // Session
    "player_login",
    "server_joined",
    // Ship activity
    "ship_boarded",
    "ship_exited",
    "insurance_claim",
    "insurance_claim_complete",
    // Mission lifecycle
    "contract_accepted",
    "contract_completed",
    "contract_failed",
    "mission_ended",
    // Location
    "location_change",
    "jurisdiction_entered",
    // Economy
    "money_sent",
    "fined",
    "transaction_complete",
    "rewards_earned",
    "refinery_complete",
    "telemetry_uec_balance_changed",
    // Combat and health
    "fatal_collision",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPreferences {
    pub sync_enabled: BTreeMap<String, bool>,
}

impl Default for SyncPreferences {
    fn default() -> Self {
        Self { sync_enabled: DEFAULT_SYNCED.iter().map(|t| (t.to_string(), true)).collect() }
    }
}

impl SyncPreferences {
    /// The saved preferences, or the defaults when the file is missing or
    /// unreadable, as the Go build does.
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(data_dir.join(FILE_NAME))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<SyncPreferences>(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        std::fs::write(data_dir.join(FILE_NAME), json)
    }

    /// Whether this event type syncs. A type the file doesn't mention stays
    /// on this PC.
    pub fn is_enabled(&self, kind: &str) -> bool {
        self.sync_enabled.get(kind).copied().unwrap_or(false)
    }

    pub fn set(&mut self, kind: &str, enabled: bool) {
        self.sync_enabled.insert(kind.to_string(), enabled);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("core-prefs-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn defaults_sync_the_allowlist_only() {
        let p = SyncPreferences::default();
        assert!(p.is_enabled("ship_boarded"));
        assert!(p.is_enabled("telemetry_uec_balance_changed"));
        assert!(!p.is_enabled("player_spawned"));
        assert!(!p.is_enabled("telemetry_actor_dead"));
    }

    #[test]
    fn reads_the_go_build_file() {
        let dir = temp_dir("go");
        std::fs::write(
            dir.join(FILE_NAME),
            "{\n  \"sync_enabled\": {\n    \"hangar_ready\": true,\n    \"ship_boarded\": false\n  }\n}",
        )
        .unwrap();
        let p = SyncPreferences::load(&dir);
        assert!(p.is_enabled("hangar_ready"));
        assert!(!p.is_enabled("ship_boarded"));
        // A file the player saved keeps its own choices: no defaults are mixed in.
        assert!(!p.is_enabled("player_login"));
    }

    #[test]
    fn missing_or_broken_file_gives_defaults() {
        let dir = temp_dir("missing");
        assert_eq!(SyncPreferences::load(&dir), SyncPreferences::default());
        std::fs::write(dir.join(FILE_NAME), "not json").unwrap();
        assert_eq!(SyncPreferences::load(&dir), SyncPreferences::default());
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = temp_dir("round");
        let mut p = SyncPreferences::default();
        p.set("hangar_ready", true);
        p.set("money_sent", false);
        p.save(&dir).unwrap();
        assert_eq!(SyncPreferences::load(&dir), p);
    }
}
