package localapi

import (
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"sort"
	"strings"
	"sync"
	"time"
)

// hazardousActions are the action names that require a fresh, single-use
// confirmation token minted by POST /v1/actions/arm before
// POST /v1/actions/trigger will fire them — see
// docs/telemetry-bridge/design.md § Hazardous action confirmation. This is
// a fixed, named list, not a config option.
var hazardousActions = map[string]bool{
	"v_self_destruct":    true,
	"v_eject":            true,
	"v_emergency_exit":   true,
	"v_power_set_off":    true,
	"v_power_toggle":     true,
	"v_open_all_doors":   true,
	"v_toggle_all_doors": true,
	"v_unlock_all_doors": true,
	"v_unlock_all_ports": true,
}

// confirmTokenTTL is deliberately short — long enough for a genuine
// press-to-arm/release-to-trigger gesture, short enough that a stale token
// from an earlier, unrelated call is useless.
const confirmTokenTTL = 10 * time.Second

type confirmToken struct {
	actionName string
	expiresAt  time.Time
}

// actionArmer mints and single-uses confirmation tokens for hazardous
// actions. Safe for concurrent use.
type actionArmer struct {
	mu     sync.Mutex
	tokens map[string]*confirmToken
}

func newActionArmer() *actionArmer {
	return &actionArmer{tokens: make(map[string]*confirmToken)}
}

func (a *actionArmer) arm(actionName string) (string, error) {
	if !hazardousActions[actionName] {
		return "", fmt.Errorf("%q is not a hazardous action — arming only applies to: %s", actionName, hazardousActionNames())
	}
	token, err := randomToken()
	if err != nil {
		return "", err
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	a.tokens[token] = &confirmToken{actionName: actionName, expiresAt: time.Now().Add(confirmTokenTTL)}
	return token, nil
}

// consume validates and single-uses a token: true only if it exists,
// matches actionName, and hasn't expired. The token is removed either way,
// so a guess-and-retry never gets a second shot at the same token.
func (a *actionArmer) consume(actionName, token string) bool {
	a.mu.Lock()
	defer a.mu.Unlock()

	t, ok := a.tokens[token]
	if !ok {
		return false
	}
	delete(a.tokens, token)
	return t.actionName == actionName && time.Now().Before(t.expiresAt)
}

func randomToken() (string, error) {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return hex.EncodeToString(b), nil
}

func hazardousActionNames() string {
	names := make([]string, 0, len(hazardousActions))
	for n := range hazardousActions {
		names = append(names, n)
	}
	sort.Strings(names)
	return strings.Join(names, ", ")
}

// triggerableAction is a JSON-friendly flattening of
// *telemetryv1.TriggerableAction.
type triggerableAction struct {
	ActionName string `json:"action_name"`
	Category   string `json:"category"`
	Holdable   bool   `json:"holdable"`
}

// handleListActions serves GET /v1/actions — passthrough to the game's
// ListTriggerableActions.
func (s *Server) handleListActions(w http.ResponseWriter, r *http.Request) {
	if s.deps.Actions == nil {
		writeError(w, http.StatusServiceUnavailable, "not connected")
		return
	}
	actions, err := s.deps.Actions.ListActions(r.Context())
	if err != nil {
		writeError(w, http.StatusServiceUnavailable, "not connected")
		return
	}

	out := make([]triggerableAction, 0, len(actions))
	for _, a := range actions {
		out = append(out, triggerableAction{
			ActionName: a.GetActionName(),
			Category:   a.GetCategory(),
			Holdable:   a.GetHoldable(),
		})
	}
	writeJSON(w, http.StatusOK, out)
}

type armRequest struct {
	ActionName string `json:"action_name"`
}

type armResponse struct {
	ConfirmToken string `json:"confirm_token"`
	ExpiresInMs  int64  `json:"expires_in_ms"`
}

// handleArmAction serves POST /v1/actions/arm — mints a short-lived,
// single-use confirmation token for one named hazardous action. Refuses
// everything when LocalAPIHazardousActionsEnabled is off, regardless of
// what's asked for.
func (s *Server) handleArmAction(w http.ResponseWriter, r *http.Request) {
	if !s.cfg.HazardousActionsEnabled {
		writeError(w, http.StatusForbidden, "hazardous actions are disabled (LocalAPIHazardousActionsEnabled is off)")
		return
	}

	var req armRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return
	}

	token, err := s.armer.arm(req.ActionName)
	if err != nil {
		writeError(w, http.StatusBadRequest, err.Error())
		return
	}
	writeJSON(w, http.StatusOK, armResponse{ConfirmToken: token, ExpiresInMs: confirmTokenTTL.Milliseconds()})
}

type triggerRequest struct {
	ActionName   string `json:"action_name"`
	HoldMs       uint32 `json:"hold_ms"`
	ConfirmToken string `json:"confirm_token,omitempty"`
}

type triggerResponse struct {
	Status  string `json:"status"`
	Message string `json:"message"`
}

// handleTriggerAction serves POST /v1/actions/trigger — passthrough to
// TriggerGameAction for ordinary actions; for the nine hazardous actions,
// requires a valid, matching, unexpired, unused confirm_token from a prior
// /v1/actions/arm call. See docs/telemetry-bridge/design.md § Hazardous
// action confirmation.
func (s *Server) handleTriggerAction(w http.ResponseWriter, r *http.Request) {
	if s.deps.Actions == nil {
		writeError(w, http.StatusServiceUnavailable, "not connected")
		return
	}

	var req triggerRequest
	if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
		writeError(w, http.StatusBadRequest, "invalid JSON body")
		return
	}

	if hazardousActions[req.ActionName] {
		if !s.cfg.HazardousActionsEnabled {
			writeError(w, http.StatusForbidden, "hazardous actions are disabled (LocalAPIHazardousActionsEnabled is off)")
			return
		}
		if !s.armer.consume(req.ActionName, req.ConfirmToken) {
			writeError(w, http.StatusPreconditionRequired, "confirmation required — call /v1/actions/arm first")
			return
		}
	}

	resp, err := s.deps.Actions.TriggerAction(r.Context(), req.ActionName, req.HoldMs)
	if err != nil {
		writeError(w, http.StatusServiceUnavailable, "not connected")
		return
	}
	writeJSON(w, http.StatusOK, triggerResponse{Status: resp.GetStatus().String(), Message: resp.GetMessage()})
}
