---
description: Plan for rewriting sc-companion (and later SC-HUD's overlay) in Rust with a Slint UI, in PR-sized increments
tags: [sc-companion, rust, slint, rewrite, telemetry, plan]
audience: { human: 60, agent: 40 }
purpose: { plan: 85, design: 15 }
---

# Plan: sc-companion in Rust

## Why

The Go + Wails companion spends almost all of its memory on the embedded web engine, not on its own work. Measured on the same PC with Star Citizen 5.0:

| Build | Private memory | Processes |
|---|---|---|
| Go + Wails companion (Mar 2026 release, idle) | 387 MB | 7 (Go 25 MB, WebView2 ~362 MB) |
| Rust + Slint spike, software renderer, live in flight, 536×460 | 5.5 MB | 1 |
| The same at 2560×720 | 11.3 MB | 1 |
| The same at 2560×720, every value changed 60×/s | 11.1 MB, under 1% CPU | 1 |

Slint's default OpenGL renderer cost 174 MB in the same spike (the GPU driver's stack), so the app uses the software renderer.

## Decisions already made

- **Rust, with Slint for the UI**, drawn by Slint's software renderer. Slint is used under its royalty-free desktop licence. That licence requires the `AboutSlint` widget in an About screen and a "Made with Slint" badge on the download page.
- **Three phases.** Phase 1 is the engine: telemetry, Game.log, local store, sync, local API and OTEL. Phase 2 is the front end; Gavin is designing it. Phase 3 folds SC-HUD's overlay in, as an option that can be switched on and off.
- **Spooner Systems is a reference for what the game's data means**: fields, units, Game.log lines and setup steps. Its code, layouts and models are not copied, and our screens are our own design.
- **The Go companion keeps shipping until the Rust build matches it.** Both live in this repository while the rewrite is in progress.
- **Same data on disk and on the wire.** The Rust build opens the existing `%APPDATA%\SCBridge\companion.db` and `config.yaml`, and syncs to the same `/companion/events` API. An update keeps the player's history and sign-in.

## Layout

A Cargo workspace at the repository root, beside the Go module:

| Crate | Holds | Replaces |
|---|---|---|
| `crates/gamelog` | Game.log parser and tailer | `internal/logtailer` |
| `crates/telemetry` | GameTelemetryService client, passphrase discovery, frame-to-event translation | `internal/telemetry` |
| `crates/companion-core` | Event type, sync allowlist, dedup, SQLite store, config, paths. Not named `core`, which clashes with Rust's standard library | `internal/events`, `internal/store`, `internal/config` |
| `crates/sync` | SC Bridge sign-in and event sync | `internal/auth`, `internal/sync` |
| `crates/localapi` | Local HTTP + WebSocket API | `internal/localapi` |
| `crates/runtime` | Runs every part together; `companion-headless` runs it without a window | `startup()` in `app.go` |
| `crates/otel` | Optional OTLP export | `internal/otelexport` |
| `app` | The Slint program: window, tray, updater | `main.go`, `app.go`, `frontend/`, `internal/tray`, `internal/updater` |

## Increments

Each one is a PR and ships green on its own tests.

1. **Workspace and Game.log parser.** Done. Every pattern and the multi-line money and party notifications are ported, with tests on real 5.0 lines. `cargo run -p gamelog --example logtest -- <folder>` prints the same summary as the Go `cmd/logtest`; on three 5.0 logs both find the same 12 event types with the same counts.
   - Fixed while porting: the Go tailer hands a line to the parser before its newline arrives, so a line written in two parts is parsed as two broken lines. The Rust tailer waits for the newline, and starts from the top when the game begins a new, shorter log.
   - Found, not yet changed: the `nickname="` marker is on several lines per login, so three 5.0 sessions give 45 `player_login` events. Go's dedup hides some of them.
   - Found, not yet matched: the 5.0 notifications `Joined hangar queue.` and `Invitation Declined`.
2. **Telemetry client.** Done.
   - Streaming with a bearer passphrase read from the channel's `attributes.xml`; the passphrase is never logged. XML escapes in it are undone, which the Go build also does.
   - Reports four states for the UI instead of connected or not: connected, waiting, passphrase refused (`UNAUTHENTICATED` or `PERMISSION_DENIED`) and rate limited (`RESOURCE_EXHAUSTED`).
   - Retries at 5 s, doubling to 60 s. Unlike the Go build, the wait goes back to 5 s after a connection that delivered frames, so a game restart is picked up quickly.
   - `TriggerGameAction` and `ListTriggerableActions`.
   - Discrete game events and aUEC balance changes become `Event`s.
   - `cargo run -p telemetry --example live -- <Game.log> [seconds]` tries it against the running game.
3. **Core.** Done. `cargo run -p gamelog --example check_data -- <copy of the data folder>` reads a real data folder the way the app will.
   - Sync preferences: the same `sync-preferences.json`. In the Go build these are the only thing that decides syncing; its `SyncWorthyTypes` list is never read, so the Rust build drops it. The defaults gain `telemetry_uec_balance_changed`, which plan 07 of the telemetry bridge meant to sync but which never reached the defaults. A preferences file a player has already saved is left as it is, so for them it stays off until they turn it on.
   - Dedup: the same 10-second window on type and data. Go's separate money coalescer is not ported: the parser already joins the two lines.
   - Store: the same schema, and times written as Go writes them, since the database compares times as text. An event with no time of its own is stored at the time it was read; Go stored `0001-01-01`, which no time query returns. Checked on a copy of a real database: every row reads.
   - Config: the same keys and defaults. The Go build reads `config.yaml` from whatever folder it was started in; this build keeps it in the data folder and reads the old one when the data folder has none. Secrets stay out of debug output.
   - Game.log detection: the same five strategies in the same order. The running game is found through the Windows API, because the `wmic` the Go build asks is not present on newer Windows 11. The launcher log's doubled backslashes are undone, and `reg` runs without flashing a console window.
4. **Sync and sign-in.** Done, in `crates/sync`.
   - Sign-in: the same loopback flow (random port on 127.0.0.1, 32-byte random state, 5-minute limit, on to `/companion/connected`) and the same `auth.json`, so a signed-in player stays signed in across the changeover. Requests other than the callback, such as a browser's favicon request, are answered 404 and don't end the sign-in.
   - Sync: the same 100-event batches to `/companion/events`, with the same payload, the same bearer or `X-API-Key` header, and the same rule that types the preferences turn off are marked sent without being sent. HTTPS uses Windows' own TLS (native-tls), so no second TLS library is built in.
   - Changes from Go: the first batch goes as soon as sync starts, not 10 seconds later; and a 401 stops the loop until the player signs in again, where Go kept sending, and being refused, every 10 seconds.
   - Not ported: the Go client's `Heartbeat`, which nothing calls.
   - `cargo run -p sync --example probe -- https://staging.scbridge.app/api` sends one event with a made-up token; staging refuses it with 401, which checks HTTPS and the route without writing anything.
5. **Local API.** Done, in `crates/localapi` (axum), with the telemetry snapshot in `crates/telemetry`.
   - The same routes, query rules, status codes and JSON keys as the Go build, including the Go-style keys of stored events (`ID`, `Type`, `DataJSON`) and of live events, the `{kind, source, payload}` envelope of `/v1/live`, and the nine hazardous actions behind a 10-second single-use token. The Go server tests are ported.
   - Nothing reads this API yet: SC-HUD has no code calling it.
   - Added: a request must address `127.0.0.1` or `localhost` in `Host`, and one carrying an `Origin` must come from a page on this PC or from SC Bridge's own site (`https://scbridge.app`, `https://staging.scbridge.app`), which SC-HUD shows inside the game. Before this, any website open in a browser could send an ordinary action, such as lights or landing gear, and a site using DNS rebinding could read everything. Native clients send no `Origin` and are unaffected. The Go build gets the same check in PR 14.
   - Changes: the snapshot's `updatedAt` is UTC and `null` before the first frame (Go wrote local time, and `0001-01-01` before it). Expired arm tokens are cleared; Go kept them.
6. **Everything together, without a window.** Done, in `crates/runtime`, which the app shell will start.
   - Joins the parts as the Go `App` does: Game.log and telemetry events go through dedup into the database, `events.log` (JSON lines, for WingmanAI) and `/v1/live`. Telemetry state is sampled every 5 seconds and kept for 24 hours. Events the preferences turn on sync to SC Bridge, and the local API serves it all.
   - Change from Go: the Go build re-reads the current session from Game.log every time it starts, so a restart stores and syncs that session's events again. This build saves how far it has read, and the file's first line, which holds the launch time, and carries on from there when it is the same file. The first run after the switch still re-reads the last session once, as Go does.
   - The game profile holding the 5.0 passphrase is found from Game.log once at start. Go looks again on each connection attempt, which matters only if the game moves between launches.
   - `companion-headless [--sync] [--data-dir <folder>] [--api-port <port>]` runs it; sync is off unless asked. On a copy of a real data folder with the game closed, the release build follows Game.log, serves the local API, refuses a foreign web page with 403 and uses 6.9 MB of private memory (19.5 MB working set), against 387 MB for the Go app. The binary is 8.4 MB.
7. **OTEL export.** Done, in `crates/otel`, with the same config keys (`otel_enabled`, `otel_endpoint`, `otel_headers`), off by default.
   - The same split as Go: every stored event is an OTLP log record (event name, `event.type`, `event.source`, `event.data.*`), and the live state is gauges with the Go names. The official OpenTelemetry SDK does the batching, retry and export threads; transport is OTLP over HTTP with protobuf, through the same `reqwest` and Windows TLS that sync uses.
   - Fixed: the Go build passes the endpoint to both its exporters as it is, so `http://host:4318` sends logs and metrics to `/`, where a collector answers 404 (read in the Go SDK source, `otlploghttp` `WithEndpointURL`; not tried against a collector). This build treats the endpoint as the collector's base URL, as `OTEL_EXPORTER_OTLP_ENDPOINT` does, and sends to `/v1/logs` and `/v1/metrics`. An endpoint already ending in one of those is taken back to its base.
   - Changes: events go out after dedup, as they are stored (Go exported the raw bus, duplicates included). Two more gauges, `sc_telemetry_actor_uec_balance` and `sc_telemetry_actor_crime_stat`. One export may take 5 seconds, not the SDK's 10, and logs and metrics flush together, so quitting with the collector down waits 5 seconds at most.
   - Tested against a fake collector: both paths, headers, the event names and every gauge arrive, and an unreachable collector never holds up the caller. The release binary grows from 8.4 to 9.5 MB; with export off nothing starts.
8. **5.0 additions.**
   - Check that `crime_stat` arrives on 5.0 LIVE, and add it to the sync allowlist if it does.
   - Record the first and last `uec_balance` of each session, so the next session can show money received while offline.
   - Offer to switch on `server.game.telemetry.debug.displayinfo`, which turns on the performance and network stats.
9. **App shell.** Tray, single instance, self-update, the About screen with `AboutSlint`. Screens follow Gavin's designs.
10. **Overlay** (phase 3), designed separately once the companion ships.

## Done when

- The Rust build, installed over the Go build, starts with the player's existing history, settings and sign-in.
- Every event type the Go build syncs, the Rust build syncs with the same payload.
- Every local API route the Go build serves, the Rust build serves with the same JSON.
- At idle the app uses under 30 MB private memory, measured the same way as the table above.
