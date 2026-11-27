package store

import (
	"testing"
	"time"

	"github.com/SC-Bridge/sc-companion/internal/events"
)

func newTestStore(t *testing.T) *Store {
	t.Helper()
	s, err := New(":memory:")
	if err != nil {
		t.Fatalf("open test store: %v", err)
	}
	t.Cleanup(func() { s.Close() })
	return s
}

func TestTelemetrySnapshots_InsertAndQuery(t *testing.T) {
	s := newTestStore(t)

	base := time.Date(2026, 11, 27, 12, 0, 0, 0, time.UTC)
	if err := s.InsertTelemetrySnapshot(base, `{"shipName":"old"}`); err != nil {
		t.Fatalf("insert old: %v", err)
	}
	if err := s.InsertTelemetrySnapshot(base.Add(time.Hour), `{"shipName":"new"}`); err != nil {
		t.Fatalf("insert new: %v", err)
	}

	got, err := s.TelemetrySnapshotsSince(base.Add(30 * time.Minute))
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	if len(got) != 1 || got[0].DataJSON != `{"shipName":"new"}` {
		t.Fatalf("got %+v, want exactly the 'new' row", got)
	}
}

func TestEventsSince_FiltersByTimeAndType(t *testing.T) {
	s := newTestStore(t)

	base := time.Date(2026, 11, 27, 12, 0, 0, 0, time.UTC)
	mustInsert := func(typ string, ts time.Time) {
		if _, err := s.InsertEvent(events.Event{Type: typ, Source: "log", Timestamp: ts, Data: map[string]string{}}); err != nil {
			t.Fatalf("insert %s: %v", typ, err)
		}
	}
	mustInsert("ship_boarded", base)
	mustInsert("ship_exited", base.Add(time.Hour))
	mustInsert("money_sent", base.Add(2*time.Hour))

	// Only events from base+30m onward.
	got, err := s.EventsSince(base.Add(30*time.Minute), nil, 10)
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	if len(got) != 2 {
		t.Fatalf("got %d events, want 2 (ship_exited, money_sent)", len(got))
	}

	// Type filter narrows further.
	got, err = s.EventsSince(time.Time{}, []string{"money_sent"}, 10)
	if err != nil {
		t.Fatalf("query filtered: %v", err)
	}
	if len(got) != 1 || got[0].Type != "money_sent" {
		t.Fatalf("got %+v, want exactly one money_sent event", got)
	}

	// Limit is respected.
	got, err = s.EventsSince(time.Time{}, nil, 1)
	if err != nil {
		t.Fatalf("query limited: %v", err)
	}
	if len(got) != 1 {
		t.Fatalf("got %d events, want 1 (limit)", len(got))
	}
}

func TestTelemetrySnapshots_Prune(t *testing.T) {
	s := newTestStore(t)

	base := time.Date(2026, 11, 27, 12, 0, 0, 0, time.UTC)
	if err := s.InsertTelemetrySnapshot(base, `{"shipName":"stale"}`); err != nil {
		t.Fatalf("insert: %v", err)
	}
	if err := s.InsertTelemetrySnapshot(base.Add(2*time.Hour), `{"shipName":"fresh"}`); err != nil {
		t.Fatalf("insert: %v", err)
	}

	if err := s.PruneTelemetrySnapshotsOlderThan(base.Add(time.Hour)); err != nil {
		t.Fatalf("prune: %v", err)
	}

	got, err := s.TelemetrySnapshotsSince(time.Time{})
	if err != nil {
		t.Fatalf("query: %v", err)
	}
	if len(got) != 1 || got[0].DataJSON != `{"shipName":"fresh"}` {
		t.Fatalf("got %+v, want only the 'fresh' row to survive pruning", got)
	}
}
