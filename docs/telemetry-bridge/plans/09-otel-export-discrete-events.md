---
description: Export every discrete event (log- and telemetry-sourced) as OTLP log records
tags: [sc-companion, plan, otel, events]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: OTEL Export — Discrete Events

Implements: [design.md § OTEL export](../design.md#otel-export)

## Scope

**Covers:**
- Subscribing `internal/otelexport` to `events.Bus`.
- Mapping every `events.Event` (any `Source`, not filtered by `SyncWorthyTypes`) to an OTLP log record, with `Type` and `Data` as structured attributes.

**Does not cover:**
- Continuous state (Plan 10).
- Any filtering by the SC Bridge sync allowlist — per the design, OTEL export is independent of it.

## Enables

A player with export enabled gets every discrete thing that's ever happened in their game session, in their own backend, searchable as structured logs.

## Prerequisites

- Plan 8 (OTEL exporter scaffolding).
- Plan 1 (telemetry event translator) for telemetry-sourced events to exist at all — Game.log-sourced events work with this plan alone, even before Plan 1 ships.

## North Star

Every row ever written to the local `events` table, from either source, has a corresponding OTLP log record in the player's own backend, the moment it's captured — not batched once an hour, not missing any type because it wasn't on an allowlist.

## Done Criteria

### Mapping
- When `OTELEnabled` is true, every event published to `events.Bus` shall produce one OTLP log record.
- The log record shall carry the event's `Type` and `Source` as attributes, and its `Data` map flattened into attributes.
- The log record's timestamp shall be the event's own `Timestamp`, not the export time.

### Independence from sync
- An event that is **not** in `events.SyncWorthyTypes` (and therefore never reaches SC Bridge) shall still be exported, when OTEL is enabled — the two mechanisms share a producer but no filtering logic.

## Constraints

- **Design alignment**: no allowlist filtering here, by design — see [design.md § Trade-offs](../design.md#trade-offs).

## References

- [design.md](../design.md) — architecture this implements
- Plan 8 — the exporter this subscribes
- `internal/events/bus.go` — the subscription point

## Error Policy

A send failure for one log record is handled entirely by the SDK's batch processor retry (Plan 8) — this plan adds no additional error handling of its own.
