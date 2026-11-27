---
description: How a local app (SC-HUD, a future SteamDeck app, a player's own script) gets live and recent game state from sc-companion
tags: [sc-companion, sc-hud, flow, local-api, websocket]
audience: { human: 50, agent: 50 }
purpose: { flow: 100 }
---

# Local App Reads Live Game Data — Flow

A local app wants to show or react to what's happening in the player's game, without implementing any part of talking to the game itself.

## Trigger

A local app (SC-HUD today; a future SteamDeck app, or a player's own script, later) starts up or wants to begin showing live data.

## Stages

### 1. Reachability check
**Actor**: Local app
**Action**: Checks whether sc-companion's local server is reachable on the player's own machine (loopback only — this never crosses the network).
**Output**: Either it's reachable, or it isn't.
**Failure**: sc-companion isn't installed or isn't running. The local app shows "not connected," not an error — this is an expected, common state (sc-companion is a separate app the player may not have open).

### 2. Snapshot fetch
**Actor**: Local app → sc-companion
**Action**: Requests the current known game state over HTTP — including, for an app that just opened mid-session, whatever recent history it needs to catch up (e.g. "what happened in the last few minutes") rather than starting blank.
**Output**: The latest state sc-companion knows, drawn from whichever source is freshest (Game.log-derived events today; telemetry frames too, once the game provides them).
**Failure**: The game itself isn't running, or the player hasn't launched it yet. The response reflects "no active session" plainly — it is not an error, and it is not stale data presented as current.

### 3. Live subscription
**Actor**: Local app → sc-companion
**Action**: Opens a persistent connection and receives updates as they happen, for as long as the local app stays connected.
**Output**: A continuous stream of state changes — the local app never has to poll.
**Failure**: sc-companion restarts (a player update, a crash, a manual restart) and the connection drops. The local app is expected to reconnect and re-fetch a snapshot (stage 2) to resync, rather than assume the stream picks up exactly where it left off.

### 4. Concurrent consumers
**Actor**: sc-companion
**Action**: Serves the same live feed to as many local apps as are connected at once — SC-HUD, a player's own tool, anything else — independently of each other.
**Output**: Every connected local app sees the same state; none of them affects what another sees.
**Failure**: None expected. This is a fan-out read of one feed, not a shared resource any consumer can contend over or corrupt.

### 5. Triggering a game action (optional)
**Actor**: Local app → sc-companion → game
**Action**: A local app asks sc-companion to fire a bound in-game action on the player's behalf (e.g. a HUD quick-action button), once the game's own telemetry service is connected and offers it.
**Output**: A clear status back — the action fired, or why it didn't.
**Failure**: The game's telemetry service isn't connected right now. sc-companion reports that plainly rather than silently doing nothing.

## Termination

A local app disconnects (closed by the player, or the app itself shutting down) at any time. sc-companion keeps running and keeps serving whatever other consumers remain connected — no consumer's presence or absence affects another's.

---

**Viability note**: SC-HUD's frontend is a browser-engine-hosted overlay (WebView2 rendering `scbridge.app`). Browser-engine clients cannot speak raw gRPC without a translating proxy, which rules out gRPC as the mechanism for stage 2/3 if SC-HUD (or any future browser-hosted local app) is to be a first-class consumer. HTTP for request/response, a WebSocket for the live push, is the mechanism this flow assumes.
