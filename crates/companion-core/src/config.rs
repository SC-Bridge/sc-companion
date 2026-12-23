//! `config.yaml`: the same keys and defaults as the Go build.
//!
//! The Go build reads `config.yaml` from whatever folder it was started in.
//! This build keeps it in the data folder, and reads the old one once when
//! the data folder has none.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "config.yaml";

pub const PRODUCTION_API: &str = "https://scbridge.app/api";
pub const STAGING_API: &str = "https://staging.scbridge.app/api";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Game.log to read. Empty means find it.
    pub log_path: String,
    pub api_endpoint: String,
    /// The old way to sign in. Connect to SC Bridge replaces it.
    pub api_token: String,
    /// `production` or `staging`.
    pub environment: String,
    pub minimize_to_tray: bool,

    pub telemetry_enabled: bool,
    pub telemetry_host: String,
    pub telemetry_port: u16,
    /// Sent instead of the passphrase saved in the game profile. Empty means
    /// read it from the profile.
    pub telemetry_passphrase: String,

    /// The local HTTP and WebSocket API, on 127.0.0.1 only.
    pub local_api_enabled: bool,
    pub local_api_port: u16,
    /// Allows the hazardous game actions (self-destruct, eject and so on)
    /// through the local API's arm-and-confirm flow.
    pub local_api_hazardous_actions_enabled: bool,

    pub otel_enabled: bool,
    pub otel_endpoint: String,
    pub otel_headers: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            log_path: String::new(),
            api_endpoint: PRODUCTION_API.into(),
            api_token: String::new(),
            environment: "production".into(),
            minimize_to_tray: false,
            telemetry_enabled: true,
            telemetry_host: "127.0.0.1".into(),
            telemetry_port: 2942,
            telemetry_passphrase: String::new(),
            local_api_enabled: true,
            local_api_port: 7942,
            local_api_hazardous_actions_enabled: false,
            otel_enabled: false,
            otel_endpoint: String::new(),
            otel_headers: BTreeMap::new(),
        }
    }
}

/// Leaves the token, passphrase and OTEL headers out of logs.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let hidden = |s: &str| if s.is_empty() { "" } else { "<set>" };
        f.debug_struct("Config")
            .field("log_path", &self.log_path)
            .field("api_endpoint", &self.api_endpoint)
            .field("api_token", &hidden(&self.api_token))
            .field("environment", &self.environment)
            .field("minimize_to_tray", &self.minimize_to_tray)
            .field("telemetry_enabled", &self.telemetry_enabled)
            .field("telemetry_host", &self.telemetry_host)
            .field("telemetry_port", &self.telemetry_port)
            .field("telemetry_passphrase", &hidden(&self.telemetry_passphrase))
            .field("local_api_enabled", &self.local_api_enabled)
            .field("local_api_port", &self.local_api_port)
            .field("local_api_hazardous_actions_enabled", &self.local_api_hazardous_actions_enabled)
            .field("otel_enabled", &self.otel_enabled)
            .field("otel_endpoint", &self.otel_endpoint)
            .field("otel_headers", &self.otel_headers.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Config {
    /// Reads a config file. Keys it doesn't set keep their defaults.
    pub fn read(path: &Path) -> io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        let mut cfg: Config = if text.trim().is_empty() {
            Config::default()
        } else {
            serde_yaml_ng::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
        };
        if cfg.environment.is_empty() {
            cfg.environment = "production".into();
        }
        Ok(cfg)
    }

    /// The config in the data folder, else the Go build's `config.yaml` in
    /// one of `legacy_dirs`, else the defaults. Returns where it came from.
    pub fn load(data_dir: &Path, legacy_dirs: &[PathBuf]) -> (Self, Option<PathBuf>) {
        std::iter::once(data_dir.to_path_buf())
            .chain(legacy_dirs.iter().cloned())
            .map(|dir| dir.join(FILE_NAME))
            .find_map(|path| Config::read(&path).ok().map(|cfg| (cfg, Some(path))))
            .unwrap_or((Config::default(), None))
    }

    /// Writes the config to the data folder.
    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        let yaml = serde_yaml_ng::to_string(self).map_err(io::Error::other)?;
        std::fs::write(data_dir.join(FILE_NAME), yaml)
    }

    /// The SC Bridge API for the chosen environment.
    pub fn endpoint(&self) -> &'static str {
        endpoint_for_env(&self.environment)
    }
}

pub fn endpoint_for_env(environment: &str) -> &'static str {
    if environment == "staging" { STAGING_API } else { PRODUCTION_API }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("core-config-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn old_go_file_keeps_defaults_for_missing_keys() {
        // The shape an early Go build wrote, before the telemetry keys existed.
        let dir = temp_dir("old");
        std::fs::write(
            dir.join(FILE_NAME),
            "log_path: \"\"\napi_endpoint: https://scbridge.app/api\napi_token: \"\"\nenvironment: production\nminimize_to_tray: true\n",
        )
        .unwrap();
        let cfg = Config::read(&dir.join(FILE_NAME)).unwrap();
        assert!(cfg.minimize_to_tray);
        assert!(cfg.telemetry_enabled);
        assert_eq!(cfg.telemetry_port, 2942);
        assert_eq!(cfg.local_api_port, 7942);
    }

    #[test]
    fn empty_environment_means_production() {
        let dir = temp_dir("env");
        std::fs::write(dir.join(FILE_NAME), "environment: \"\"\n").unwrap();
        let cfg = Config::read(&dir.join(FILE_NAME)).unwrap();
        assert_eq!(cfg.environment, "production");
        assert_eq!(cfg.endpoint(), PRODUCTION_API);
    }

    #[test]
    fn data_folder_wins_then_legacy_then_defaults() {
        let data = temp_dir("data");
        let legacy = temp_dir("legacy");
        assert_eq!(Config::load(&data, std::slice::from_ref(&legacy)), (Config::default(), None));

        std::fs::write(legacy.join(FILE_NAME), "environment: staging\n").unwrap();
        let (cfg, from) = Config::load(&data, std::slice::from_ref(&legacy));
        assert_eq!(cfg.endpoint(), STAGING_API);
        assert_eq!(from, Some(legacy.join(FILE_NAME)));

        let mine = Config { log_path: r"D:\SC\LIVE\Game.log".into(), ..Config::default() };
        mine.save(&data).unwrap();
        let (cfg, from) = Config::load(&data, std::slice::from_ref(&legacy));
        assert_eq!(cfg, mine);
        assert_eq!(from, Some(data.join(FILE_NAME)));
    }

    #[test]
    fn debug_hides_secrets() {
        let cfg = Config {
            api_token: "tok-123".into(),
            telemetry_passphrase: "pilot-vanguard-missile".into(),
            otel_headers: [("Authorization".to_string(), "Bearer x".to_string())].into(),
            ..Config::default()
        };
        let shown = format!("{cfg:?}");
        assert!(!shown.contains("tok-123"));
        assert!(!shown.contains("pilot-vanguard-missile"));
        assert!(!shown.contains("Bearer x"));
    }
}
