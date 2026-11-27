package telemetry

import (
	"context"
	"encoding/json"
	"log/slog"
	"sync"
	"time"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

const (
	// DefaultSnapshotInterval is how often the Recorder samples the latest
	// continuous state into the bounded telemetry_snapshots table — an
	// architectural choice (periodic sampling, not per-frame logging), not
	// a tuned value. See docs/telemetry-bridge/design.md § Local history
	// for continuous state.
	DefaultSnapshotInterval = 5 * time.Second

	// DefaultSnapshotRetention bounds how long sampled snapshots are kept.
	DefaultSnapshotRetention = 24 * time.Hour
)

// SnapshotStore is the persistence this package needs for periodic
// continuous-state samples — kept as a small interface so this package
// never has to import internal/store (wrong dependency direction) or know
// anything about SQLite.
type SnapshotStore interface {
	InsertTelemetrySnapshot(capturedAt time.Time, dataJSON string) error
	PruneTelemetrySnapshotsOlderThan(cutoff time.Time) error
}

// Recorder subscribes to a StateBus and periodically samples the latest
// continuous state into a SnapshotStore, pruning anything past its
// retention window. It never blocks frame delivery — OnFrame only updates
// an in-memory value; the store write happens on its own ticker.
type Recorder struct {
	store     SnapshotStore
	interval  time.Duration
	retention time.Duration

	mu        sync.Mutex
	latest    Snapshot
	hasLatest bool
}

// NewRecorder creates a Recorder. A nil store makes Run a no-op — the
// telemetry pipeline works the same with or without local history enabled.
func NewRecorder(store SnapshotStore, interval, retention time.Duration) *Recorder {
	return &Recorder{store: store, interval: interval, retention: retention}
}

// OnFrame updates the latest known continuous state. Register this as a
// StateBus subscriber; it returns immediately (just a mutex-guarded
// assignment), so it never delays frame delivery to other subscribers.
func (r *Recorder) OnFrame(frame *telemetryv1.TelemetryStreamResponse) {
	snap := FromFrame(frame)
	r.mu.Lock()
	r.latest = snap
	r.hasLatest = true
	r.mu.Unlock()
}

// Run periodically persists the latest sampled state and prunes old rows,
// until ctx is cancelled. Safe to run as a long-lived goroutine.
func (r *Recorder) Run(ctx context.Context) {
	if r.store == nil {
		return
	}

	ticker := time.NewTicker(r.interval)
	defer ticker.Stop()

	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			r.sampleAndPrune()
		}
	}
}

func (r *Recorder) sampleAndPrune() {
	r.mu.Lock()
	has := r.hasLatest
	snap := r.latest
	r.mu.Unlock()

	if !has {
		return
	}

	data, err := json.Marshal(snap)
	if err != nil {
		slog.Error("marshal telemetry snapshot", "error", err)
		return
	}

	now := time.Now()
	if err := r.store.InsertTelemetrySnapshot(now, string(data)); err != nil {
		slog.Error("persist telemetry snapshot", "error", err)
		return
	}
	if err := r.store.PruneTelemetrySnapshotsOlderThan(now.Add(-r.retention)); err != nil {
		slog.Error("prune telemetry snapshots", "error", err)
	}
}
