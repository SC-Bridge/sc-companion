// Package telemetry connects to Star Citizen's local GameTelemetryService —
// a client-hosted gRPC service (sc.game.telemetry.v1) that, when registered,
// streams live vehicle/weapon/actor/game-state frames and accepts
// TriggerGameAction calls.
//
// As of the 5.0 PTU builds tested, CIG has not yet shipped a build where the
// service actually registers (the client-hosted gRPC server starts but logs
// "No services configured" — see memory capsule sc-5.0-game-telemetry-grpc
// for the full investigation and a working third-party reference,
// github.com/Sokren/sc-telemetry-deck). This client is written to retry
// quietly forever rather than treat "service not there yet" as an error, so
// it can sit dormant until CIG turns the feature on.
package telemetry

import (
	"context"
	"fmt"
	"log/slog"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// Config controls how the client reaches the game's local telemetry server.
type Config struct {
	Enabled bool
	Host    string
	Port    int
}

// DefaultConfig matches the default used by sc-telemetry-deck and the
// `server.game.telemetry.*` user.cfg keys documented there.
func DefaultConfig() Config {
	return Config{
		Enabled: true,
		Host:    "127.0.0.1",
		Port:    2942,
	}
}

func (c Config) target() string {
	return fmt.Sprintf("%s:%d", c.Host, c.Port)
}

// Client manages a background connection to the local telemetry server,
// reconnecting indefinitely since the service may be absent (older or
// still-broken build), not registered (feature flag off server-side), or
// simply because the game isn't running right now.
type Client struct {
	cfg      Config
	onFrame  func(*telemetryv1.TelemetryStreamResponse)
	onStatus func(connected bool)
}

// New creates a Client. onFrame is called for every frame received while
// connected; onStatus is called whenever the connected/disconnected state
// changes. Both may be nil.
func New(cfg Config, onFrame func(*telemetryv1.TelemetryStreamResponse), onStatus func(bool)) *Client {
	return &Client{cfg: cfg, onFrame: onFrame, onStatus: onStatus}
}

// Run connects and streams until ctx is cancelled, retrying with backoff
// whenever the connection drops or the service isn't there. Safe to run as
// a long-lived goroutine for the lifetime of the app.
func (c *Client) Run(ctx context.Context) {
	if !c.cfg.Enabled {
		return
	}

	const (
		initialBackoff = 5 * time.Second
		maxBackoff     = 60 * time.Second
	)
	backoff := initialBackoff

	for {
		if ctx.Err() != nil {
			return
		}

		connected, err := c.connectAndStream(ctx)
		if err != nil {
			slog.Debug("game telemetry unavailable", "target", c.cfg.target(), "error", err)
		}
		if connected && c.onStatus != nil {
			c.onStatus(false)
		}

		select {
		case <-ctx.Done():
			return
		case <-time.After(backoff):
		}
		if backoff < maxBackoff {
			backoff *= 2
			if backoff > maxBackoff {
				backoff = maxBackoff
			}
		}
	}
}

// connectAndStream dials once and streams until the stream ends or ctx is
// cancelled. The returned bool reports whether we ever reached "connected"
// (i.e. onStatus(true) was already called), so the caller knows whether a
// disconnect notification is owed.
func (c *Client) connectAndStream(ctx context.Context) (connected bool, err error) {
	conn, err := grpc.NewClient(c.cfg.target(), grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return false, fmt.Errorf("dial: %w", err)
	}
	defer conn.Close()

	client := telemetryv1.NewGameTelemetryServiceClient(conn)

	stream, err := client.TelemetryStream(ctx, &telemetryv1.TelemetryStreamRequest{})
	if err != nil {
		return false, fmt.Errorf("open stream: %w", err)
	}

	for {
		frame, recvErr := stream.Recv()
		if recvErr != nil {
			if connected {
				return true, fmt.Errorf("stream recv: %w", recvErr)
			}
			return false, fmt.Errorf("stream recv (never connected): %w", recvErr)
		}

		if !connected {
			connected = true
			slog.Info("game telemetry connected", "target", c.cfg.target())
			if c.onStatus != nil {
				c.onStatus(true)
			}
		}
		if c.onFrame != nil {
			c.onFrame(frame)
		}
	}
}

// TriggerAction calls TriggerGameAction against the configured endpoint.
// Returns an error if the service isn't reachable right now — callers
// (e.g. a frontend quick-action button) should surface that as "not
// connected" rather than a hard failure.
func (c *Client) TriggerAction(ctx context.Context, actionName string, holdMs uint32) (*telemetryv1.TriggerGameActionResponse, error) {
	conn, err := grpc.NewClient(c.cfg.target(), grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return nil, fmt.Errorf("dial: %w", err)
	}
	defer conn.Close()

	ctx, cancel := context.WithTimeout(ctx, 3*time.Second)
	defer cancel()

	client := telemetryv1.NewGameTelemetryServiceClient(conn)
	return client.TriggerGameAction(ctx, &telemetryv1.TriggerGameActionRequest{
		ActionName: actionName,
		HoldMs:     holdMs,
	})
}

// ListActions returns the actions the game currently allows triggering.
func (c *Client) ListActions(ctx context.Context) ([]*telemetryv1.TriggerableAction, error) {
	conn, err := grpc.NewClient(c.cfg.target(), grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return nil, fmt.Errorf("dial: %w", err)
	}
	defer conn.Close()

	ctx, cancel := context.WithTimeout(ctx, 3*time.Second)
	defer cancel()

	client := telemetryv1.NewGameTelemetryServiceClient(conn)
	resp, err := client.ListTriggerableActions(ctx, &telemetryv1.ListTriggerableActionsRequest{})
	if err != nil {
		return nil, err
	}
	return resp.Actions, nil
}
