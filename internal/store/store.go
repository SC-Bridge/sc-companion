package store

import (
	"database/sql"
	"fmt"
	"log/slog"
	"strings"
	"time"

	"github.com/SC-Bridge/sc-companion/internal/events"
	_ "modernc.org/sqlite"
)

// Store persists events to a local SQLite database.
type Store struct {
	db *sql.DB
}

// New opens (or creates) a SQLite database at the given path.
func New(dbPath string) (*Store, error) {
	db, err := sql.Open("sqlite", dbPath)
	if err != nil {
		return nil, fmt.Errorf("open db: %w", err)
	}

	// WAL mode for concurrent reads during writes
	if _, err := db.Exec("PRAGMA journal_mode=WAL"); err != nil {
		return nil, fmt.Errorf("set WAL: %w", err)
	}

	s := &Store{db: db}
	if err := s.migrate(); err != nil {
		return nil, fmt.Errorf("migrate: %w", err)
	}
	return s, nil
}

// Close closes the database.
func (s *Store) Close() error {
	return s.db.Close()
}

func (s *Store) migrate() error {
	_, err := s.db.Exec(`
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

		-- Continuous telemetry state (shields, fuel, FPS, ...), periodically
		-- sampled and pruned — deliberately NOT the events table. A frame
		-- arrives many times a second; an occurrence happens once. See
		-- docs/telemetry-bridge/design.md § Telemetry: discrete events vs.
		-- continuous state.
		CREATE TABLE IF NOT EXISTS telemetry_snapshots (
			id          INTEGER PRIMARY KEY AUTOINCREMENT,
			captured_at TEXT    NOT NULL,
			data_json   TEXT    NOT NULL
		);

		CREATE INDEX IF NOT EXISTS idx_telemetry_snapshots_captured_at ON telemetry_snapshots(captured_at);
	`)
	return err
}

// InsertEvent stores a parsed event.
func (s *Store) InsertEvent(evt events.Event) (int64, error) {
	ts := evt.Timestamp.UTC().Format(time.RFC3339Nano)
	dataJSON := mapToJSON(evt.Data)

	result, err := s.db.Exec(
		"INSERT INTO events (type, source, timestamp, data_json) VALUES (?, ?, ?, ?)",
		evt.Type, evt.Source, ts, dataJSON,
	)
	if err != nil {
		return 0, err
	}
	return result.LastInsertId()
}

// SetState upserts a key-value pair in the state table.
func (s *Store) SetState(key, value string) error {
	_, err := s.db.Exec(
		`INSERT INTO state (key, value, updated_at) VALUES (?, ?, datetime('now'))
		 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
		key, value,
	)
	return err
}

// GetState retrieves a value from the state table.
func (s *Store) GetState(key string) (string, error) {
	var value string
	err := s.db.QueryRow("SELECT value FROM state WHERE key = ?", key).Scan(&value)
	if err == sql.ErrNoRows {
		return "", nil
	}
	return value, err
}

// UnsyncedEvents returns events that haven't been synced to SC Bridge yet.
func (s *Store) UnsyncedEvents(limit int) ([]StoredEvent, error) {
	rows, err := s.db.Query(
		"SELECT id, type, source, timestamp, data_json FROM events WHERE synced = 0 ORDER BY id LIMIT ?",
		limit,
	)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []StoredEvent
	for rows.Next() {
		var e StoredEvent
		if err := rows.Scan(&e.ID, &e.Type, &e.Source, &e.Timestamp, &e.DataJSON); err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	return out, rows.Err()
}

// EventsSince returns events captured at or after since, newest first,
// bounded to limit rows. When types is non-empty, only those types are
// returned. This is the "what happened recently" query for local API
// consumers — independent of the sync allowlist, which only governs what
// reaches SC Bridge, never what a local app can see locally.
func (s *Store) EventsSince(since time.Time, types []string, limit int) ([]StoredEvent, error) {
	query := "SELECT id, type, source, timestamp, data_json FROM events WHERE timestamp >= ?"
	args := []any{since.UTC().Format(time.RFC3339Nano)}

	if len(types) > 0 {
		placeholders := make([]string, len(types))
		for i, t := range types {
			placeholders[i] = "?"
			args = append(args, t)
		}
		query += " AND type IN (" + strings.Join(placeholders, ",") + ")"
	}

	query += " ORDER BY id DESC LIMIT ?"
	args = append(args, limit)

	rows, err := s.db.Query(query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []StoredEvent
	for rows.Next() {
		var e StoredEvent
		if err := rows.Scan(&e.ID, &e.Type, &e.Source, &e.Timestamp, &e.DataJSON); err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	return out, rows.Err()
}

// MarkSynced marks events as synced up to the given ID.
func (s *Store) MarkSynced(upToID int64) error {
	_, err := s.db.Exec("UPDATE events SET synced = 1 WHERE id <= ? AND synced = 0", upToID)
	return err
}

// EventCounts returns the count of each event type.
func (s *Store) EventCounts() (map[string]int, error) {
	rows, err := s.db.Query("SELECT type, COUNT(*) FROM events GROUP BY type ORDER BY COUNT(*) DESC")
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	counts := make(map[string]int)
	for rows.Next() {
		var t string
		var c int
		if err := rows.Scan(&t, &c); err != nil {
			return nil, err
		}
		counts[t] = c
	}
	return counts, rows.Err()
}

// TotalEvents returns the total number of stored events.
func (s *Store) TotalEvents() (int, error) {
	var count int
	err := s.db.QueryRow("SELECT COUNT(*) FROM events").Scan(&count)
	return count, err
}

// StoredEvent represents an event row from the database.
type StoredEvent struct {
	ID        int64
	Type      string
	Source    string
	Timestamp string
	DataJSON  string
}

// InsertTelemetrySnapshot stores a periodic sample of continuous telemetry
// state (already flattened to JSON by the caller — this package stays
// agnostic of the telemetry schema). Unlike InsertEvent, this is a sample,
// not a durable occurrence — PruneTelemetrySnapshotsOlderThan is expected to
// run alongside it so this table stays bounded.
func (s *Store) InsertTelemetrySnapshot(capturedAt time.Time, dataJSON string) error {
	_, err := s.db.Exec(
		"INSERT INTO telemetry_snapshots (captured_at, data_json) VALUES (?, ?)",
		capturedAt.UTC().Format(time.RFC3339Nano), dataJSON,
	)
	return err
}

// PruneTelemetrySnapshotsOlderThan deletes telemetry snapshot rows captured
// before the given cutoff, keeping the table bounded regardless of how long
// the app has been running.
func (s *Store) PruneTelemetrySnapshotsOlderThan(cutoff time.Time) error {
	_, err := s.db.Exec(
		"DELETE FROM telemetry_snapshots WHERE captured_at < ?",
		cutoff.UTC().Format(time.RFC3339Nano),
	)
	return err
}

// TelemetrySnapshotsSince returns telemetry snapshots captured at or after
// the given time, oldest first — the "recent history" a local app asks for
// on reconnect.
func (s *Store) TelemetrySnapshotsSince(since time.Time) ([]StoredTelemetrySnapshot, error) {
	rows, err := s.db.Query(
		"SELECT id, captured_at, data_json FROM telemetry_snapshots WHERE captured_at >= ? ORDER BY id",
		since.UTC().Format(time.RFC3339Nano),
	)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	var out []StoredTelemetrySnapshot
	for rows.Next() {
		var snap StoredTelemetrySnapshot
		if err := rows.Scan(&snap.ID, &snap.CapturedAt, &snap.DataJSON); err != nil {
			return nil, err
		}
		out = append(out, snap)
	}
	return out, rows.Err()
}

// StoredTelemetrySnapshot represents a telemetry_snapshots row from the database.
type StoredTelemetrySnapshot struct {
	ID         int64
	CapturedAt string
	DataJSON   string
}

// mapToJSON converts a map to a simple JSON string without importing encoding/json.
func mapToJSON(m map[string]string) string {
	if len(m) == 0 {
		return "{}"
	}
	result := "{"
	first := true
	for k, v := range m {
		if !first {
			result += ","
		}
		result += fmt.Sprintf("%q:%q", k, v)
		first = false
	}
	result += "}"
	return result
}

func init() {
	_ = slog.Default() // ensure slog is importable
}
