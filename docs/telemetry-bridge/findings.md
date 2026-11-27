---
description: What exists today in sc-companion, SC-HUD, and the game's GameTelemetryService that bears on turning sc-companion into a local telemetry bridge
tags: [sc-companion, telemetry, sc-hud, grpc, websocket, otel, declaration-chain]
audience: { human: 30, agent: 70 }
purpose: { findings: 100 }
---

# Findings: sc-companion as a local telemetry bridge

**Question**: What does sc-companion already have, what does the game's telemetry service offer, and what do other local apps (starting with SC-HUD) currently do for game data — that bears on making sc-companion the single local integration point with Star Citizen?

---

**Finding**: sc-companion already has a complete capture → persist → sync pipeline, but it only carries Game.log-derived events. A second, fully separate pipeline exists for live game telemetry (gRPC) — built, wired into the app, but connecting to nothing, because the game build in use does not register the service. No other app reads from sc-companion today; SC-HUD (the only other local app in this ecosystem) has no game-data capture of its own at all. The local trust boundary for "a server on 127.0.0.1 needs no auth" already has one precedent in this codebase.

---

## Evidence

### The existing log-event pipeline (built, working, log-only)

```mermaid
flowchart LR
    tailer["Game.log tailer"] --> bus["events.Bus"]
    bus --> coalesce["coalesce.Process<br/>(multi-line merge)"]
    coalesce --> store["db.InsertEvent<br/>(SQLite: events table)"]
    coalesce --> jsonl["JSONL event log"]
    coalesce --> frontend["Wails EventsEmit<br/>(dashboard)"]
    store --> sync["sync.Client<br/>(10s batch loop)"]
    sync -->|"SyncWorthyTypes only"| api["SC Bridge API<br/>/companion/events"]

    %% MEANING: every Game.log line that parses becomes an events.Event,
    %% which always persists locally and always reaches the frontend;
    %% only a named allowlist of types also goes upstream.
```

Every parsed event is tagged `Source: "log"` and flows through one bus to four destinations: local SQLite, a JSONL file, the live dashboard, and — for a subset — the SC Bridge API.

| Piece | What it does | Where |
|---|---|---|
| `events.Event{Type, Source, Timestamp, Data}` | The shared event shape | [bus.go:9-14](internal/events/bus.go) |
| `events.SyncWorthyTypes` | Explicit allowlist (session, ship activity, mission lifecycle, location, economy) deciding what's eligible to sync upstream | [bus.go:18-39](internal/events/bus.go) |
| `Bus.Subscribe` handler | Persists to SQLite, writes JSONL, always emits to frontend | [app.go:174-193](app.go) |
| `store.InsertEvent` / `UnsyncedEvents` / `MarkSynced` | SQLite `events`/`state`/`sync_cursor` tables | [store.go](internal/store/store.go) |
| `sync.Client.Run` | 10s ticker; batches unsynced rows, filters through `syncCheck` (currently `SyncWorthyTypes`), POSTs `{endpoint}/companion/events`, marks even filtered-out rows synced so they aren't retried | [client.go:68-104](internal/sync/client.go) |

> [bus.go](internal/events/bus.go) — Event shape, allowlist, category metadata for the UI
> [app.go:174-193](app.go) — the one place events are persisted/emitted/synced
> [client.go](internal/sync/client.go) — upstream sync mechanics

### The telemetry pipeline (built, wired, not yet connectable)

```mermaid
flowchart LR
    game["Game's local gRPC server<br/>(127.0.0.1:2942)"] -.->|"not registered<br/>in current builds"| tclient["telemetry.Client.Run<br/>(retry 5s→60s backoff)"]
    tclient --> frame["onFrame callback"]
    frame --> snap["telemetry.FromFrame<br/>(flattens ~10 fields)"]
    snap --> appstate["App.telemetrySnap<br/>(in-memory only)"]
    appstate --> frontend2["Wails EventsEmit<br/>'telemetry' / 'telemetry_status'<br/>(no consumer yet)"]

    %% MEANING: the client is live code, fully wired into app startup,
    %% but the dotted line is the one link that doesn't exist yet —
    %% CIG hasn't shipped a build where the service registers.
    %% GOTCHA: frames never reach SQLite or the sync pipeline today —
    %% they only ever update one in-memory struct.
```

| Piece | What it does | Where |
|---|---|---|
| `telemetry.Client` | Dials `127.0.0.1:2942`, retries forever, never treats absence as fatal | [client.go](internal/telemetry/client.go) |
| `telemetry.Snapshot` / `FromFrame` | Flattens a raw frame into ~10 fields (ship name/class/health/shields/fuel/speed, player health/oxygen, FPS/ping/shard) — explicitly "deliberately minimal" | [snapshot.go](internal/telemetry/snapshot.go) |
| `App.startTelemetry` / `onTelemetryFrame` / `onTelemetryStatus` | Wired into `startup()`; stores the latest snapshot in memory; emits Wails events `"telemetry"` and `"telemetry_status"` | [app.go:283-323](app.go) |
| `App.TriggerGameAction` / `ListTriggerableActions` | Bound methods for the request/response RPCs, usable once connected | [app.go:338-369](app.go) |
| `config.TelemetryEnabled/Host/Port` | Already configurable, default `127.0.0.1:2942`, enabled by default | [config.go:22-28](internal/config/config.go) |

> [client.go](internal/telemetry/client.go) — package doc, now outdated: "As of the 5.0 PTU builds tested, CIG has not yet shipped a build where the service actually registers"
> **Superseded this session.** Adding `grpc.client.server.enabled=1` to LIVE's `user.cfg` (channel `D:\Roberts Space Industries\StarCitizen\LIVE`, version `4.10.201.48085`) and relaunching produced a full service registration in `Game.log` (`<Register Service> ... GameTelemetryService ... 127.0.0.1:2942`), confirmed listening via `netstat`, and a direct test connection returned real live data (actual ship name/class, `uec_balance`, correct seated locomotion state). **The service is not dark on LIVE — it works today, with one `user.cfg` line, no PTU required.** Some fields (health, shields, fps, shard_id, player_name, crime_stat) read zero/empty in the hangar. **Now explained** — see "What community telemetry projects reveal" below: those fields likely don't exist at all in LIVE's actual wire schema; our generated Go client was built from a newer PTU-era proto, so missing fields just decode as zero. The dormant-client framing throughout this document and `internal/telemetry/client.go`'s doc comment should be updated accordingly when this work resumes.
> [sc-5.0-game-telemetry-grpc memory capsule] — confirms the service lives in `StarCitizen.exe`, client-hosted, toggled by `grpc-client-server-enabled`/`-port`/`-external` cvars
> [types.proto / api.proto, extracted this session] — the full schema is far larger than `Snapshot` surfaces: `VehicleState` (shields with per-face level, annunciators, quantum travel with spool/calibration ratio and ETA, door states), `ActorState` (crime_stat, uec_balance, operator_mode, tracked contract), `EventsFrame` (actor spawn/dead/enter-seat/leave-seat/respawn/downed), `GameDebugInfo` (shard_id, network, server performance) — none of this reaches `Snapshot.FromFrame` today

### What community telemetry projects reveal (schema drifts by build/channel)

A survey of ten community GitHub projects built on this same service (`zoomphoto/Star-Citizen-Telemetry`, `magmahindenburg/StarCitizenTelemetry`, `dodoslavn/StarCitizen_Telemetry`, `Sokren/sc-telemetry-deck`, `Purzifal/sc_make_proto`, `crypticsh/sctelemetry`, `zwitched/pitboard`, `lordtempis/sc-cockpit`, `VeeLume/sc-nav`, `NoNaNelson/StarCitizenTelemetryServerExample`), fetched and cross-checked this session, surfaced one finding load-bearing enough to change how this project handles the schema, plus a safety precedent worth weighing.

**The schema is not one fixed shape — it grows release to release, and LIVE and PTU are on different versions of it.** `magmahindenburg/StarCitizenTelemetry` extracted its proto directly from the *exact* LIVE build this session tested against (`4.10.3-live.13220821`, file version `4.10.201.48085`) and its `ActorState` has only four fields: `locomotion`, `crew_role`, `seat_name`, `uec_balance`. No `crime_stat`, `operator_mode`, `location`, or `player_name`. `Sokren/sc-telemetry-deck`'s own build-history table confirms why: `crime_stat`/`operator_mode`/`location`/`player_name`, plus `VehicleState.header`/`game`/`quantum_travel`, were all added starting at 5.0 PTU build `13273298` — builds that came *after* LIVE's current schema and that are themselves currently broken (service registers but the gRPC port never opens — "Not started, port 2942 closed" for both `13273298` and `13284307`). `VehicleState.shields`/`health`/`master_mode` were added even earlier, at the *first* 5.0 PTU builds — also after LIVE's current schema.

> [magmahindenburg/StarCitizenTelemetry](https://github.com/magmahindenburg/StarCitizenTelemetry) — proto extracted from LIVE `4.10.201.48085` itself; `ActorState` has no `crime_stat`
> [zoomphoto/Star-Citizen-Telemetry](https://github.com/zoomphoto/Star-Citizen-Telemetry) — independently extracted proto agrees: no `crime_stat`, no `FrameHeader`/`GameFrame`/`VehicleQuantumTravel` at all
> [Sokren/sc-telemetry-deck, docs/api/game-telemetry-api.md](https://github.com/Sokren/sc-telemetry-deck/blob/main/docs/api/game-telemetry-api.md) — explicit per-build schema history table

**This fully explains this session's zero/empty-field mystery.** The `.proto` extracted earlier this session came from a 5.0 PTU build (newer schema, more fields). Protobuf's wire format silently decodes a field the sender never populated as that type's zero value — indistinguishable from "the field is genuinely zero" at the Go struct level. `uec_balance=134682` and `locomotion=SEATED` are real (those fields exist on LIVE's actual schema); `health=0`, `shields=0`, `crime_stat=0`, `fps=0`, `shard_id=""`, `player_name=""` are very likely all absent-field defaults, not real readings — not a hangar-specific quirk at all. **Consequence: any client talking to a specific build/channel needs its proto extracted from *that* build/channel, not reused from a different one** — this project's own re-extraction note ("re-extract protos for the version in question... format can change release to release") undersold how real this is.

**Cvar-set also differs by build.** `magmahindenburg`'s 5.0.202.205 PTU extraction found *separate* `grpc-client-server-port` (default `2942`) and `grpc-client-server-external` cvars — but this session's own byte-level scan of LIVE `4.10.201.48085` found only a single combined `grpc-client-server-address` cvar (default `127.0.0.1:2942`), no separate port/external. Both are correct for their respective build — not a contradiction, a genuine difference.

**`TriggerGameAction` may not work at all on LIVE.** Multiple independent sources (`lordtempis/sc-cockpit`'s README, `zwitched/pitboard`'s README, `Sokren/sc-telemetry-deck`'s README) describe 4.10.x LIVE as "information display only" — action-triggering is a 5.0-PTU-only capability. `sc-telemetry-deck`'s docs do give a concrete, specific action allowlist for 5.0 PTU (112 actions: lights, mobiGlas/flashlight/starmap, 34 player emotes, seat actions incl. eject/emergency-exit, ship power/movement/docking/quantum/radar/hailing) — notably **no weapons-fire or gimbal-lock actions exist at all**, and on 5.0 PTU specifically, every door/lock/port action (`v_open_all_doors`, `v_unlock_all_doors`, `v_unlock_all_ports`, etc.) returns `FAILED`.

> [lordtempis/sc-cockpit](https://github.com/lordtempis/sc-cockpit), [zwitched/pitboard](https://github.com/zwitched/pitboard), [Sokren/sc-telemetry-deck](https://github.com/Sokren/sc-telemetry-deck) — all independently describe LIVE as display-only for actions

**A real-world precedent for guarding hazardous actions exists.** `zwitched/pitboard` — architecturally the closest analog to this project's planned local API (same loopback-by-default HTTP+WebSocket model) — gates its riskiest actions (self-destruct, eject, main power off, opening/unlocking doors/ports/cargo) behind three independent conditions: armed in local settings, request originates from the same PC (not a LAN device), and a long-press-minted one-time confirmation token. Everything else (read access, non-hazardous actions) needs none of that. This project's [design.md](design.md) currently applies the same "no auth, loopback is the boundary" reasoning uniformly to *reading* data and to *triggering actions* — pitboard's split suggests those are different risk classes (a stray/buggy local-API call reading your shield level is harmless; one firing `v_self_destruct` is not).

> [zwitched/pitboard](https://github.com/zwitched/pitboard) — documented three-factor gate on hazardous actions; LAN access additionally requires a per-session random token, constant-time compared, redacted from logs

**Frame-section presence is itself meaningful and currently undistinguished.** `zwitched/pitboard`'s README states the exact ambiguity this session hit empirically: "a frame can omit sections, and proto3 omits zeros, so a missing section is kept from the previous frame and a zero inside a section that did arrive is a real zero." This project's [design.md](design.md) continuous-state handling doesn't yet track "was this field/section present in the frame" separately from "what's its last known value" — worth doing before treating any numeric telemetry field as trustworthy.

**Independent validation of the chosen local-API shape.** `crypticsh/sctelemetry` and `zwitched/pitboard` are both, today, doing almost exactly what [design.md](design.md) proposes: a Go/Node/Python process reads the local gRPC service, re-serves it on loopback HTTP+WebSocket for other local consumers (browsers, tablets), and separately reads Game.log for higher-level facts the gRPC stream doesn't carry (shard, place, jurisdiction, shop history — `crypticsh` explicitly). No community project does the gRPC→local-WebSocket bridge any differently; this validates the design's core mechanism, independent of the browser-engine-client argument already made.

### The local-server trust-boundary precedent

sc-companion already runs one unauthenticated HTTP server bound to loopback: the OAuth callback listener.

> [oauth.go:40](internal/auth/oauth.go) — `net.Listen("tcp", "127.0.0.1:0")`, serving `/callback` with no auth, torn down once the flow completes

This is the only other local-server code in the project; it establishes that "bound to `127.0.0.1`" is already treated as a sufficient trust boundary here, not a new one this project would be inventing.

### SC-HUD: zero game-data capture today

> [SC-HUD/README.md] — a WebView2 overlay (F3 toggle) that renders `https://scbridge.app` (or a configured `OverlayUrl`) inside the game window; settings are UI/display-only (`ToggleHotkey`, `GameProcessName`, `OverlayOpacity`, `HideWhenGameLosesFocus`, `AllowedOrigins`)
> [SC-HUD/PLAN.md, DECISIONS.md, TODO.md — grepped for telemetry/companion/localhost/websocket/grpc] — no hits describing game-data capture; the only relevant line is a DECISIONS.md note that "the sc-companion project uses the same pattern successfully," referring to an unrelated prior architecture decision

SC-HUD is a pure browser overlay. It has no code today that talks to the game, to sc-companion, or to any local data source — it would be a net-new consumer, not a migration from an existing mechanism.

### Why the local-IPC question matters for SC-HUD specifically

SC-HUD's renderer is WebView2 (a Chromium-family browser engine hosting `scbridge.app`). Browser engines cannot speak raw gRPC client-side — they lack access to the HTTP/2 trailers grpc-web needs — without a translating proxy (grpc-web + Envoy, or a server natively emitting grpc-web). Decky Loader, the standard SteamDeck homebrew overlay framework (native backend feeding a CEF-hosted frontend — the closest real-world precedent to "native companion app feeding a browser-hosted overlay"), independently converged on JSON-RPC over WebSockets for exactly this reason.

> WebSearch, this session — Decky Loader architecture confirms JSON-RPC-over-WebSocket, not gRPC, for a native-backend/CEF-frontend split

---

## Gaps

- Not verified at runtime: nothing in this codebase has ever connected to a live `GameTelemetryService` — all telemetry-pipeline claims above are static-code findings, not observed behavior.
- Unknown: whether SC-HUD's `AllowedOrigins`/WebView2 configuration would need changes to let its JS reach a `127.0.0.1` WebSocket/HTTP endpoint — not investigated in this pass.
