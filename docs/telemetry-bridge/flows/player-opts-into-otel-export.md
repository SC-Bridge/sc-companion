---
description: How a player turns on long-term export of their captured game data to an observability backend they own
tags: [sc-companion, flow, otel, opt-in, observability]
audience: { human: 50, agent: 50 }
purpose: { flow: 100 }
---

# Player Opts Into OTEL Export — Flow

A player wants a durable, long-term history of their own play — beyond what sc-companion's local database retains — in an observability stack they already run or control.

## Trigger

The player decides they want this and goes looking for the setting. Before this flow begins, sc-companion sends nothing anywhere for this purpose, and nothing about local capture or local-app access depends on it.

## Stages

### 1. Opt-in
**Actor**: Player
**Action**: Enables export in settings and supplies a collector endpoint (and whatever auth that collector requires).
**Output**: Export is configured. Nothing is sent yet beyond this point; no behavior anywhere else in sc-companion changes.
**Failure**: None at this stage.

### 2. Export begins
**Actor**: sc-companion
**Action**: Starts forwarding captured events — both Game.log-derived and, once live, telemetry-derived — to the configured collector as they're captured. This runs independently of whatever is or isn't eligible for the separate SC Bridge allowlist (see [narrowing-what-reaches-sc-bridge](narrowing-what-reaches-sc-bridge.md)) — a player who opts in gets everything, because this is their own backend, under their own control.
**Output**: The player's own backend starts receiving a continuous feed.
**Failure**: None expected in the common case.

### 3. Collector unreachable or misconfigured
**Actor**: sc-companion
**Action**: Detects that sends are failing.
**Output**: Local capture and every local app's access to the live feed are completely unaffected — OTEL export is a side channel, never a dependency of anything else sc-companion does.
**Failure**: A wrong endpoint or expired credential causes every send to fail. This surfaces somewhere the player will actually see it (settings UI or local log), not silently forever.

### 4. Opt-out
**Actor**: Player
**Action**: Disables export.
**Output**: Sending stops immediately. No connection, queue, or buffered data is left behind waiting to flush later.
**Failure**: None — this is the same "nothing leaves the machine for this purpose" state the player started in.

## Termination

Export runs for exactly as long as the player has it enabled, and stops completely, with nothing left in flight, the moment they turn it off.

---

**Viability note**: "OTEL export" means the OpenTelemetry protocol (OTLP) — compatible with any standard OTEL collector (Grafana Cloud, a self-hosted collector, etc.), not a bespoke format. Which OTLP transport (gRPC vs HTTP) and exactly which signal types (logs, metrics, traces) are design decisions, not flow decisions.
