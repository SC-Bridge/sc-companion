package localapi

import (
	"net"
	"net/http"
	"net/url"
	"strconv"
)

// onlyThisPC refuses requests that did not come from this PC.
//
// Binding to 127.0.0.1 keeps other machines out, but not web pages: any
// website open in a browser on this PC can send requests to 127.0.0.1.
// Without this check such a page could trigger ordinary game actions, and a
// site using DNS rebinding (its own hostname pointed at 127.0.0.1) could
// read every response. So:
//
//   - The Host header must be 127.0.0.1, localhost or [::1] on this port,
//     which is what DNS rebinding cannot fake.
//   - A request carrying an Origin header, which browsers add, must come
//     from a page on this PC or from SC Bridge's own site, which SC-HUD
//     shows inside the game. Native clients send no Origin and are
//     unaffected.
func (s *Server) onlyThisPC(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		host, port, err := net.SplitHostPort(r.Host)
		if err != nil || !isLoopbackHost(host) || port != strconv.Itoa(s.cfg.Port) {
			writeError(w, http.StatusForbidden, "requests must be addressed to 127.0.0.1 or localhost")
			return
		}
		if origin := r.Header.Get("Origin"); origin != "" && !trustedSites[origin] {
			u, err := url.Parse(origin)
			if err != nil || !isLoopbackHost(u.Hostname()) {
				writeError(w, http.StatusForbidden, "requests from web pages must come from a page on this PC")
				return
			}
		}
		next.ServeHTTP(w, r)
	})
}

// trustedSites are the web origins, other than pages on this PC, allowed to
// call the local API: SC Bridge itself, as SC-HUD shows it in the game.
var trustedSites = map[string]bool{
	"https://scbridge.app":         true,
	"https://staging.scbridge.app": true,
}

// isLoopbackHost accepts a bare host as net.SplitHostPort or url.Hostname
// returns it, so IPv6 arrives without brackets.
func isLoopbackHost(host string) bool {
	switch host {
	case "127.0.0.1", "localhost", "::1":
		return true
	}
	return false
}
