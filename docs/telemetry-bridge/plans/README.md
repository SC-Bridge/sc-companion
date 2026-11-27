---
description: Index of buildable increments implementing the sc-companion local-bridge design
tags: [sc-companion, plan, telemetry, index]
audience: { human: 70, agent: 30 }
purpose: { plan: 80, gestalt: 20 }
---

# Plans: sc-companion as the Local Game-Data Bridge

Implements: [design.md](../design.md). Each plan is one PR-sized increment, deleted once its work lands — the design and the code are what persist.

| # | Plan | Depends on | Builds |
|---|---|---|---|
| 1 | [Telemetry event translator](01-telemetry-event-translator.md) | — | Discrete `GameEvent`s → `events.Event{Source:"telemetry"}` onto the existing bus |
| 2 | [Continuous-state fan-out + snapshot table](02-continuous-state-fanout-and-snapshot-table.md) | — | Pub/sub for continuous telemetry frames; bounded `telemetry_snapshots` table |
| 3 | [Local API scaffolding](03-local-api-scaffolding.md) | — | `internal/localapi` server, config, lifecycle; endpoints exist and are callable, no business logic |
| 4 | [Local API read endpoints](04-local-api-read-endpoints.md) | 2, 3 | `/v1/snapshot`, `/v1/events` return real data |
| 5 | [Local API live WebSocket](05-local-api-live-websocket.md) | 2, 3 | `/v1/live` push, with backpressure handling |
| 6 | [Local API actions passthrough](06-local-api-actions-passthrough.md) | 3 | `/v1/actions`, `/v1/actions/trigger` wired to the existing telemetry client, plus `/v1/actions/arm` confirmation gate on 9 hazardous actions |
| 7 | [Sync allowlist: telemetry types](07-sync-allowlist-telemetry-types.md) | 1 | Which telemetry-derived events (if any) reach SC Bridge — includes the full schema disposition table. Only `uec_balance` confirmed; `crime_stat` downgraded to unconfirmed-on-LIVE |
| 8 | [OTEL exporter scaffolding](08-otel-exporter-scaffolding.md) | — | `internal/otelexport`, config, SDK wiring, no-op when disabled |
| 9 | [OTEL export: discrete events](09-otel-export-discrete-events.md) | 1, 8 | Discrete events → OTLP log records |
| 10 | [OTEL export: continuous state](10-otel-export-continuous-state.md) | 2, 8 | Continuous telemetry fields → OTLP metrics |

## Not yet planned

**SC-HUD consuming the local API** — the first real local-app consumer, and the first cross-repo piece of this design. Deliberately left unplanned here: it's SC-HUD's own codebase, with its own `CLAUDE.md`/conventions not yet investigated at the depth this plan set required for sc-companion. Once plans 3–6 ship, write SC-HUD's own plan(s) against this same design document, starting from a findings pass over SC-HUD's current WebView2/`AllowedOrigins` configuration.

## Build order

1 and 2 are independent and can land in either order, or in parallel. 3 is independent of both. 4, 5, 6 each depend on 3 (and 2 for live state); none depend on each other. 7 depends on 1. 8 is independent; 9 depends on 1+8, 10 depends on 2+8.

## Shared error policy

Every new subsystem here (local API, telemetry fan-out, OTEL exporter) follows the pattern the existing `telemetry.Client` already established: absence or failure of an external dependency (port in use, no OTEL collector reachable, game not running) is logged and never blocks startup or breaks any other subsystem. Nothing here introduces a failure mode where one piece going down takes another down with it.
