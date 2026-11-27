package telemetry

import (
	"testing"
	"time"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

func TestTranslateEvents(t *testing.T) {
	frame := &telemetryv1.TelemetryStreamResponse{
		Header: &telemetryv1.FrameHeader{GameTimeUnixMs: 1700000000000},
		Events: &telemetryv1.EventsFrame{
			Events: []*telemetryv1.GameEvent{
				{Type: telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_ENTER_SEAT},
				{Type: telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_DOWNED},
				{Type: telemetryv1.GameEvent_GAME_EVENT_TYPE_UNSPECIFIED},
			},
		},
	}

	got := TranslateEvents(frame)
	if len(got) != 2 {
		t.Fatalf("expected 2 translated events (UNSPECIFIED skipped), got %d: %+v", len(got), got)
	}

	if got[0].Type != "telemetry_actor_enter_seat" || got[0].Source != "telemetry" {
		t.Errorf("event 0 = %+v, want type telemetry_actor_enter_seat, source telemetry", got[0])
	}
	if got[1].Type != "telemetry_actor_downed" {
		t.Errorf("event 1 type = %q, want telemetry_actor_downed", got[1].Type)
	}

	wantTS := time.UnixMilli(1700000000000)
	if !got[0].Timestamp.Equal(wantTS) {
		t.Errorf("timestamp = %v, want %v", got[0].Timestamp, wantTS)
	}
}

func TestTranslateEvents_NoEvents(t *testing.T) {
	if got := TranslateEvents(&telemetryv1.TelemetryStreamResponse{}); got != nil {
		t.Errorf("expected nil for a frame with no events, got %+v", got)
	}
}

func TestUecBalanceTracker_FirstFrameProducesNoEvent(t *testing.T) {
	tr := NewUecBalanceTracker()
	frame := &telemetryv1.TelemetryStreamResponse{
		Actor: &telemetryv1.ActorFrame{State: &telemetryv1.ActorState{UecBalance: 100}},
	}
	if _, ok := tr.Observe(frame); ok {
		t.Error("the first-ever frame must never produce a change event")
	}
}

func TestUecBalanceTracker_EmitsExactlyOneEventPerChange(t *testing.T) {
	tr := NewUecBalanceTracker()
	frameWith := func(balance int64) *telemetryv1.TelemetryStreamResponse {
		return &telemetryv1.TelemetryStreamResponse{
			Actor: &telemetryv1.ActorFrame{State: &telemetryv1.ActorState{UecBalance: balance}},
		}
	}

	tr.Observe(frameWith(100)) // establishes baseline, no event

	if _, ok := tr.Observe(frameWith(100)); ok {
		t.Error("unchanged balance across frames must not produce an event")
	}

	evt, ok := tr.Observe(frameWith(134682))
	if !ok {
		t.Fatal("expected an event when the balance changes")
	}
	if evt.Type != "telemetry_uec_balance_changed" || evt.Source != "telemetry" {
		t.Errorf("evt = %+v, want type telemetry_uec_balance_changed, source telemetry", evt)
	}
	if evt.Data["previous_balance"] != "100" || evt.Data["new_balance"] != "134682" {
		t.Errorf("evt.Data = %+v, want previous_balance=100 new_balance=134682", evt.Data)
	}

	// Same new value again on the next frame — no further event.
	if _, ok := tr.Observe(frameWith(134682)); ok {
		t.Error("repeating the same balance must not produce a second event")
	}
}

func TestUecBalanceTracker_NoActorStateIsSafe(t *testing.T) {
	tr := NewUecBalanceTracker()
	if _, ok := tr.Observe(&telemetryv1.TelemetryStreamResponse{}); ok {
		t.Error("a frame with no actor state must never produce an event")
	}
}

func TestFrameTimestamp_FallsBackToNow(t *testing.T) {
	before := time.Now()
	got := frameTimestamp(&telemetryv1.TelemetryStreamResponse{})
	after := time.Now()

	if got.Before(before) || got.After(after) {
		t.Errorf("frameTimestamp() = %v, want between %v and %v", got, before, after)
	}
}
