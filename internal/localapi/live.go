package localapi

import (
	"net/http"
	"sync"
	"time"

	"github.com/gorilla/websocket"
)

const (
	// liveClientSendBuffer bounds each connection's outgoing queue. A
	// client that can't keep up gets disconnected rather than allowed to
	// block delivery to every other connection or to the producers
	// upstream — see docs/telemetry-bridge/design.md § Cross-Cutting
	// Concerns.
	liveClientSendBuffer = 32
	liveWriteTimeout     = 5 * time.Second
)

// upgrader has no origin restriction: this server only ever binds to
// 127.0.0.1 (see Config), so there is no cross-origin boundary to enforce.
var upgrader = websocket.Upgrader{
	CheckOrigin: func(r *http.Request) bool { return true },
}

// liveMessage is the one envelope every /v1/live message shares, so a
// consumer built today keeps working once telemetry starts producing
// richer payloads — see docs/telemetry-bridge/design.md.
type liveMessage struct {
	Kind    string `json:"kind"` // "event" | "state"
	Source  string `json:"source,omitempty"`
	Payload any    `json:"payload"`
}

type liveClient struct {
	conn *websocket.Conn
	send chan liveMessage
}

// liveHub tracks every connected /v1/live client and fans messages out to
// all of them.
type liveHub struct {
	mu      sync.Mutex
	clients map[*liveClient]struct{}
}

func newLiveHub() *liveHub {
	return &liveHub{clients: make(map[*liveClient]struct{})}
}

func (h *liveHub) register(c *liveClient) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.clients[c] = struct{}{}
}

func (h *liveHub) unregister(c *liveClient) {
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.clients, c)
}

// broadcast delivers msg to every client's buffer. A full buffer means a
// slow consumer; that connection is closed (triggering its own cleanup),
// never blocked on, and never allowed to delay anyone else.
func (h *liveHub) broadcast(msg liveMessage) {
	h.mu.Lock()
	defer h.mu.Unlock()
	for c := range h.clients {
		select {
		case c.send <- msg:
		default:
			go c.conn.Close()
		}
	}
}

// handleLive serves GET /v1/live — upgrades to a WebSocket and pushes
// every discrete event and continuous-state update until the client
// disconnects.
func (s *Server) handleLive(w http.ResponseWriter, r *http.Request) {
	conn, err := upgrader.Upgrade(w, r, nil)
	if err != nil {
		return // Upgrade already wrote the appropriate HTTP error.
	}

	client := &liveClient{conn: conn, send: make(chan liveMessage, liveClientSendBuffer)}
	s.live.register(client)
	defer s.live.unregister(client)
	defer conn.Close()

	// We don't expect incoming messages, but reading is how we detect the
	// client (or a forced Close from broadcast) going away.
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			if _, _, err := conn.ReadMessage(); err != nil {
				return
			}
		}
	}()

	for {
		select {
		case <-done:
			return
		case msg := <-client.send:
			_ = conn.SetWriteDeadline(time.Now().Add(liveWriteTimeout))
			if err := conn.WriteJSON(msg); err != nil {
				return
			}
		}
	}
}
