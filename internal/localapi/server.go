// Package localapi is sc-companion's local HTTP+WebSocket server — the one
// way other local apps (SC-HUD today, a future SteamDeck app) read live and
// recent game state, without any of them talking to the game directly. See
// docs/telemetry-bridge/design.md § The local HTTP+WebSocket API.
package localapi

import (
	"context"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"time"

	"github.com/SC-Bridge/sc-companion/internal/events"
	"github.com/SC-Bridge/sc-companion/internal/store"
	"github.com/SC-Bridge/sc-companion/internal/telemetry"
	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// Config controls the local API server. The bind address is deliberately
// not configurable — see docs/telemetry-bridge/design.md § Constraints:
// loopback-only, together with onlyThisPC's Host and Origin check, is what
// makes "no authentication" a sound call rather than an oversight.
type Config struct {
	Enabled                 bool
	Port                    int
	HazardousActionsEnabled bool
}

// SnapshotFunc returns the current telemetry snapshot.
type SnapshotFunc func() telemetry.Snapshot

// EventsFunc answers a "what happened recently" query.
type EventsFunc func(since time.Time, types []string, limit int) ([]store.StoredEvent, error)

// ActionsClient exposes the game's action RPCs — satisfied today by
// *telemetry.Client.
type ActionsClient interface {
	ListActions(ctx context.Context) ([]*telemetryv1.TriggerableAction, error)
	TriggerAction(ctx context.Context, actionName string, holdMs uint32) (*telemetryv1.TriggerGameActionResponse, error)
}

// Deps wires the local API to the rest of the app. Any field may be nil —
// the corresponding routes degrade to a clear "not connected"/empty
// response rather than erroring.
type Deps struct {
	Snapshot SnapshotFunc
	Events   EventsFunc
	Actions  ActionsClient
	EventBus *events.Bus
	StateBus *telemetry.StateBus
}

// Server is the local API. Create with New, run with Run.
type Server struct {
	cfg  Config
	deps Deps

	httpServer *http.Server
	live       *liveHub
	armer      *actionArmer
}

// New builds a Server. It does not start listening — call Run for that.
func New(cfg Config, deps Deps) *Server {
	s := &Server{
		cfg:   cfg,
		deps:  deps,
		live:  newLiveHub(),
		armer: newActionArmer(),
	}

	mux := http.NewServeMux()
	mux.HandleFunc("GET /v1/snapshot", s.handleSnapshot)
	mux.HandleFunc("GET /v1/events", s.handleEvents)
	mux.HandleFunc("GET /v1/actions", s.handleListActions)
	mux.HandleFunc("POST /v1/actions/arm", s.handleArmAction)
	mux.HandleFunc("POST /v1/actions/trigger", s.handleTriggerAction)
	mux.HandleFunc("GET /v1/live", s.handleLive)

	s.httpServer = &http.Server{
		Addr:    fmt.Sprintf("127.0.0.1:%d", cfg.Port),
		Handler: s.onlyThisPC(mux),
	}
	return s
}

// Run starts the server and blocks (serving) until ctx is cancelled. Safe
// to run as a long-lived goroutine. A port already in use is logged and
// this returns immediately — it never blocks app startup and never panics,
// matching the posture internal/telemetry.Client already established for
// an absent dependency.
func (s *Server) Run(ctx context.Context) {
	if !s.cfg.Enabled {
		return
	}

	if s.deps.EventBus != nil {
		s.deps.EventBus.Subscribe(s.onDiscreteEvent)
	}
	if s.deps.StateBus != nil {
		s.deps.StateBus.Subscribe(s.onStateFrame)
	}

	ln, err := net.Listen("tcp", s.httpServer.Addr)
	if err != nil {
		slog.Error("local API: port unavailable, not starting", "addr", s.httpServer.Addr, "error", err)
		return
	}

	go func() {
		<-ctx.Done()
		shutdownCtx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()
		_ = s.httpServer.Shutdown(shutdownCtx)
	}()

	slog.Info("local API listening", "addr", s.httpServer.Addr)
	if err := s.httpServer.Serve(ln); err != nil && err != http.ErrServerClosed {
		slog.Error("local API server error", "error", err)
	}
}

// onDiscreteEvent fans a Game.log- or telemetry-sourced discrete event out
// to every connected /v1/live client.
func (s *Server) onDiscreteEvent(evt events.Event) {
	s.live.broadcast(liveMessage{Kind: "event", Source: evt.Source, Payload: evt})
}

// onStateFrame fans continuous telemetry state out to every connected
// /v1/live client.
func (s *Server) onStateFrame(frame *telemetryv1.TelemetryStreamResponse) {
	s.live.broadcast(liveMessage{Kind: "state", Source: "telemetry", Payload: telemetry.FromFrame(frame)})
}
