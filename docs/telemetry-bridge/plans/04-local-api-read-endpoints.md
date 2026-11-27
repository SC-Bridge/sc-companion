---
description: Wire /v1/snapshot and /v1/events to real local data
tags: [sc-companion, plan, local-api]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: Local API Read Endpoints

Implements: [design.md § The local HTTP+WebSocket API](../design.md#the-local-httpwebsocket-api)

## Scope

**Covers:**
- `GET /v1/snapshot` — returns the current in-memory telemetry `Snapshot`.
- `GET /v1/events` — returns discrete events from the `events` table, filterable by type and time range, for "what happened recently."

**Does not cover:**
- `/v1/live` (Plan 5), `/v1/actions*` (Plan 6).

Grouped together because both are read-only passthroughs over data that already exists (the in-memory snapshot, the `events` table) with no shared complexity beyond basic query-parameter parsing — splitting them further would produce two near-trivial diffs rather than one coherent one.

## Enables

The first local app (eventually SC-HUD) can show "what's happening right now" and "what happened recently" without a live connection.

## Prerequisites

- Plan 2 (continuous-state fan-out) for a richer in-memory `Snapshot`.
- Plan 3 (local API scaffolding) for the routes to exist.

## North Star

A local app that just started, with no prior connection to sc-companion, can reconstruct "what's the player's current situation, and what led up to it" from these two endpoints alone.

## Done Criteria

### `/v1/snapshot`
- The route shall return the current `telemetry.Snapshot` as JSON.
- Where telemetry has never connected, the route shall return a snapshot with `connected: false` and zero-valued fields — not an error.

### `/v1/events`
- The route shall return events from the `events` table, newest first.
- Where a `types` query parameter is given, the route shall filter to only those event types.
- Where a `since` query parameter is given, the route shall return only events after that timestamp.
- Where neither is given, the route shall return a bounded default window (e.g. the most recent N events or the last few minutes) rather than the entire table.

## Constraints

- **Read-only**: neither route mutates anything — they're pure queries against state that other plans already produce.
- **Design alignment**: these endpoints reflect everything in the `events` table and the in-memory snapshot, including anything not eligible for SC Bridge sync — the sync allowlist (Plan 7) has no bearing on what a local app can see locally.

## References

- [design.md](../design.md) — architecture this implements
- `internal/store/store.go` — existing query patterns (`UnsyncedEvents` et al.) to extend from
- Plan 3 — the server this wires into

## Error Policy

An invalid query parameter (unparseable timestamp, unknown type) returns a 400 with a clear message — it never silently falls back to "return everything."
