---
description: Architecture for sc-companion as the local game-data bridge — local API, telemetry capture, narrowed upstream sync, and OTEL export
tags: [sc-companion, design, telemetry, local-api, websocket, otel, declaration-chain]
audience: { human: 45, agent: 55 }
purpose: { design: 100 }
---

# sc-companion as the Local Game-Data Bridge — Design

## Context

This design makes real the three flows in [flows/](flows/): a local app reading live game data without talking to the game itself, a narrow named allowlist deciding what reaches SC Bridge, and an opt-in OTEL export independent of both. It's built against the [north-star](north-star.md) declarations and the current-state facts in [findings](findings.md).

Two capture pipelines already exist and keep working unchanged: the Game.log tailer → `events.Bus` → SQLite/sync (log-sourced), and the dormant `telemetry.Client` → in-memory `Snapshot` (telemetry-sourced, currently receiving nothing). This design adds two new consumers of that same captured data — a local HTTP+WebSocket server, and an OTEL exporter — and extends telemetry capture from "one in-memory snapshot" to "a first-class second source alongside Game.log."

## Constraints

- Pure-Go, CGO-free (the project already depends on `modernc.org/sqlite` specifically to avoid CGO on Windows) — any new dependency (WebSocket library, OTLP exporter) must not reintroduce it.
- The `events` table's shape (`Type, Source, Timestamp, DataJSON`) doesn't change — `Source: "telemetry"` is already a valid value with no migration needed.
- Nothing here may require the player to be logged into SC Bridge. Local capture, the local API, and OTEL export all work with no `authInfo` at all (unlike `startSync`, which already requires it).
- A port already in use, or the telemetry service still being dark, must degrade exactly like the existing telemetry client does: log it, don't block startup, keep retrying/serving what's available.
- The local server's bind address is not a config option. It is hardcoded to `127.0.0.1`. This is what makes "no additional auth" a sound decision rather than an oversight — see Trade-offs.

## Design

### One capture point, three independent subscribers

Today, discrete events have one producer (`events.Bus.Publish`) and effectively one real subscriber (the handler in `app.go` that persists + emits + feeds sync). Continuous telemetry has one producer (`telemetry.Client.onFrame`) and one subscriber (`App.onTelemetryFrame`, updating one in-memory struct).

This design keeps both producers as they are and gives each a second and third subscriber: the new local API server, and the new OTEL exporter. Nothing about the producers changes.

```mermaid
flowchart TB
    logtailer["Game.log tailer"] --> bus["events.Bus<br/>(discrete)"]
    telclient["telemetry.Client"] --> tbus["telemetry fan-out<br/>(continuous, new)"]

    bus --> existing["Existing: SQLite + JSONL<br/>+ dashboard + sync.Client"]
    bus --> localapi["Local API server<br/>(new)"]
    bus --> otel["OTEL exporter<br/>(new)"]

    tbus --> inmem["Existing: in-memory Snapshot"]
    tbus --> localapi
    tbus --> otel

    %% MEANING: discrete events and continuous telemetry are separate
    %% producers; the local API and OTEL exporter each subscribe to both,
    %% alongside the subscribers that already exist.
```

`telemetry fan-out` is new: today `onTelemetryFrame` calls exactly one thing. It becomes a tiny `Subscribe`/`Publish` pair mirroring `events.Bus`, so adding a consumer never means touching `app.go`'s wiring again.

### Telemetry: discrete events vs. continuous state

The telemetry schema (`types.proto`) contains both kinds of data, and they don't belong in the same place:

- **Discrete occurrences** — `GameEvent` (ACTOR_SPAWN, ACTOR_DEAD, ENTER_SEAT, LEAVE_SEAT, RESPAWN, DOWNED) and similar point-in-time facts. These are semantically identical to a Game.log-derived event: something happened once. These become `events.Event{Source: "telemetry", Type: "telemetry_actor_downed", ...}` and flow through the *existing* `events.Bus`, persisted to the *existing* `events` table, visible to sync's allowlist exactly like log events are. A new, small translator (`internal/telemetry/events.go`, alongside the existing `snapshot.go`) maps `EventsFrame` entries to `events.Event` and calls `bus.Publish` — the same bus the log tailer already uses.
- **Continuous state** — `VehicleState`, `ActorState`, `GameFrame`, and similar fields describe *current* state, not occurrences. Treating every frame as an `events` row would flood local storage with near-duplicate rows and doesn't match how anything else in the app reads "an event." Continuous state stays out of the `events` table. It's held as a single latest-known value in memory (as `Snapshot` already is today, just fuller), plus a periodic snapshot written to a new, separate, bounded table — see below.

This is the one place this design deliberately diverges from the Game.log-style "every capture is an events row": it contains the volume problem at the point frames are received, rather than letting it leak into the event store, the sync allowlist, or every consumer that reads from `events`.

### Local history for continuous state

A local app that opens mid-session needs some recent history, not just "right now" (flow: [local-app-reads-live-game-data](flows/local-app-reads-live-game-data.md), stage 2). A new `telemetry_snapshots` table (separate from `events`, no schema change to it) holds one row per periodic interval (an architectural choice, not a per-frame log) with the flattened state fields, pruned past a bounded retention window. The in-memory latest-value feeds the HTTP snapshot endpoint and the WebSocket push directly (lowest latency); the table only serves "what was it like a few minutes ago."

### The local HTTP+WebSocket API

A new package, `internal/localapi`, started from `app.go`'s `startup()` the same way `startTelemetry`/`startSync` are — unconditionally, gated only by a new `LocalAPIEnabled` config flag, requiring no `authInfo`.

| Endpoint | Method | Purpose |
|---|---|---|
| `/v1/snapshot` | GET | Latest known state — vehicle/actor/game, from the in-memory value |
| `/v1/events` | GET | Discrete events, filterable by type/time, for "what happened recently" |
| `/v1/actions` | GET | `ListTriggerableActions`, passthrough to the existing telemetry client |
| `/v1/actions/arm` | POST | Mints a short-lived, single-use confirmation token for a named hazardous action — see below |
| `/v1/actions/trigger` | POST | `TriggerGameAction`, passthrough — hazardous actions require a valid token from `/v1/actions/arm` |
| `/v1/live` | WebSocket | Push channel: every discrete event and every continuous-state update, as they happen |

Messages on `/v1/live` share one small envelope — `{kind: "event" | "state", source, payload}` — so a consumer built today keeps working once telemetry goes live and starts producing richer payloads (north star: "gains that richness automatically, without being rewritten"). The `/v1` prefix is the extension point: a breaking change becomes `/v2`, never a silent shape change under a consumer's feet.

Bound to `127.0.0.1` only, on a configurable port (`LocalAPIPort`, default `7942` — distinct from the telemetry client's `2942`; an arbitrary but concrete default, open to change). No authentication for reads or ordinary actions — see Trade-offs. Hazardous actions are the one carve-out — see immediately below.

### Hazardous action confirmation

A real-world precedent for this local-API shape — [zwitched/pitboard](https://github.com/zwitched/pitboard), the closest community analog to this design — gates actions like self-destruct, eject, and door/port unlock behind extra confirmation, while leaving reads and ordinary actions ungated. This design adopts the same split, scaled to a loopback-only (no LAN) server:

- A short, maintained **hazardous actions list** — drawn from `sc-telemetry-deck`'s own "dangerous actions" documentation: `v_self_destruct`, `v_eject`, `v_emergency_exit`, `v_power_set_off`, `v_power_toggle`, `v_open_all_doors`, `v_toggle_all_doors`, `v_unlock_all_doors`, `v_unlock_all_ports`.
- For any other action, `/v1/actions/trigger` behaves exactly as already described — pure passthrough, no extra ceremony.
- For a hazardous action, `/v1/actions/trigger` requires a `confirm_token` obtained from a prior call to `/v1/actions/arm` naming that same action. A token is single-use and expires quickly (on the order of seconds) — the intent is that a deliberate UI gesture (e.g. a HUD button held down: press mints the token via `/arm`, release calls `/trigger` with it) produces one naturally, while a static "always send confirm=true" flag in a careless or malicious script does not.
- Gated behind its own config flag, `LocalAPIHazardousActionsEnabled` (default `false`) — with it off, `/v1/actions/arm` refuses every request and hazardous actions are simply unreachable through the local API, full stop.
- This is a confirmation mechanism, not an authorization mechanism — it doesn't change who can call the local API (still: anyone on the loopback interface), only how deliberate a hazardous call has to look. It exists because the consequence of "the local API fired an action" and "the local API fired `v_self_destruct`" are not the same severity, even though both cross the same trust boundary.

> Separately, per [findings.md](findings.md#what-community-telemetry-projects-reveal-schema-drifts-by-buildchannel), several community sources report `TriggerGameAction` as display-only/non-functional on 4.10.x LIVE regardless — so this gate may currently have little live to guard on LIVE specifically. It still applies in full once/if PTU telemetry (where actions do work) becomes usable again, and costs nothing to have in place now.

### Upstream sync: no new mechanism needed

`sync.Client` already batches whatever `events.SyncWorthyTypes` marks eligible and POSTs it, regardless of `Source`. Once the telemetry-event translator above starts publishing `Source: "telemetry"` events onto the same bus, making any of them sync-eligible is adding a map entry — the same action as adding a new log-derived type today. No new code path. Continuous-state frames are never sync-eligible by construction, since they never become `events.Event`s in the first place.

### OTEL export

A new package, `internal/otelexport`, subscribing to both the discrete bus and the continuous telemetry fan-out, independently of the sync allowlist (flow: [player-opts-into-otel-export](flows/player-opts-into-otel-export.md) — a player who opts in gets everything).

- **Mapping**: discrete events → OTLP **log records** (one per event, type and data as attributes) — they're occurrences, which is what a log record is for. Continuous state fields → OTLP **metrics** (gauges for health/shields/fuel/speed/FPS/ping, etc.) — they're numeric time series, which is what a metric is for. No traces — nothing here has a causal request/span structure to represent.
- **Transport**: standard OTLP exporter (the Go OpenTelemetry SDK's own HTTP or gRPC exporter — either is a standard, off-the-shelf OTLP client, not something this project writes). Config: `OTELEnabled` (default `false`), `OTELEndpoint`, `OTELHeaders` (for collectors needing an API key, e.g. a managed backend). `OTELEndpoint` is the collector's base URL, as `OTEL_EXPORTER_OTLP_ENDPOINT` is (e.g. `http://localhost:4318`); logs go to `/v1/logs` and metrics to `/v1/metrics` under it. An endpoint already ending in one of those paths is taken back to its base.
- **Failure handling**: rely on the OTEL SDK's own batch processor and built-in retry/backoff — don't hand-roll this. A sustained failure logs locally via `slog` (surfacing where the player can see it) and otherwise has zero effect on local capture or the local API, which don't depend on export succeeding.
- **Opt-out**: calling the SDK's own `Shutdown()` on the batch processor flushes in-flight data and stops cleanly — satisfies "nothing left in flight" with no bespoke persistence/queueing logic to write or maintain.

### Config additions

```
LocalAPIEnabled               bool    (default true)
LocalAPIPort                  int     (default 7942)
LocalAPIHazardousActionsEnabled bool  (default false)
OTELEnabled      bool    (default false)
OTELEndpoint     string  (default "")
OTELHeaders      map[string]string (default empty)
```

No `LocalAPIHost` — see Constraints.

### Cross-Cutting Concerns

- **Lifecycle**: both new subscribers start in `startup()` alongside `startTelemetry`/`startSync`, scoped to the same `svcCtx`, torn down the same way on shutdown. Neither depends on the other being enabled.
- **Trust boundary**: the local API's lack of auth and the OAuth callback listener's lack of auth rest on the same fact — binding to `127.0.0.1` is the boundary, not a token. A process on the same machine that could reach a loopback socket could already read `Game.log` or the SQLite file directly; a bearer token on the local API would protect against nothing this threat model doesn't already concede. The one exception is hazardous actions (above) — not because the trust boundary is different, but because the blast radius of an accidental or careless call is.
- **Web pages are not local processes**: a browser on this PC lets any website send requests to `127.0.0.1`, so loopback alone does not keep websites out. The server therefore refuses a request whose `Host` is not `127.0.0.1`, `localhost` or `[::1]` on its own port (what DNS rebinding cannot fake), and a request whose `Origin` is not a page on this PC or SC Bridge's own site (`https://scbridge.app`, `https://staging.scbridge.app`), the site SC-HUD shows. Native clients send no `Origin` and are unaffected. Without this, any open website could fire ordinary game actions, and a rebinding site could read every response.
- **Backpressure**: a slow or stalled WebSocket consumer must never block the producer side (log tailer, telemetry client). Each `/v1/live` connection gets its own bounded outgoing buffer; a consumer that can't keep up gets disconnected, not allowed to stall everyone else. This is internal to `internal/localapi` and doesn't leak to any other package.

## Trade-offs

| Chose | Over | Gave up | Got |
|---|---|---|---|
| HTTP + WebSocket for the local API | gRPC | Strong typing/codegen for local consumers | Any local app can connect, including browser-engine-hosted ones (SC-HUD today) |
| Separate bounded snapshot table for continuous state | One `events` row per frame | Per-tick historical fidelity | Bounded storage; the `events` table keeps meaning "something happened" everywhere it's read |
| No local API authentication | A shared local token | Defense-in-depth against another local process | Simplicity consistent with the one precedent this codebase already has, and with the actual threat model |
| Arm/confirm token for hazardous actions only (not all actions, not reads) | A blanket token for the whole local API, or no gate on hazardous actions at all | A small amount of extra ceremony for 9 specific action names | A deliberate-gesture check on the handful of actions whose accidental firing actually matters, at zero cost to everything else |
| OTEL exports everything, unfiltered by the sync allowlist | Reusing `SyncWorthyTypes` for OTEL too | One shared "what leaves the machine" list | The north star's actual promise: a player's own backend gets everything, because it's theirs |

## Alternatives Considered

- **Direct gRPC to local consumers** — rejected: browser-engine-hosted clients (SC-HUD's WebView2) can't speak it without a translating proxy. See [findings](findings.md).
- **Shared SQLite file, read directly by other local apps** — rejected in brainstorming: no live-push primitive, and multiple readers against a writer-locked SQLite file is its own class of problem this design avoids entirely by not going there.
- **One `events` row per telemetry frame** — rejected above: volume/semantics mismatch with the existing discrete-event model.
- **Reusing `SyncWorthyTypes` to also gate OTEL export** — rejected: conflates "what SC Bridge needs" with "what the player wants in their own backend," which are different lists answering different questions.

## Risks and Mitigations

| Risk | Mitigation |
|---|---|
| Local API port already in use (previous instance, port conflict) | Log and continue without the local API, same as the telemetry client already does for an absent service — never block startup |
| A slow WebSocket consumer backs up the server | Per-connection bounded buffer; disconnect, don't block |
| Telemetry frame rate is unknown (service has never been observed live) | The bounded-snapshot-table interval and in-memory-only live push are both insulated from frame rate — worst case, the interval needs tuning once real data arrives, not a redesign |
| A new OTLP dependency pulls in CGO transitively | Verify at implementation time; both Go OTEL SDK exporters (HTTP and gRPC) are pure-Go |
| A local app (or a bug in one) fires a hazardous action unintentionally | Hazardous actions require a fresh, single-use `/v1/actions/arm` token and are off entirely unless `LocalAPIHazardousActionsEnabled` is set — see Hazardous action confirmation |
| A field read from telemetry is actually an absent-field zero default, not real data, because the running build's wire schema differs from whatever `.proto` the client was generated from | Always extract the `.proto` from the exact build/channel being connected to, never reuse one extracted from a different build — see [findings.md](findings.md#what-community-telemetry-projects-reveal-schema-drifts-by-buildchannel). Treat any telemetry field as unconfirmed until checked against the proto for the build actually in use |
