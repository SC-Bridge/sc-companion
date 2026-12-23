//! The local SQLite database, `companion.db` in the data folder. The schema
//! and the text written into it match the Go build, so either build can open
//! a database the other wrote.

use crate::Event;
use chrono::{DateTime, Timelike, Utc};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

pub use rusqlite::Error;
pub type Result<T> = rusqlite::Result<T>;

pub const FILE_NAME: &str = "companion.db";

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS events (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        type       TEXT    NOT NULL,
        source     TEXT    NOT NULL,
        timestamp  TEXT    NOT NULL,
        data_json  TEXT    NOT NULL,
        synced     INTEGER NOT NULL DEFAULT 0,
        created_at TEXT    NOT NULL DEFAULT (datetime('now'))
    );

    CREATE INDEX IF NOT EXISTS idx_events_type ON events(type);
    CREATE INDEX IF NOT EXISTS idx_events_synced ON events(synced) WHERE synced = 0;
    CREATE INDEX IF NOT EXISTS idx_events_timestamp ON events(timestamp);

    CREATE TABLE IF NOT EXISTS state (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_at TEXT NOT NULL DEFAULT (datetime('now'))
    );

    CREATE TABLE IF NOT EXISTS sync_cursor (
        id         INTEGER PRIMARY KEY CHECK (id = 1),
        last_event_id INTEGER NOT NULL DEFAULT 0,
        updated_at TEXT NOT NULL DEFAULT (datetime('now'))
    );

    INSERT OR IGNORE INTO sync_cursor (id, last_event_id) VALUES (1, 0);

    -- Continuous telemetry state, sampled and pruned: not the events table.
    CREATE TABLE IF NOT EXISTS telemetry_snapshots (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        captured_at TEXT    NOT NULL,
        data_json   TEXT    NOT NULL
    );

    CREATE INDEX IF NOT EXISTS idx_telemetry_snapshots_captured_at ON telemetry_snapshots(captured_at);
";

/// An `events` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEvent {
    pub id: i64,
    pub kind: String,
    pub source: String,
    pub timestamp: String,
    pub data_json: String,
}

/// A `telemetry_snapshots` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSnapshot {
    pub id: i64,
    pub captured_at: String,
    pub data_json: String,
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens, or creates, the database at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        // WAL lets the UI read while events are written. The busy timeout
        // covers the Go build holding the file during the changeover.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let conn = self.conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&conn)
    }

    /// Stores an event and returns its row id. An event with no time of its
    /// own is stored at the time it was read.
    pub fn insert_event(&self, event: &Event) -> Result<i64> {
        let timestamp = go_time(event.timestamp.unwrap_or_else(Utc::now));
        let data = serde_json::to_string(&event.data).expect("string map serialises");
        self.with(|c| {
            c.execute(
                "INSERT INTO events (type, source, timestamp, data_json) VALUES (?1, ?2, ?3, ?4)",
                params![event.kind, event.source.as_str(), timestamp, data],
            )?;
            Ok(c.last_insert_rowid())
        })
    }

    pub fn set_state(&self, key: &str, value: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO state (key, value, updated_at) VALUES (?1, ?2, datetime('now'))
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![key, value],
            )
            .map(drop)
        })
    }

    pub fn get_state(&self, key: &str) -> Result<Option<String>> {
        self.with(|c| c.query_row("SELECT value FROM state WHERE key = ?1", [key], |r| r.get(0)).optional())
    }

    /// Events not yet sent to SC Bridge, oldest first.
    pub fn unsynced_events(&self, limit: usize) -> Result<Vec<StoredEvent>> {
        self.with(|c| {
            let mut q = c.prepare(
                "SELECT id, type, source, timestamp, data_json FROM events WHERE synced = 0 ORDER BY id LIMIT ?1",
            )?;
            q.query_map([limit as i64], stored_event)?.collect()
        })
    }

    /// Events at or after `since`, newest first, at most `limit`, only of
    /// `kinds` when it isn't empty. For local readers; the sync preferences
    /// play no part.
    pub fn events_since(&self, since: DateTime<Utc>, kinds: &[&str], limit: usize) -> Result<Vec<StoredEvent>> {
        let mut sql = String::from("SELECT id, type, source, timestamp, data_json FROM events WHERE timestamp >= ?");
        let mut args: Vec<String> = vec![go_time(since)];
        if !kinds.is_empty() {
            sql.push_str(" AND type IN (");
            sql.push_str(&vec!["?"; kinds.len()].join(","));
            sql.push(')');
            args.extend(kinds.iter().map(|k| k.to_string()));
        }
        sql.push_str(" ORDER BY id DESC LIMIT ?");
        args.push(limit.to_string());
        self.with(|c| c.prepare(&sql)?.query_map(params_from_iter(args), stored_event)?.collect())
    }

    /// Marks every event up to and including `up_to` as sent.
    pub fn mark_synced(&self, up_to: i64) -> Result<()> {
        self.with(|c| c.execute("UPDATE events SET synced = 1 WHERE id <= ?1 AND synced = 0", [up_to]).map(drop))
    }

    /// How many events of each type are stored, most first.
    pub fn event_counts(&self) -> Result<Vec<(String, i64)>> {
        self.with(|c| {
            let mut q = c.prepare("SELECT type, COUNT(*) FROM events GROUP BY type ORDER BY COUNT(*) DESC")?;
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
    }

    pub fn total_events(&self) -> Result<i64> {
        self.with(|c| c.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0)))
    }

    /// Stores a sample of continuous telemetry state, already turned into JSON.
    pub fn insert_telemetry_snapshot(&self, captured_at: DateTime<Utc>, data_json: &str) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO telemetry_snapshots (captured_at, data_json) VALUES (?1, ?2)",
                params![go_time(captured_at), data_json],
            )
            .map(drop)
        })
    }

    pub fn prune_telemetry_snapshots_older_than(&self, cutoff: DateTime<Utc>) -> Result<()> {
        self.with(|c| c.execute("DELETE FROM telemetry_snapshots WHERE captured_at < ?1", [go_time(cutoff)]).map(drop))
    }

    /// Snapshots at or after `since`, oldest first.
    pub fn telemetry_snapshots_since(&self, since: DateTime<Utc>) -> Result<Vec<StoredSnapshot>> {
        self.with(|c| {
            let mut q = c.prepare(
                "SELECT id, captured_at, data_json FROM telemetry_snapshots WHERE captured_at >= ?1 ORDER BY id",
            )?;
            q.query_map([go_time(since)], |r| {
                Ok(StoredSnapshot { id: r.get(0)?, captured_at: r.get(1)?, data_json: r.get(2)? })
            })?
            .collect()
        })
    }
}

fn stored_event(r: &rusqlite::Row) -> Result<StoredEvent> {
    Ok(StoredEvent { id: r.get(0)?, kind: r.get(1)?, source: r.get(2)?, timestamp: r.get(3)?, data_json: r.get(4)? })
}

/// A UTC time written the way Go's `time.RFC3339Nano` writes it: trailing
/// zeros of the fraction dropped, and no fraction at all when it is zero.
/// Times are compared as text in the database, so both builds must agree.
pub fn go_time(t: DateTime<Utc>) -> String {
    let base = t.format("%Y-%m-%dT%H:%M:%S").to_string();
    let nanos = t.nanosecond() % 1_000_000_000;
    if nanos == 0 {
        return format!("{base}Z");
    }
    let fraction = format!("{nanos:09}");
    format!("{base}.{}Z", fraction.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Source;
    use chrono::{Duration as Span, TimeZone};

    fn base() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 27, 12, 0, 0).unwrap()
    }

    fn event(kind: &'static str, at: DateTime<Utc>) -> Event {
        Event::new(kind, Source::Log, Some(at))
    }

    #[test]
    fn times_match_go() {
        assert_eq!(go_time(base()), "2026-11-27T12:00:00Z");
        assert_eq!(go_time(base() + Span::milliseconds(120)), "2026-11-27T12:00:00.12Z");
        assert_eq!(go_time(base() + Span::nanoseconds(849_000_001)), "2026-11-27T12:00:00.849000001Z");
    }

    #[test]
    fn events_since_filters_by_time_type_and_limit() {
        let s = Store::open_in_memory().unwrap();
        s.insert_event(&event("ship_boarded", base())).unwrap();
        s.insert_event(&event("ship_exited", base() + Span::hours(1))).unwrap();
        s.insert_event(&event("money_sent", base() + Span::hours(2))).unwrap();

        let got = s.events_since(base() + Span::minutes(30), &[], 10).unwrap();
        let kinds: Vec<_> = got.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["money_sent", "ship_exited"]);

        let epoch = DateTime::<Utc>::UNIX_EPOCH;
        let got = s.events_since(epoch, &["money_sent"], 10).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, "money_sent");

        assert_eq!(s.events_since(epoch, &[], 1).unwrap().len(), 1);
    }

    #[test]
    fn event_row_matches_go() {
        let s = Store::open_in_memory().unwrap();
        let e = event("money_sent", base() + Span::milliseconds(849)).with("amount", "200").with("recipient", "A \"B\"");
        let id = s.insert_event(&e).unwrap();
        let row = &s.unsynced_events(10).unwrap()[0];
        assert_eq!(row.id, id);
        assert_eq!(row.source, "log");
        assert_eq!(row.timestamp, "2026-11-27T12:00:00.849Z");
        let data: std::collections::BTreeMap<String, String> = serde_json::from_str(&row.data_json).unwrap();
        assert_eq!(data["recipient"], "A \"B\"");
    }

    #[test]
    fn event_without_a_time_is_stored_at_read_time() {
        let s = Store::open_in_memory().unwrap();
        let before = Utc::now() - Span::seconds(1);
        s.insert_event(&Event::new("qt_arrived", Source::Log, None)).unwrap();
        assert_eq!(s.events_since(before, &[], 10).unwrap().len(), 1);
    }

    #[test]
    fn sync_marking() {
        let s = Store::open_in_memory().unwrap();
        let a = s.insert_event(&event("ship_boarded", base())).unwrap();
        s.insert_event(&event("ship_exited", base())).unwrap();
        s.mark_synced(a).unwrap();
        let left = s.unsynced_events(10).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].kind, "ship_exited");
    }

    #[test]
    fn counts_and_state() {
        let s = Store::open_in_memory().unwrap();
        s.insert_event(&event("ship_boarded", base())).unwrap();
        s.insert_event(&event("ship_boarded", base())).unwrap();
        s.insert_event(&event("ship_exited", base())).unwrap();
        assert_eq!(s.total_events().unwrap(), 3);
        assert_eq!(s.event_counts().unwrap()[0], ("ship_boarded".to_string(), 2));

        assert_eq!(s.get_state("handle").unwrap(), None);
        s.set_state("handle", "A").unwrap();
        s.set_state("handle", "B").unwrap();
        assert_eq!(s.get_state("handle").unwrap().as_deref(), Some("B"));
    }

    #[test]
    fn telemetry_snapshots_query_and_prune() {
        let s = Store::open_in_memory().unwrap();
        s.insert_telemetry_snapshot(base(), r#"{"shipName":"old"}"#).unwrap();
        s.insert_telemetry_snapshot(base() + Span::hours(2), r#"{"shipName":"new"}"#).unwrap();

        let got = s.telemetry_snapshots_since(base() + Span::minutes(30)).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].data_json, r#"{"shipName":"new"}"#);

        s.prune_telemetry_snapshots_older_than(base() + Span::hours(1)).unwrap();
        let all = s.telemetry_snapshots_since(DateTime::<Utc>::UNIX_EPOCH).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].data_json, r#"{"shipName":"new"}"#);
    }

    #[test]
    fn reopening_keeps_rows() {
        let path = std::env::temp_dir().join(format!("core-store-{}.db", std::process::id()));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        Store::open(&path).unwrap().insert_event(&event("ship_boarded", base())).unwrap();
        assert_eq!(Store::open(&path).unwrap().total_events().unwrap(), 1);
    }
}
