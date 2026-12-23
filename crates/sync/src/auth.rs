//! `auth.json` in the data folder: the session SC Bridge gave this
//! companion. The same keys as the Go build, so a player stays signed in
//! across the changeover.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

pub const FILE_NAME: &str = "auth.json";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthInfo {
    pub session_token: String,
    #[serde(default)]
    pub handle: String,
    #[serde(default)]
    pub connected_at: String,
    #[serde(default)]
    pub endpoint: String,
}

/// Leaves the token out of logs.
impl std::fmt::Debug for AuthInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthInfo")
            .field("session_token", &"<set>")
            .field("handle", &self.handle)
            .field("connected_at", &self.connected_at)
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

impl AuthInfo {
    /// A session just handed over by SC Bridge.
    pub fn new(session_token: String, endpoint: &str) -> Self {
        Self {
            session_token,
            handle: String::new(),
            connected_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            endpoint: endpoint.to_string(),
        }
    }

    /// The saved session, or `None` when there is none or it can't be read.
    pub fn load(data_dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(data_dir.join(FILE_NAME)).ok()?;
        let info: AuthInfo = serde_json::from_str(&text).ok()?;
        (!info.session_token.is_empty()).then_some(info)
    }

    pub fn save(&self, data_dir: &Path) -> io::Result<()> {
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        std::fs::write(data_dir.join(FILE_NAME), json)
    }

    /// Signs out: removes the saved session. Nothing to remove is fine.
    pub fn clear(data_dir: &Path) -> io::Result<()> {
        match std::fs::remove_file(data_dir.join(FILE_NAME)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sync-auth-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_the_go_file() {
        let dir = temp_dir("go");
        std::fs::write(
            dir.join(FILE_NAME),
            "{\n  \"session_token\": \"tok\",\n  \"handle\": \"\",\n  \"connected_at\": \"2026-11-27T12:00:00Z\",\n  \"endpoint\": \"https://scbridge.app/api\"\n}",
        )
        .unwrap();
        let info = AuthInfo::load(&dir).unwrap();
        assert_eq!(info.session_token, "tok");
        assert_eq!(info.endpoint, "https://scbridge.app/api");
    }

    #[test]
    fn empty_token_or_bad_file_is_signed_out() {
        let dir = temp_dir("empty");
        assert!(AuthInfo::load(&dir).is_none());
        std::fs::write(dir.join(FILE_NAME), "{\"session_token\": \"\"}").unwrap();
        assert!(AuthInfo::load(&dir).is_none());
        std::fs::write(dir.join(FILE_NAME), "not json").unwrap();
        assert!(AuthInfo::load(&dir).is_none());
    }

    #[test]
    fn save_load_clear() {
        let dir = temp_dir("roundtrip");
        let info = AuthInfo::new("tok".into(), "https://staging.scbridge.app/api");
        info.save(&dir).unwrap();
        assert_eq!(AuthInfo::load(&dir), Some(info.clone()));
        assert!(!format!("{info:?}").contains("tok\""));
        AuthInfo::clear(&dir).unwrap();
        AuthInfo::clear(&dir).unwrap();
        assert!(AuthInfo::load(&dir).is_none());
    }
}
