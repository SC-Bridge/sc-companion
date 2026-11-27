---
description: Give continuous telemetry state a fan-out point and bounded local history
tags: [sc-companion, plan, telemetry, storage]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: Continuous-State Fan-Out and Snapshot Table

Implements: [design.md § Local history for continuous state](../design.md#local-history-for-continuous-state)

## Scope

**Covers:**
- A small pub/sub for continuous telemetry frames (mirroring `events.Bus`'s shape), replacing the single hardcoded call in `App.onTelemetryFrame`.
- A new SQLite table, `telemetry_snapshots`, with a periodic writer (on a fixed interval) and a pruning routine that drops rows past a bounded retention window.
- Updating `telemetry.Snapshot`/`FromFrame` to carry the fuller field set the design calls for (shields faces, quantum travel, crime_stat, uec_balance, annunciators, etc.) rather than today's ~10-field subset.

**Does not cover:**
- Anything that reads from this fan-out or table — the local API (Plans 4, 5) and OTEL export (Plan 10) are separate increments.
- Discrete events (Plan 1).

## Enables

Plans 4, 5, and 10 all need somewhere to subscribe to continuous state and somewhere to query recent history from. This plan is their shared dependency.

## Prerequisites

- `store.go`'s existing SQLite connection/migration pattern (`internal/store/store.go`) — the new table follows the same migration approach.
- `telemetry.Client`'s existing `onFrame` callback (`internal/telemetry/client.go`).

## North Star

A new consumer of continuous telemetry state needs to write exactly one `Subscribe` call, the same shape as subscribing to `events.Bus` today — and a local app asking "what was the state a few minutes ago" gets an answer without the app (or sc-companion) ever having retained every single frame.

## Done Criteria

### Fan-out
- The telemetry client shall publish every received frame to a `Subscribe`-able fan-out, in addition to (not instead of) updating the existing in-memory `Snapshot`.
- The fan-out shall deliver to every current subscriber; a slow subscriber shall not block frame delivery to others or to the in-memory snapshot update.

### Snapshot table
- The system shall write one row to `telemetry_snapshots` per fixed interval (not per frame) while telemetry is connected.
- The system shall prune rows older than a fixed retention window on a periodic basis.
- Where telemetry has never connected, the table shall simply stay empty — no error, no placeholder rows.

### Snapshot richness
- `telemetry.Snapshot` shall include, at minimum, every field named in [design.md](../design.md)'s continuous-state discussion: vehicle shields (level + per-face), quantum travel (state, spool/calibration ratio, destination, ETA, remaining distance), annunciators, doors, master mode, actor vitals, actor crime_stat and uec_balance, and game debug info (shard_id/name, network, performance).

## Constraints

- **No schema change to `events`**: this is a new, separate table — it must never be confused with or merged into the existing `events` table, per the design's explicit split.
- **Bounded, not unbounded**: the retention window and write interval are implementation choices the builder makes, but "unbounded growth" is not an acceptable outcome of either.

## References

- [design.md](../design.md) — architecture this implements
- `internal/store/store.go` — existing migration pattern to follow
- `internal/telemetry/client.go`, `snapshot.go` — existing code this extends

## Error Policy

A failed periodic write or prune is logged and retried on the next interval; it never stops frame delivery to live subscribers or to the in-memory snapshot.
