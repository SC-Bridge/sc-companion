---
description: Translate discrete telemetry GameEvents onto the existing events.Bus
tags: [sc-companion, plan, telemetry]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: Telemetry Event Translator

Implements: [design.md § Telemetry: discrete events vs. continuous state](../design.md#telemetry-discrete-events-vs-continuous-state)

## Scope

**Covers:**
- A new file, `internal/telemetry/events.go`, translating `EventsFrame`/`GameEvent` entries (ACTOR_SPAWN, ACTOR_DEAD, ENTER_SEAT, LEAVE_SEAT, RESPAWN, DOWNED) into `events.Event{Source: "telemetry", ...}`.
- Wiring the telemetry client's frame callback to publish translated events onto the existing `events.Bus` (the same bus the Game.log tailer publishes to).
- Re-extracting and committing the `.proto` files (`types.proto`, `api.proto`) and regenerated Go stubs — they currently exist only in this session's scratchpad, per [findings.md](../findings.md), and would otherwise be lost.

**Does not cover:**
- Continuous telemetry state (Plan 2).
- Deciding which translated event types sync to SC Bridge (Plan 7).
- Anything in `internal/localapi` or `internal/otelexport` — they consume whatever this plan publishes, once they exist.

## Enables

Once this exists, every other plan that reads "discrete telemetry events" (7, 9, the local API's `/v1/events`) has a real producer to depend on, using the bus they already know how to subscribe to. Testable today with synthetic frames, independent of whether the game's telemetry service is actually live.

## Prerequisites

- The dormant `telemetry.Client` (`internal/telemetry/client.go`) — already exists, already calls `onFrame` for every received frame.
- `events.Bus` (`internal/events/bus.go`) — already exists.

## North Star

A `GameEvent` entry received from a telemetry frame becomes indistinguishable, from the bus's perspective, from a Game.log-derived event — same struct shape, same `Bus.Publish` call, same downstream handling in `app.go`.

## Done Criteria

### Translation
- The translator shall map every `GameEvent` enum value (ACTOR_SPAWN, ACTOR_DEAD, ENTER_SEAT, LEAVE_SEAT, RESPAWN, DOWNED) to a distinct `events.Event.Type` string, prefixed to avoid collision with existing log-derived types (e.g. `telemetry_actor_spawn`).
- The translator shall set `Source: "telemetry"` on every event it produces.
- The translator shall carry forward the frame's `game_time_unix_ms` (from `FrameHeader`) as the event's `Timestamp`, not the time it was processed locally.

### Wiring
- When a `TelemetryStreamResponse` arrives with a non-empty `events` field, the telemetry client's frame callback shall call the translator and publish each resulting event to `events.Bus`.
- Where a frame's `events` field is empty, the telemetry client shall publish nothing — a frame carrying only continuous state produces zero discrete events.

### Schema durability
- The `.proto` sources and generated Go stubs shall be committed to the repository (not left in a session-scratch location), so a future session isn't re-extracting them from scratch.

## Constraints

- **Design alignment**: continuous-state fields (`VehicleState`, `ActorState`, `GameFrame`, etc.) are explicitly out of scope here — they never become `events.Event`s, per the design's volume/semantics rationale.
- **No schema change**: `events.Event`'s shape doesn't change; `Source: "telemetry"` is already a valid value.

## References

- [design.md](../design.md) — architecture this implements
- `internal/telemetry/client.go`, `internal/telemetry/snapshot.go` — existing code this extends
- `internal/events/bus.go` — the bus being published to

## Error Policy

A malformed or unrecognized `GameEvent` value is logged and skipped — it never panics the frame-receive loop, consistent with the telemetry client's existing "never treat this as fatal" posture.
