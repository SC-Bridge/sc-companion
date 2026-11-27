package localapi

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"net"
	"net/http"
	"strings"
	"testing"
	"time"

	"github.com/gorilla/websocket"

	"github.com/SC-Bridge/sc-companion/internal/events"
	"github.com/SC-Bridge/sc-companion/internal/store"
	"github.com/SC-Bridge/sc-companion/internal/telemetry"
	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// freePort asks the OS for an unused loopback port, to avoid test flakiness
// from a fixed port already being in use.
func freePort(t *testing.T) int {
	t.Helper()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("find free port: %v", err)
	}
	port := ln.Addr().(*net.TCPAddr).Port
	ln.Close()
	return port
}

type fakeActionsClient struct {
	listErr    error
	triggerErr error
	lastAction string
}

func (f *fakeActionsClient) ListActions(ctx context.Context) ([]*telemetryv1.TriggerableAction, error) {
	if f.listErr != nil {
		return nil, f.listErr
	}
	return []*telemetryv1.TriggerableAction{
		{ActionName: "v_lights_on", Category: "lights_controller", Holdable: false},
	}, nil
}

func (f *fakeActionsClient) TriggerAction(ctx context.Context, actionName string, holdMs uint32) (*telemetryv1.TriggerGameActionResponse, error) {
	f.lastAction = actionName
	if f.triggerErr != nil {
		return nil, f.triggerErr
	}
	return &telemetryv1.TriggerGameActionResponse{
		Status:  telemetryv1.TriggerGameActionStatus_TRIGGER_GAME_ACTION_STATUS_OK,
		Message: "ok",
	}, nil
}

func startTestServer(t *testing.T, cfg Config, deps Deps) (base string, srv *Server) {
	t.Helper()
	cfg.Port = freePort(t)
	srv = New(cfg, deps)

	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	go srv.Run(ctx)

	base = fmt.Sprintf("http://127.0.0.1:%d", cfg.Port)
	waitForServer(t, base+"/v1/snapshot")
	return base, srv
}

// waitForServer polls until the server answers or the deadline passes —
// Run() binds the listener synchronously but Serve() is async.
func waitForServer(t *testing.T, url string) {
	t.Helper()
	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		resp, err := http.Get(url)
		if err == nil {
			resp.Body.Close()
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatalf("server at %s never came up", url)
}

func TestHandleSnapshot_NoDepsReturnsEmptySnapshot(t *testing.T) {
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{})

	resp, err := http.Get(base + "/v1/snapshot")
	if err != nil {
		t.Fatalf("GET /v1/snapshot: %v", err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		t.Fatalf("status = %d, want 200", resp.StatusCode)
	}
	var snap telemetry.Snapshot
	if err := json.NewDecoder(resp.Body).Decode(&snap); err != nil {
		t.Fatalf("decode: %v", err)
	}
	if snap.Connected {
		t.Error("expected an empty, disconnected snapshot when Deps.Snapshot is nil")
	}
}

func TestHandleSnapshot_ReturnsProvidedSnapshot(t *testing.T) {
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{
		Snapshot: func() telemetry.Snapshot {
			return telemetry.Snapshot{Connected: true, ShipName: "ANVL_Liberator_1"}
		},
	})

	resp, err := http.Get(base + "/v1/snapshot")
	if err != nil {
		t.Fatalf("GET /v1/snapshot: %v", err)
	}
	defer resp.Body.Close()

	var snap telemetry.Snapshot
	json.NewDecoder(resp.Body).Decode(&snap)
	if snap.ShipName != "ANVL_Liberator_1" {
		t.Errorf("ShipName = %q, want ANVL_Liberator_1", snap.ShipName)
	}
}

func TestHandleEvents_PassesQueryParamsThrough(t *testing.T) {
	var gotTypes []string
	var gotLimit int
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{
		Events: func(since time.Time, types []string, limit int) ([]store.StoredEvent, error) {
			gotTypes = types
			gotLimit = limit
			return []store.StoredEvent{{ID: 1, Type: "ship_boarded"}}, nil
		},
	})

	resp, err := http.Get(base + "/v1/events?types=ship_boarded,ship_exited&limit=5")
	if err != nil {
		t.Fatalf("GET /v1/events: %v", err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		t.Fatalf("status = %d, want 200", resp.StatusCode)
	}
	if strings.Join(gotTypes, ",") != "ship_boarded,ship_exited" {
		t.Errorf("types = %v, want [ship_boarded ship_exited]", gotTypes)
	}
	if gotLimit != 5 {
		t.Errorf("limit = %d, want 5", gotLimit)
	}
}

func TestHandleEvents_InvalidSinceIsBadRequest(t *testing.T) {
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{
		Events: func(since time.Time, types []string, limit int) ([]store.StoredEvent, error) {
			return nil, nil
		},
	})

	resp, err := http.Get(base + "/v1/events?since=not-a-time")
	if err != nil {
		t.Fatalf("GET /v1/events: %v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusBadRequest {
		t.Errorf("status = %d, want 400", resp.StatusCode)
	}
}

func TestHandleActions_NotConnected(t *testing.T) {
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{})

	resp, err := http.Get(base + "/v1/actions")
	if err != nil {
		t.Fatalf("GET /v1/actions: %v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusServiceUnavailable {
		t.Errorf("status = %d, want 503", resp.StatusCode)
	}
}

func TestHandleTriggerAction_OrdinaryActionPassesThroughWithoutToken(t *testing.T) {
	fake := &fakeActionsClient{}
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{Actions: fake})

	body := `{"action_name":"v_lights_on"}`
	resp, err := http.Post(base+"/v1/actions/trigger", "application/json", bytes.NewBufferString(body))
	if err != nil {
		t.Fatalf("POST /v1/actions/trigger: %v", err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		t.Fatalf("status = %d, want 200", resp.StatusCode)
	}
	if fake.lastAction != "v_lights_on" {
		t.Errorf("underlying client saw action %q, want v_lights_on", fake.lastAction)
	}
}

func TestHandleTriggerAction_HazardousActionRequiresConfirmation(t *testing.T) {
	fake := &fakeActionsClient{}
	base, _ := startTestServer(t, Config{Enabled: true, HazardousActionsEnabled: true}, Deps{Actions: fake})

	// No token at all — must be refused before it ever reaches the game.
	body := `{"action_name":"v_self_destruct"}`
	resp, err := http.Post(base+"/v1/actions/trigger", "application/json", bytes.NewBufferString(body))
	if err != nil {
		t.Fatalf("POST trigger: %v", err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusPreconditionRequired {
		t.Fatalf("status = %d, want 428 (precondition required)", resp.StatusCode)
	}
	if fake.lastAction != "" {
		t.Error("the underlying game client must never be called without a valid token")
	}

	// Arm it, then trigger with the real token — must succeed.
	armResp, err := http.Post(base+"/v1/actions/arm", "application/json", bytes.NewBufferString(`{"action_name":"v_self_destruct"}`))
	if err != nil {
		t.Fatalf("POST arm: %v", err)
	}
	defer armResp.Body.Close()
	var arm armResponse
	json.NewDecoder(armResp.Body).Decode(&arm)
	if arm.ConfirmToken == "" {
		t.Fatal("expected a non-empty confirm_token")
	}

	triggerBody := fmt.Sprintf(`{"action_name":"v_self_destruct","confirm_token":%q}`, arm.ConfirmToken)
	resp2, err := http.Post(base+"/v1/actions/trigger", "application/json", bytes.NewBufferString(triggerBody))
	if err != nil {
		t.Fatalf("POST trigger with token: %v", err)
	}
	defer resp2.Body.Close()
	if resp2.StatusCode != http.StatusOK {
		t.Fatalf("status = %d, want 200 once a valid token is supplied", resp2.StatusCode)
	}
	if fake.lastAction != "v_self_destruct" {
		t.Errorf("underlying client saw action %q, want v_self_destruct", fake.lastAction)
	}

	// The same token must not work twice.
	resp3, err := http.Post(base+"/v1/actions/trigger", "application/json", bytes.NewBufferString(triggerBody))
	if err != nil {
		t.Fatalf("POST trigger replay: %v", err)
	}
	defer resp3.Body.Close()
	if resp3.StatusCode != http.StatusPreconditionRequired {
		t.Errorf("replayed token: status = %d, want 428 (single-use token must be rejected the second time)", resp3.StatusCode)
	}
}

func TestHandleArmAction_RefusedWhenHazardousActionsDisabled(t *testing.T) {
	base, _ := startTestServer(t, Config{Enabled: true, HazardousActionsEnabled: false}, Deps{})

	resp, err := http.Post(base+"/v1/actions/arm", "application/json", bytes.NewBufferString(`{"action_name":"v_self_destruct"}`))
	if err != nil {
		t.Fatalf("POST arm: %v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusForbidden {
		t.Errorf("status = %d, want 403 when hazardous actions are disabled", resp.StatusCode)
	}
}

func TestHandleArmAction_RefusesNonHazardousAction(t *testing.T) {
	base, _ := startTestServer(t, Config{Enabled: true, HazardousActionsEnabled: true}, Deps{})

	resp, err := http.Post(base+"/v1/actions/arm", "application/json", bytes.NewBufferString(`{"action_name":"v_lights_on"}`))
	if err != nil {
		t.Fatalf("POST arm: %v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusBadRequest {
		t.Errorf("status = %d, want 400 — arming only makes sense for hazardous actions", resp.StatusCode)
	}
}

func TestServer_DisabledNeverListens(t *testing.T) {
	port := freePort(t)
	srv := New(Config{Enabled: false, Port: port}, Deps{})

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	done := make(chan struct{})
	go func() { srv.Run(ctx); close(done) }()

	select {
	case <-done:
		// Run returned immediately, as expected when disabled.
	case <-time.After(200 * time.Millisecond):
		t.Fatal("Run() should return immediately when Enabled is false")
	}

	if _, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port)); err == nil {
		t.Error("expected nothing listening on the port when the server is disabled")
	}
}

func dialLive(t *testing.T, base string) *websocket.Conn {
	t.Helper()
	wsURL := "ws" + strings.TrimPrefix(base, "http") + "/v1/live"
	conn, _, err := websocket.DefaultDialer.Dial(wsURL, nil)
	if err != nil {
		t.Fatalf("dial %s: %v", wsURL, err)
	}
	t.Cleanup(func() { conn.Close() })
	return conn
}

func TestLive_BroadcastsDiscreteEventsToConnectedClients(t *testing.T) {
	base, srv := startTestServer(t, Config{Enabled: true}, Deps{})
	conn := dialLive(t, base)

	// Give the server a moment to register the client before broadcasting.
	time.Sleep(50 * time.Millisecond)
	srv.onDiscreteEvent(events.Event{Type: "ship_boarded", Source: "log"})

	conn.SetReadDeadline(time.Now().Add(2 * time.Second))
	var msg liveMessage
	if err := conn.ReadJSON(&msg); err != nil {
		t.Fatalf("read live message: %v", err)
	}
	if msg.Kind != "event" || msg.Source != "log" {
		t.Errorf("msg = %+v, want kind=event source=log", msg)
	}
}

func TestLive_SlowClientDisconnectedWithoutBlockingFastClient(t *testing.T) {
	base, srv := startTestServer(t, Config{Enabled: true}, Deps{})
	slowConn := dialLive(t, base) // never read from — simulates a stalled consumer
	fastConn := dialLive(t, base)

	time.Sleep(50 * time.Millisecond)
	_ = slowConn

	const count = liveClientSendBuffer + 10

	fastDone := make(chan struct{})
	go func() {
		defer close(fastDone)
		for i := 0; i < count; i++ {
			fastConn.SetReadDeadline(time.Now().Add(3 * time.Second))
			var msg liveMessage
			if fastConn.ReadJSON(&msg) != nil {
				return
			}
		}
	}()

	broadcastDone := make(chan struct{})
	go func() {
		defer close(broadcastDone)
		for i := 0; i < count; i++ {
			srv.onDiscreteEvent(events.Event{Type: "ship_boarded", Source: "log"})
		}
	}()

	select {
	case <-broadcastDone:
	case <-time.After(3 * time.Second):
		t.Fatal("broadcasting blocked — a slow/unread client must not block delivery to others")
	}

	select {
	case <-fastDone:
	case <-time.After(3 * time.Second):
		t.Fatal("fast client never received its messages")
	}
}
