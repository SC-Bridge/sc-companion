---
description: How a captured event (from Game.log or, eventually, game telemetry) is decided eligible or not for sync to SC Bridge, and what happens to it either way
tags: [sc-companion, flow, sync, allowlist, sc-bridge]
audience: { human: 50, agent: 50 }
purpose: { flow: 100 }
---

# Narrowing What Reaches SC Bridge — Flow

This is today's Game.log sync flow, generalized to also cover telemetry-sourced captures once any exist, and made explicit as a process rather than something only readable from code.

## Trigger

Any event is captured locally — a parsed Game.log line today; a telemetry frame once the game's telemetry service is live.

## Stages

### 1. Local capture
**Actor**: Log tailer, or (once live) the telemetry client
**Action**: Produces an event tagged with where it came from, and persists it to the player's local SQLite store unconditionally.
**Output**: A durable local record — visible to local apps (see the companion flow, [local-app-reads-live-game-data](local-app-reads-live-game-data.md)) and to the player's own history — regardless of whether anything upstream ever sees it.
**Failure**: None at this stage — local persistence never depends on SC Bridge being reachable.

### 2. Eligibility check
**Actor**: sc-companion's sync allowlist
**Action**: Checks whether this event's type is one of the named types SC Bridge actually needs. Today that list is Game.log-derived (session, ship activity, mission lifecycle, location, economy). The same kind of explicit, named list applies to telemetry-sourced types — none become eligible just by existing; each is a deliberate addition.
**Output**: Eligible, or not.
**Failure**: None — this is a lookup, not an operation that can fail.

### 3. Upstream delivery
**Actor**: sc-companion → SC Bridge API
**Action**: Eligible events are batched and sent periodically.
**Output**: SC Bridge receives exactly the narrow slice it needs.
**Failure**: SC Bridge is unreachable — offline, in maintenance, or the player simply isn't logged in. Eligible events stay queued locally and are retried later; nothing is lost. Ineligible events are settled as local-only immediately and are never retried, because they were never meant to go anywhere.

### 4. Player can audit the boundary
**Actor**: Player
**Action**: Can point at the allowlist and know, with certainty, everything that's eligible to leave their machine — and, by implication, that everything else never does.
**Output**: Trust that doesn't depend on reading code.
**Failure**: None — this is a property of the allowlist being a single, named, inspectable list, not a behavior that can go wrong at runtime.

## Termination

Every captured event reaches one of two end states, and reaches it promptly: delivered to and acknowledged by SC Bridge, or settled as local-only. Nothing stays in limbo waiting on a decision that was never going to be made.
