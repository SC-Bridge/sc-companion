package localapi

import (
	"encoding/json"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/SC-Bridge/sc-companion/internal/telemetry"
)

const (
	// defaultEventsWindow bounds /v1/events when no 'since' is given —
	// "recent history," not the whole table. See
	// docs/telemetry-bridge/plans/04-local-api-read-endpoints.md.
	defaultEventsWindow = 15 * time.Minute
	defaultEventsLimit  = 200
)

type errorResponse struct {
	Error string `json:"error"`
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func writeError(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, errorResponse{Error: msg})
}

// handleSnapshot serves GET /v1/snapshot — the current known state, from
// the in-memory value (lowest latency; never blocks on the database).
func (s *Server) handleSnapshot(w http.ResponseWriter, r *http.Request) {
	if s.deps.Snapshot == nil {
		writeJSON(w, http.StatusOK, telemetry.Snapshot{})
		return
	}
	writeJSON(w, http.StatusOK, s.deps.Snapshot())
}

// handleEvents serves GET /v1/events — discrete events, filterable by
// ?types=a,b,c and ?since=<RFC3339>, bounded by ?limit (default 200,
// default window 15m when 'since' is omitted).
func (s *Server) handleEvents(w http.ResponseWriter, r *http.Request) {
	if s.deps.Events == nil {
		writeJSON(w, http.StatusOK, []any{})
		return
	}

	q := r.URL.Query()

	var types []string
	if t := q.Get("types"); t != "" {
		types = strings.Split(t, ",")
	}

	since := time.Now().Add(-defaultEventsWindow)
	if sinceParam := q.Get("since"); sinceParam != "" {
		parsed, err := time.Parse(time.RFC3339, sinceParam)
		if err != nil {
			writeError(w, http.StatusBadRequest, "invalid 'since' — must be RFC3339")
			return
		}
		since = parsed
	}

	limit := defaultEventsLimit
	if limitParam := q.Get("limit"); limitParam != "" {
		parsed, err := strconv.Atoi(limitParam)
		if err != nil || parsed <= 0 {
			writeError(w, http.StatusBadRequest, "invalid 'limit' — must be a positive integer")
			return
		}
		limit = parsed
	}

	evts, err := s.deps.Events(since, types, limit)
	if err != nil {
		writeError(w, http.StatusInternalServerError, "query failed")
		return
	}
	writeJSON(w, http.StatusOK, nonNilSlice(evts))
}

// nonNilSlice returns s, or an empty (non-nil) slice of the same element
// type when s is nil — so a JSON response reads as `[]`, never `null`.
func nonNilSlice[T any](s []T) []T {
	if s == nil {
		return []T{}
	}
	return s
}
