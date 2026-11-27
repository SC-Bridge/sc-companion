# Session Journal

A living journal that persists across compactions. Captures decisions, progress, and context.

## Current State
- **Focus:** Declaration chain written for "sc-companion as local telemetry bridge" — findings, north star, flows, design, and 10 PR-sized plans, all at `docs/telemetry-bridge/`. Gavin approved north star, flows, and design. No product code written yet — this was planning/design only, run through the `outcome-driven-agentic-design` process per his request.
- **BIG UPDATE (2026-11-27):** `GameTelemetryService` is NOT dark on LIVE. Adding `grpc.client.server.enabled=1` to LIVE's `user.cfg` and relaunching gets a full registration + working connection, confirmed with real live data (ship, uec_balance, locomotion) while Gavin sat in his Liberator's hangar. `internal/telemetry/client.go`'s "dormant until CIG ships a build" doc comment and this whole declaration chain's "neither blocked on telemetry" framing are now understatements — it already works, today, with that one `user.cfg` line. See memory capsule `sc-5.0-game-telemetry-grpc` for full detail (cvar naming correction: dotted form `grpc.client.server.enabled`, not the env-var form earlier notes claimed).
- **What's next:** Implementation, starting with Plan 1 (telemetry event translator) and Plan 2 (continuous-state fan-out + snapshot table) — both independent, no shared prerequisites. See `docs/telemetry-bridge/plans/README.md` for build order. Worth live-testing Plan 1/2 against the now-working LIVE connection as they land, not just synthetic frames.
- **Blocked:** Nothing — and this is no longer theoretical: the service is live and reachable right now on Gavin's own LIVE install.
- **Security pass pulled forward (2026-11-27):** a 10-project community survey (5 parallel research agents) turned up two corrections, both rolled into the docs before any code was written — cheap to fix now, would've been expensive after implementation: (1) `crime_stat` downgraded in Plan 7/the disposition table from confirmed-sync to unconfirmed-on-LIVE — a proto extracted from this exact LIVE build shows `ActorState` has no `crime_stat` field at all, so the earlier live-test reading was an absent-field zero, not real data; only `uec_balance` is confirmed. (2) Plan 6 + design.md gained a hazardous-action confirmation gate (`/v1/actions/arm` + short-lived single-use token, config flag `LocalAPIHazardousActionsEnabled` default off) for 9 named actions (self-destruct, eject, mass door/port unlock, power-off), modeled on `zwitched/pitboard`'s precedent — closes a gap where the local API's "no auth, loopback is the boundary" reasoning (correct for reads) had been applied uniformly to action-triggering too.
- **All 10 plans implemented (2026-11-27):** full module builds (`go build ./...`), vets, and tests clean. New: `internal/telemetry/{events,statebus,recorder}.go` (discrete-event translator, continuous-state fan-out, bounded `telemetry_snapshots` table, richer `Snapshot`/`FromFrame`, `UecBalanceTracker`), `internal/localapi/*` (full HTTP+WebSocket server — `/v1/snapshot`, `/v1/events`, `/v1/actions`, `/v1/actions/arm`, `/v1/actions/trigger`, `/v1/live`, with the hazardous-action gate), `internal/otelexport/exporter.go` (OTLP logs+metrics via the Go SDK's own HTTP exporters/batch processor, no bespoke retry logic). Added deps: `github.com/gorilla/websocket`, `go.opentelemetry.io/otel/*`. Re-extracted proto sources committed at `protos/sc/game/telemetry/v1/` (previously only in scratchpad). `SyncWorthyTypes`/`EventCategories()` extended with `telemetry_uec_balance_changed` and a new "Telemetry" dashboard category for the discrete telemetry events.
  - **Not yet verified**: end-to-end against the real running game — the live connection from earlier in this session had already ended (game closed) by the time the local API/OTEL pieces were built. Everything is covered by unit/integration tests with fakes instead. Worth a live pass (run the actual app, hit `/v1/snapshot` and `/v1/live` from a browser, watch a real `uec_balance` change) next time LIVE is up with `grpc.client.server.enabled=1` still in its `user.cfg`.
  - **Not committed** — nothing was staged or committed this session; `git status` still shows pre-existing uncommitted changes from the 2026-11-26 scaffold session (app.go/go.mod/go.sum/config.go base diff, plus unrelated build/ deletions not from this session) alongside everything new from today.
  - SC-HUD's own consumption of the local API remains the deliberately-unplanned next step (see `docs/telemetry-bridge/plans/README.md`).

## Log

### 2026-11-27 — Decision: sc-companion as the local game-data bridge, full declaration chain written

- Gavin proposed: sc-companion becomes the single integration point with the game — captures everything locally, syncs a narrow allowlist upstream to SC Bridge, serves the full feed to local apps (SC-HUD now, a SteamDeck app later) via a new local API, and adds an opt-in OTEL exporter for long-term storage.
- Local-IPC mechanism decided on technical merits (not existing-code inertia): HTTP+WebSocket over gRPC, because SC-HUD's WebView2-hosted frontend can't speak raw gRPC without a translating proxy — matches Decky Loader's real-world precedent (verified via WebSearch).
- Ran the full `outcome-driven-agentic-design` chain at Gavin's explicit request:
  - `docs/telemetry-bridge/findings.md` — current state of the log-event pipeline, the dormant telemetry client, SC-HUD's zero game-data-capture, and the OAuth-listener loopback-trust precedent.
  - `docs/telemetry-bridge/north-star.md` — approved by Gavin as-is.
  - `docs/telemetry-bridge/flows/*.md` (3 flows: local app reading live data, narrowing what reaches SC Bridge, OTEL opt-in) — approved by Gavin as-is.
  - `docs/telemetry-bridge/design.md` — key new decision surfaced here (not discussed in brainstorming): telemetry's *discrete occurrences* (GameEvent enum) join the existing `events` table/sync pipeline; *continuous state* (shields, fuel, FPS, etc.) gets its own new bounded `telemetry_snapshots` table instead of one `events` row per frame, to avoid storage/semantics mismatch. Gavin approved, calling this out as his one open question that wasn't re-litigated.
  - `docs/telemetry-bridge/plans/` — 10 PR-sized plans + README index. At Gavin's request, Plan 7 (sync allowlist for telemetry types) embeds a full disposition table covering every message/field group in the extracted `GameTelemetryService` schema, stating which syncs to SC Bridge (only `uec_balance` and `crime_stat`, matching the existing economy sync category) and why every other field doesn't. Machine-readable copy at `docs/telemetry-bridge/reference/grpc-telemetry-field-disposition.csv`.
- SC-HUD's own consumption of the new local API is explicitly left unplanned (noted in the plans README) — it's a separate repo not yet investigated at this depth; write its own plan(s) once Plans 3–6 ship.
- No code written yet. Next session should start implementing Plan 1 and/or Plan 2.

### 2026-03-24 18:00 — Completed: parser audit and overhaul session

### 2026-03-24 18:00 — Completed: parser audit and overhaul session

- Ran full corpus analysis (180 log files, Jan–Mar 2026) using subagent + `cmd/logtest` harness
- Fixed 10 bugs: case mismatches, duplicate patterns, multi-line format failures, missing severity tier
- Added 19 new patterns across 6 categories (mission, zone, crime, party, misc, player state)
- Implemented generalised multi-line state machine (`pendingType`/`pendingData`) — covers money_sent, party_member_joined, party_member_left
- Restored `blueprint_received` after user confirmed it fires in their live logs
- All 57 patterns verified against 180-file corpus; zero patterns with zero hits (3 internal continuation patterns intentionally emit under a different type name)
- Created `docs/parser-patterns.csv` — full input/output reference
- Updated `bus.go` EventCategories to reflect all current event types
- Created DEVLOG.md and TODO.md from scratch
- Key files changed: `internal/logtailer/parser.go`, `internal/events/bus.go`, `cmd/logtest/main.go`, `docs/parser-patterns.csv`
- 11 commits on main branch this session
