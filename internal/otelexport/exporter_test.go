package otelexport

import (
	"context"
	"testing"
	"time"

	"github.com/SC-Bridge/sc-companion/internal/events"
	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

func TestDisabled_StartIsNoopAndCallsAreSafe(t *testing.T) {
	e := New(Config{Enabled: false})

	if err := e.Start(context.Background()); err != nil {
		t.Fatalf("Start() on a disabled exporter should never error, got: %v", err)
	}

	// Must never panic — these are the exact calls app.go wires up
	// unconditionally, relying on a disabled exporter being a true no-op.
	e.OnDiscreteEvent(events.Event{Type: "ship_boarded", Source: "log"})
	e.OnStateFrame(&telemetryv1.TelemetryStreamResponse{})

	if err := e.Shutdown(context.Background()); err != nil {
		t.Errorf("Shutdown() on a never-started exporter should never error, got: %v", err)
	}
}

func TestEnabledNoEndpoint_IsAlsoNoop(t *testing.T) {
	e := New(Config{Enabled: true, Endpoint: ""})

	if err := e.Start(context.Background()); err != nil {
		t.Fatalf("Start() with no endpoint should never error, got: %v", err)
	}
	e.OnDiscreteEvent(events.Event{Type: "ship_boarded", Source: "log"})
	e.OnStateFrame(&telemetryv1.TelemetryStreamResponse{})
}

func TestEnabledWithEndpoint_InitializesAndExportsWithoutPanicking(t *testing.T) {
	// A loopback address with nothing listening — Start() should still
	// succeed (the SDK's HTTP exporters don't connect eagerly); export
	// calls should queue/fail silently via the SDK's own batching, never
	// panic or block the caller.
	e := New(Config{Enabled: true, Endpoint: "http://127.0.0.1:1"})

	if err := e.Start(context.Background()); err != nil {
		t.Fatalf("Start() with an unreachable endpoint should still succeed (lazy connect), got: %v", err)
	}

	e.OnDiscreteEvent(events.Event{
		Type:      "ship_boarded",
		Source:    "log",
		Timestamp: time.Now(),
		Data:      map[string]string{"ship": "Liberator"},
	})
	e.OnStateFrame(&telemetryv1.TelemetryStreamResponse{
		Actor: &telemetryv1.ActorFrame{State: &telemetryv1.ActorState{UecBalance: 100}},
	})

	// Calling the same gauge name twice must reuse the cached instrument,
	// not error or create a duplicate.
	e.OnStateFrame(&telemetryv1.TelemetryStreamResponse{
		Actor: &telemetryv1.ActorFrame{State: &telemetryv1.ActorState{UecBalance: 200}},
	})

	shutdownCtx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	if err := e.Shutdown(shutdownCtx); err != nil {
		t.Logf("Shutdown() against an unreachable collector returned an error (expected, from the flush attempt): %v", err)
	}
}
