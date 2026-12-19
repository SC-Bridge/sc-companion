// Package telemetry connects to Star Citizen's local GameTelemetryService —
// a client-hosted gRPC service (sc.game.telemetry.v1) that streams live
// vehicle/weapon/actor/game-state frames and accepts TriggerGameAction calls.
//
// The player turns it on in the game (Options > Comms, or
// `server.game.telemetry.enabled=1` in user.cfg). From 5.0 the game requires
// every call to carry `authorization: Bearer <passphrase>`; the passphrase
// comes from Config.Passphrase or, failing that, the game profile. The
// client retries quietly forever, since the game is often simply not running.
package telemetry

import (
	"context"
	"fmt"
	"log/slog"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// Config controls how the client reaches the game's local telemetry server.
type Config struct {
	Enabled bool
	Host    string
	Port    int

	// Passphrase, when set, is sent instead of the one saved in the game
	// profile.
	Passphrase string
	// ProfilePath returns the game profile file (attributes.xml) to read the
	// passphrase from. Called on every connection attempt so a passphrase the
	// game generates or regenerates is picked up without a restart. May be nil.
	ProfilePath func() string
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

	// authRefusedLogged keeps a refused passphrase to one warning per
	// refusal streak instead of one per retry. Touched only by Run.
	authRefusedLogged bool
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
		switch {
		case status.Code(err) == codes.Unauthenticated:
			if !c.authRefusedLogged {
				slog.Warn("game telemetry refused the passphrase: copy it from Options > Comms in the game into telemetry_passphrase, or check the game profile",
					"target", c.cfg.target())
				c.authRefusedLogged = true
			}
		case err != nil:
			slog.Debug("game telemetry unavailable", "target", c.cfg.target(), "error", err)
		}
		if connected {
			c.authRefusedLogged = false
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
	conn, err := c.dial()
	if err != nil {
		return false, err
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
	conn, err := c.dial()
	if err != nil {
		return nil, err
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
	conn, err := c.dial()
	if err != nil {
		return nil, err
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

// dial opens a connection that attaches the current passphrase, if any, to
// every call. Builds before 5.0 need none, so no passphrase means no header.
func (c *Client) dial() (*grpc.ClientConn, error) {
	opts := []grpc.DialOption{grpc.WithTransportCredentials(insecure.NewCredentials())}
	if p := c.passphrase(); p != "" {
		opts = append(opts, grpc.WithPerRPCCredentials(bearerCredentials{passphrase: p}))
	}
	conn, err := grpc.NewClient(c.cfg.target(), opts...)
	if err != nil {
		return nil, fmt.Errorf("dial: %w", err)
	}
	return conn, nil
}

// passphrase returns the configured passphrase, else the one in the game
// profile, else "". The value itself is never logged.
func (c *Client) passphrase() string {
	source := "config"
	p := c.cfg.Passphrase
	if p == "" && c.cfg.ProfilePath != nil {
		path := c.cfg.ProfilePath()
		if path == "" {
			return ""
		}
		source = "game profile"
		var err error
		p, err = ReadProfilePassphrase(path)
		if err != nil {
			slog.Debug("game telemetry: cannot read passphrase from game profile", "path", path, "error", err)
			return ""
		}
	}
	if p == "" {
		return ""
	}
	if err := validatePassphrase(p); err != nil {
		slog.Warn("game telemetry: passphrase not sent", "source", source, "reason", err.Error())
		return ""
	}
	return p
}
