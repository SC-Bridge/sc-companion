package telemetry

import (
	"context"
	"encoding/json"
	"sync"
	"testing"
	"time"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

type fakeStore struct {
	mu      sync.Mutex
	rows    []string
	pruneTo time.Time
}

func (f *fakeStore) InsertTelemetrySnapshot(capturedAt time.Time, dataJSON string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.rows = append(f.rows, dataJSON)
	return nil
}

func (f *fakeStore) PruneTelemetrySnapshotsOlderThan(cutoff time.Time) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.pruneTo = cutoff
	return nil
}

func TestRecorder_SamplesLatestFrame(t *testing.T) {
	fs := &fakeStore{}
	r := NewRecorder(fs, 10*time.Millisecond, time.Hour)

	frame := &telemetryv1.TelemetryStreamResponse{
		Vehicle: &telemetryv1.VehicleFrame{
			State: &telemetryv1.VehicleState{Name: "ANVL_Liberator_1", Health: 1},
		},
	}
	r.OnFrame(frame)

	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Millisecond)
	defer cancel()
	r.Run(ctx)

	fs.mu.Lock()
	defer fs.mu.Unlock()
	if len(fs.rows) == 0 {
		t.Fatal("expected at least one sampled row, got none")
	}
	var got Snapshot
	if err := json.Unmarshal([]byte(fs.rows[0]), &got); err != nil {
		t.Fatalf("unmarshal sampled row: %v", err)
	}
	if got.ShipName != "ANVL_Liberator_1" {
		t.Errorf("ShipName = %q, want ANVL_Liberator_1", got.ShipName)
	}
	if fs.pruneTo.IsZero() {
		t.Error("expected PruneTelemetrySnapshotsOlderThan to have been called")
	}
}

func TestRecorder_NilStoreIsNoop(t *testing.T) {
	r := NewRecorder(nil, time.Millisecond, time.Hour)
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()
	r.Run(ctx) // must return promptly, not block or panic
}

func TestRecorder_NoFrameYetSkipsSample(t *testing.T) {
	fs := &fakeStore{}
	r := NewRecorder(fs, 5*time.Millisecond, time.Hour)

	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Millisecond)
	defer cancel()
	r.Run(ctx)

	fs.mu.Lock()
	defer fs.mu.Unlock()
	if len(fs.rows) != 0 {
		t.Errorf("expected no rows sampled before any frame arrived, got %d", len(fs.rows))
	}
}

func TestStateBus_PublishReachesAllSubscribers(t *testing.T) {
	bus := NewStateBus()

	var mu sync.Mutex
	var gotA, gotB int
	bus.Subscribe(func(f *telemetryv1.TelemetryStreamResponse) {
		mu.Lock()
		gotA++
		mu.Unlock()
	})
	bus.Subscribe(func(f *telemetryv1.TelemetryStreamResponse) {
		mu.Lock()
		gotB++
		mu.Unlock()
	})

	bus.Publish(&telemetryv1.TelemetryStreamResponse{})
	bus.Publish(&telemetryv1.TelemetryStreamResponse{})

	mu.Lock()
	defer mu.Unlock()
	if gotA != 2 || gotB != 2 {
		t.Errorf("gotA=%d gotB=%d, want 2 and 2", gotA, gotB)
	}
}
