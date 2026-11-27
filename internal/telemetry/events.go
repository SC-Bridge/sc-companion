package telemetry

import (
	"strconv"
	"sync"
	"time"

	"github.com/SC-Bridge/sc-companion/internal/events"
	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// gameEventTypeNames maps each discrete GameEvent enum value to the
// events.Event.Type string it becomes on the bus. Prefixed with
// "telemetry_" so it can never collide with a Game.log-derived type.
var gameEventTypeNames = map[telemetryv1.GameEvent_GameEventType]string{
	telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_SPAWN:      "telemetry_actor_spawn",
	telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_DEAD:       "telemetry_actor_dead",
	telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_ENTER_SEAT: "telemetry_actor_enter_seat",
	telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_LEAVE_SEAT: "telemetry_actor_leave_seat",
	telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_RESPAWN:    "telemetry_actor_respawn",
	telemetryv1.GameEvent_GAME_EVENT_TYPE_ACTOR_DOWNED:     "telemetry_actor_downed",
}

// TranslateEvents turns the discrete GameEvents in a telemetry frame into
// events.Event values ready to publish on the same bus the Game.log tailer
// uses (Source: "telemetry"). Continuous state (vehicle/actor/game frames)
// is deliberately not handled here — see internal/telemetry/state.go and
// docs/telemetry-bridge/design.md § Telemetry: discrete events vs.
// continuous state.
func TranslateEvents(frame *telemetryv1.TelemetryStreamResponse) []events.Event {
	gameEvents := frame.GetEvents().GetEvents()
	if len(gameEvents) == 0 {
		return nil
	}

	ts := frameTimestamp(frame)
	out := make([]events.Event, 0, len(gameEvents))
	for _, ge := range gameEvents {
		name, ok := gameEventTypeNames[ge.GetType()]
		if !ok {
			// Unrecognized or UNSPECIFIED — skip, never fatal.
			continue
		}
		out = append(out, events.Event{
			Type:      name,
			Source:    "telemetry",
			Timestamp: ts,
			Data:      map[string]string{},
		})
	}
	return out
}

// UecBalanceTracker turns ActorState.uec_balance — continuous state, not a
// natively discrete occurrence — into exactly one discrete event per
// change, for the sync allowlist (see
// docs/telemetry-bridge/plans/07-sync-allowlist-telemetry-types.md). Only
// uec_balance: crime_stat was downgraded to "unconfirmed on LIVE" and is
// deliberately not tracked here — see docs/telemetry-bridge/findings.md.
type UecBalanceTracker struct {
	mu       sync.Mutex
	lastSeen int64
	hasSeen  bool
}

// NewUecBalanceTracker creates a tracker with no prior observation.
func NewUecBalanceTracker() *UecBalanceTracker {
	return &UecBalanceTracker{}
}

// Observe reports whether this frame's uec_balance differs from the last
// one seen, returning a "telemetry_uec_balance_changed" event if so. The
// very first frame ever observed never produces an event — there is
// nothing yet to compare it against.
func (t *UecBalanceTracker) Observe(frame *telemetryv1.TelemetryStreamResponse) (events.Event, bool) {
	a := frame.GetActor().GetState()
	if a == nil {
		return events.Event{}, false
	}
	balance := a.GetUecBalance()

	t.mu.Lock()
	defer t.mu.Unlock()

	if !t.hasSeen {
		t.hasSeen = true
		t.lastSeen = balance
		return events.Event{}, false
	}
	if balance == t.lastSeen {
		return events.Event{}, false
	}

	prev := t.lastSeen
	t.lastSeen = balance
	return events.Event{
		Type:      "telemetry_uec_balance_changed",
		Source:    "telemetry",
		Timestamp: frameTimestamp(frame),
		Data: map[string]string{
			"previous_balance": strconv.FormatInt(prev, 10),
			"new_balance":      strconv.FormatInt(balance, 10),
		},
	}, true
}

// frameTimestamp returns the frame's own reported game time, falling back
// to wall-clock time if the header is absent (older schema generations
// don't carry FrameHeader at all — see docs/telemetry-bridge/findings.md).
func frameTimestamp(frame *telemetryv1.TelemetryStreamResponse) time.Time {
	ms := frame.GetHeader().GetGameTimeUnixMs()
	if ms == 0 {
		return time.Now()
	}
	return time.UnixMilli(ms)
}
