package telemetry

import (
	"sync"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// StateHandler receives every continuous-state telemetry frame as it
// arrives (vehicle/actor/game state — not the discrete GameEvents, which go
// through events.Bus via TranslateEvents instead).
type StateHandler func(*telemetryv1.TelemetryStreamResponse)

// StateBus is a simple pub/sub for continuous telemetry frames — the
// continuous-state analog of events.Bus, kept separate per
// docs/telemetry-bridge/design.md § Telemetry: discrete events vs.
// continuous state.
//
// Dispatch is synchronous, same as events.Bus: a handler that blocks delays
// every other handler and the next frame's delivery. Subscribers that do
// real work (persistence, fan-out to other consumers) must buffer
// internally and return quickly.
type StateBus struct {
	mu       sync.RWMutex
	handlers []StateHandler
}

// NewStateBus creates a new, empty StateBus.
func NewStateBus() *StateBus {
	return &StateBus{}
}

// Subscribe registers a handler that receives every frame published after
// this call. Handlers must return quickly — see the StateBus doc comment.
func (b *StateBus) Subscribe(h StateHandler) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.handlers = append(b.handlers, h)
}

// Publish sends a frame to every current subscriber, in registration order.
func (b *StateBus) Publish(frame *telemetryv1.TelemetryStreamResponse) {
	b.mu.RLock()
	defer b.mu.RUnlock()
	for _, h := range b.handlers {
		h(frame)
	}
}
