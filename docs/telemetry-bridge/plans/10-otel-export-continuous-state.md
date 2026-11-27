---
description: Export continuous telemetry state as OTLP metrics
tags: [sc-companion, plan, otel, telemetry, metrics]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: OTEL Export — Continuous State

Implements: [design.md § OTEL export](../design.md#otel-export)

## Scope

**Covers:**
- Subscribing `internal/otelexport` to the continuous-state fan-out (Plan 2).
- Mapping numeric continuous-state fields (health, shields, fuel, speed, FPS, ping, etc. — the full set in [design.md](../design.md)) to OTLP gauge metrics.

**Does not cover:**
- Discrete events (Plan 9).
- Non-numeric continuous fields (e.g. door/annunciator enum states) — out of scope for this plan; metrics are for numeric time series. Revisit as a separate decision if these prove worth exporting as log records instead.

## Enables

A player with export enabled can graph their own flight/combat telemetry over time in their own backend (Grafana, etc.), independent of anything sc-companion's own UI shows.

## Prerequisites

- Plan 8 (OTEL exporter scaffolding).
- Plan 2 (continuous-state fan-out) — this plan has nothing to subscribe to without it.

## North Star

Every numeric field in `telemetry.Snapshot` has a corresponding OTLP gauge metric, updated every time a new frame arrives, with no gap between what the in-memory snapshot shows and what the metric reports.

## Done Criteria

### Mapping
- When `OTELEnabled` is true, every numeric field in the continuous-state fan-out's payload shall be recorded as an OTLP gauge metric on each frame.
- Metric names shall be stable and namespaced (e.g. `sc_telemetry_vehicle_shield_level`) so they don't collide with any other metric a player's backend might already have.

### Scope discipline
- Non-numeric continuous-state fields (enums, strings, nested structures without a natural numeric reduction) shall not be forced into a metric — this plan only covers genuinely numeric fields.

## Constraints

- **Design alignment**: metrics, not logs, for this data — see [design.md § OTEL export](../design.md#otel-export) for the rationale (numeric time series vs. discrete occurrences).

## References

- [design.md](../design.md) — architecture this implements
- Plan 2, Plan 8 — the fan-out and exporter this connects
- `internal/telemetry/snapshot.go` — the field set to map from

## Error Policy

Same as Plan 9 — relies entirely on the SDK's own batch/retry behavior from Plan 8.
