package otelexport

import (
	"context"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"time"

	"github.com/SC-Bridge/sc-companion/internal/events"
	telemetryv1 "github.com/SC-Bridge/sc-companion/internal/telemetry/pb/sc/game/telemetry/v1"
)

// fakeCollector answers 200 to every request and remembers each path and
// API key header it was sent.
type fakeCollector struct {
	mu    sync.Mutex
	paths map[string]string
}

func startFakeCollector(t *testing.T) (*httptest.Server, *fakeCollector) {
	t.Helper()
	fc := &fakeCollector{paths: map[string]string{}}
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		fc.mu.Lock()
		fc.paths[r.URL.Path] = r.Header.Get("x-api-key")
		fc.mu.Unlock()
		w.WriteHeader(http.StatusOK)
	}))
	t.Cleanup(srv.Close)
	return srv, fc
}

func (fc *fakeCollector) got() map[string]string {
	fc.mu.Lock()
	defer fc.mu.Unlock()
	out := map[string]string{}
	for k, v := range fc.paths {
		out[k] = v
	}
	return out
}

func TestExportGoesToTheSignalPaths(t *testing.T) {
	cases := []string{"", "/", "/v1/logs", "/v1/metrics/"}
	for _, suffix := range cases {
		t.Run("endpoint"+suffix, func(t *testing.T) {
			srv, fc := startFakeCollector(t)
			e := New(Config{Enabled: true, Endpoint: srv.URL + suffix, Headers: map[string]string{"x-api-key": "test-key"}})
			if err := e.Start(context.Background()); err != nil {
				t.Fatalf("Start: %v", err)
			}
			e.OnDiscreteEvent(events.Event{Type: "ship_boarded", Source: "log", Timestamp: time.Now()})
			e.OnStateFrame(&telemetryv1.TelemetryStreamResponse{})

			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			defer cancel()
			if err := e.Shutdown(ctx); err != nil {
				t.Fatalf("Shutdown: %v", err)
			}

			got := fc.got()
			for _, path := range []string{"/v1/logs", "/v1/metrics"} {
				key, ok := got[path]
				if !ok {
					t.Errorf("nothing sent to %s; paths sent to: %v", path, got)
					continue
				}
				if key != "test-key" {
					t.Errorf("%s: x-api-key = %q, want test-key", path, key)
				}
			}
		})
	}
}

func TestCollectorBase(t *testing.T) {
	cases := map[string]string{
		"http://host:4318":                       "http://host:4318",
		"http://host:4318/":                      "http://host:4318",
		"http://host:4318/v1/logs":               "http://host:4318",
		" https://otlp.example/otlp/v1/metrics/": "https://otlp.example/otlp",
	}
	for in, want := range cases {
		if got := collectorBase(in); got != want {
			t.Errorf("collectorBase(%q) = %q, want %q", in, got, want)
		}
	}
}
