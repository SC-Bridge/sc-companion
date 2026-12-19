package telemetry

import (
	"context"
	"net"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"

	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

func writeProfile(t *testing.T, attrs string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "attributes.xml")
	doc := "<Attributes Version=\"35\">\n" +
		" <Attr name=\"AudioMasterVolume\" value=\"1\"/>\n" +
		attrs +
		"</Attributes>\n"
	if err := os.WriteFile(path, []byte(doc), 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func TestProfileAttributesPath(t *testing.T) {
	if got := ProfileAttributesPath(""); got != "" {
		t.Errorf("empty log path should give empty profile path, got %q", got)
	}
	logPath := filepath.Join("D:", "RSI", "StarCitizen", "LIVE", "Game.log")
	want := filepath.Join("D:", "RSI", "StarCitizen", "LIVE", "user", "client", "0", "Profiles", "default", "attributes.xml")
	if got := ProfileAttributesPath(logPath); got != want {
		t.Errorf("ProfileAttributesPath() = %q, want %q", got, want)
	}
}

func TestReadProfilePassphrase(t *testing.T) {
	path := writeProfile(t, " <Attr name=\"GameTelemetryPassphrase\" value=\"pilot-vanguard-missile\"/>\n")
	got, err := ReadProfilePassphrase(path)
	if err != nil || got != "pilot-vanguard-missile" {
		t.Errorf("ReadProfilePassphrase() = %q, %v; want the saved passphrase", got, err)
	}
}

func TestReadProfilePassphrase_AbsentIsEmptyNotError(t *testing.T) {
	got, err := ReadProfilePassphrase(writeProfile(t, ""))
	if err != nil || got != "" {
		t.Errorf("profile without the attribute: got %q, %v; want \"\", nil", got, err)
	}

	got, err = ReadProfilePassphrase(filepath.Join(t.TempDir(), "missing.xml"))
	if err != nil || got != "" {
		t.Errorf("missing profile file: got %q, %v; want \"\", nil", got, err)
	}
}

func TestReadProfilePassphrase_MalformedIsError(t *testing.T) {
	path := filepath.Join(t.TempDir(), "attributes.xml")
	if err := os.WriteFile(path, []byte("<Attributes><Attr name="), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := ReadProfilePassphrase(path); err == nil {
		t.Error("a malformed profile must return an error")
	}
}

func TestValidatePassphrase(t *testing.T) {
	valid := []string{"a", "pilot-vanguard-missile", strings.Repeat("x", 128), "in side"}
	for _, p := range valid {
		if err := validatePassphrase(p); err != nil {
			t.Errorf("validatePassphrase(%q) = %v, want nil", p, err)
		}
	}
	invalid := []string{strings.Repeat("x", 129), " lead", "trail ", "tab\there", "café"}
	for _, p := range invalid {
		if err := validatePassphrase(p); err == nil {
			t.Errorf("validatePassphrase(%q) = nil, want an error", p)
		}
	}
}

// fakeGame mimics the game's local server: every call must carry
// `authorization: Bearer <want>`, otherwise it is refused as Unauthenticated.
type fakeGame struct {
	telemetryv1.UnimplementedGameTelemetryServiceServer
	want string

	mu       sync.Mutex
	lastAuth []string
}

func (g *fakeGame) check(ctx context.Context) error {
	md, _ := metadata.FromIncomingContext(ctx)
	g.mu.Lock()
	g.lastAuth = md.Get("authorization")
	g.mu.Unlock()
	if len(md.Get("authorization")) != 1 || md.Get("authorization")[0] != "Bearer "+g.want {
		return status.Error(codes.Unauthenticated, "bad passphrase")
	}
	return nil
}

func (g *fakeGame) TelemetryStream(_ *telemetryv1.TelemetryStreamRequest, s grpc.ServerStreamingServer[telemetryv1.TelemetryStreamResponse]) error {
	if err := g.check(s.Context()); err != nil {
		return err
	}
	if err := s.Send(&telemetryv1.TelemetryStreamResponse{}); err != nil {
		return err
	}
	<-s.Context().Done()
	return nil
}

func (g *fakeGame) ListTriggerableActions(ctx context.Context, _ *telemetryv1.ListTriggerableActionsRequest) (*telemetryv1.ListTriggerableActionsResponse, error) {
	if err := g.check(ctx); err != nil {
		return nil, err
	}
	return &telemetryv1.ListTriggerableActionsResponse{
		Actions: []*telemetryv1.TriggerableAction{{}},
	}, nil
}

func (g *fakeGame) authHeaders() []string {
	g.mu.Lock()
	defer g.mu.Unlock()
	return g.lastAuth
}

func startFakeGame(t *testing.T, want string) (*fakeGame, Config) {
	t.Helper()
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	game := &fakeGame{want: want}
	srv := grpc.NewServer()
	telemetryv1.RegisterGameTelemetryServiceServer(srv, game)
	go srv.Serve(lis)
	t.Cleanup(srv.Stop)

	return game, Config{
		Enabled: true,
		Host:    "127.0.0.1",
		Port:    lis.Addr().(*net.TCPAddr).Port,
	}
}

func streamOnce(t *testing.T, cfg Config) (bool, error) {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	c := New(cfg, func(*telemetryv1.TelemetryStreamResponse) { cancel() }, nil)
	return c.connectAndStream(ctx)
}

func TestStream_SendsPassphraseFromGameProfile(t *testing.T) {
	_, cfg := startFakeGame(t, "pilot-vanguard-missile")
	profile := writeProfile(t, " <Attr name=\"GameTelemetryPassphrase\" value=\"pilot-vanguard-missile\"/>\n")
	cfg.ProfilePath = func() string { return profile }

	connected, err := streamOnce(t, cfg)
	if !connected {
		t.Fatalf("expected to connect with the profile passphrase, got err %v", err)
	}
}

func TestStream_ConfigPassphraseOverridesProfile(t *testing.T) {
	_, cfg := startFakeGame(t, "from-config")
	profile := writeProfile(t, " <Attr name=\"GameTelemetryPassphrase\" value=\"from-profile\"/>\n")
	cfg.ProfilePath = func() string { return profile }
	cfg.Passphrase = "from-config"

	connected, err := streamOnce(t, cfg)
	if !connected {
		t.Fatalf("expected the config passphrase to win, got err %v", err)
	}
}

func TestStream_WrongPassphraseIsUnauthenticated(t *testing.T) {
	_, cfg := startFakeGame(t, "right")
	cfg.Passphrase = "wrong"

	connected, err := streamOnce(t, cfg)
	if connected {
		t.Fatal("a wrong passphrase must not connect")
	}
	if status.Code(err) != codes.Unauthenticated {
		t.Errorf("status.Code(err) = %v, want Unauthenticated (err %v); Run relies on this to warn", status.Code(err), err)
	}
}

func TestStream_NoPassphraseSendsNoHeader(t *testing.T) {
	game, cfg := startFakeGame(t, "right")
	cfg.ProfilePath = func() string { return "" }

	streamOnce(t, cfg)
	if got := game.authHeaders(); len(got) != 0 {
		t.Errorf("with no passphrase no authorization header may be sent, got %q", got)
	}
}

func TestStream_InvalidPassphraseIsNotSent(t *testing.T) {
	game, cfg := startFakeGame(t, "right")
	cfg.Passphrase = " padded "

	streamOnce(t, cfg)
	if got := game.authHeaders(); len(got) != 0 {
		t.Errorf("an invalid passphrase must not be sent, got %q", got)
	}
}

func TestListActions_SendsPassphrase(t *testing.T) {
	_, cfg := startFakeGame(t, "secret")
	cfg.Passphrase = "secret"

	actions, err := New(cfg, nil, nil).ListActions(context.Background())
	if err != nil || len(actions) != 1 {
		t.Fatalf("ListActions() = %d actions, %v; want 1, nil", len(actions), err)
	}
}
