package localapi

import (
	"fmt"
	"net/http"
	"strings"
	"testing"

	"github.com/gorilla/websocket"
)

func get(t *testing.T, url, host, origin string) int {
	t.Helper()
	req, err := http.NewRequest("GET", url, nil)
	if err != nil {
		t.Fatalf("new request: %v", err)
	}
	if host != "" {
		req.Host = host
	}
	if origin != "" {
		req.Header.Set("Origin", origin)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatalf("GET %s: %v", url, err)
	}
	resp.Body.Close()
	return resp.StatusCode
}

func TestGuard_RefusesOtherHosts(t *testing.T) {
	base, srv := startTestServer(t, Config{Enabled: true}, Deps{})
	port := srv.cfg.Port

	cases := []struct {
		host string
		want int
	}{
		{fmt.Sprintf("127.0.0.1:%d", port), http.StatusOK},
		{fmt.Sprintf("localhost:%d", port), http.StatusOK},
		{fmt.Sprintf("[::1]:%d", port), http.StatusOK},
		{fmt.Sprintf("evil.example:%d", port), http.StatusForbidden}, // DNS rebinding
		{"127.0.0.1:1", http.StatusForbidden},
		{"127.0.0.1", http.StatusForbidden},
	}
	for _, c := range cases {
		if got := get(t, base+"/v1/snapshot", c.host, ""); got != c.want {
			t.Errorf("Host %q: status = %d, want %d", c.host, got, c.want)
		}
	}
}

func TestGuard_RefusesWebPagesFromElsewhere(t *testing.T) {
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{})

	cases := []struct {
		origin string
		want   int
	}{
		{"", http.StatusOK}, // native client
		{"http://localhost:5173", http.StatusOK},
		{"http://127.0.0.1:8080", http.StatusOK},
		{"https://scbridge.app", http.StatusOK},
		{"https://staging.scbridge.app", http.StatusOK},
		{"https://evil.example", http.StatusForbidden},
		{"https://scbridge.app.evil.example", http.StatusForbidden},
		{"http://scbridge.app", http.StatusForbidden},
		{"null", http.StatusForbidden},
	}
	for _, c := range cases {
		if got := get(t, base+"/v1/snapshot", "", c.origin); got != c.want {
			t.Errorf("Origin %q: status = %d, want %d", c.origin, got, c.want)
		}
	}
}

func TestGuard_ForeignPageCannotTriggerActions(t *testing.T) {
	fake := &fakeActionsClient{}
	base, _ := startTestServer(t, Config{Enabled: true}, Deps{Actions: fake})

	// What a website's fetch(..., {mode: "no-cors"}) sends.
	req, _ := http.NewRequest("POST", base+"/v1/actions/trigger", strings.NewReader(`{"action_name":"v_lights_on"}`))
	req.Header.Set("Content-Type", "text/plain")
	req.Header.Set("Origin", "https://evil.example")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatalf("POST trigger: %v", err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusForbidden {
		t.Errorf("status = %d, want 403", resp.StatusCode)
	}
	if fake.lastAction != "" {
		t.Errorf("the game was sent %q; a foreign page must not reach it", fake.lastAction)
	}
}

func TestGuard_ForeignPageCannotOpenLiveFeed(t *testing.T) {
	_, srv := startTestServer(t, Config{Enabled: true}, Deps{})
	url := fmt.Sprintf("ws://127.0.0.1:%d/v1/live", srv.cfg.Port)

	_, resp, err := websocket.DefaultDialer.Dial(url, http.Header{"Origin": {"https://evil.example"}})
	if err == nil {
		t.Fatal("a foreign page opened the live feed")
	}
	if resp == nil || resp.StatusCode != http.StatusForbidden {
		t.Errorf("want a 403 refusal, got %v", resp)
	}

	conn, _, err := websocket.DefaultDialer.Dial(url, http.Header{"Origin": {"https://scbridge.app"}})
	if err != nil {
		t.Fatalf("SC Bridge's own site should open the live feed: %v", err)
	}
	conn.Close()
}
