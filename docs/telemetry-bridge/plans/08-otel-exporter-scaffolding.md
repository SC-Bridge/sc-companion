---
description: Stand up the OTEL exporter package, off by default, no-op when disabled
tags: [sc-companion, plan, otel, scaffolding]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: OTEL Exporter Scaffolding

Implements: [design.md § OTEL export](../design.md#otel-export)

## Scope

**Covers:**
- A new package, `internal/otelexport`.
- New config fields: `OTELEnabled` (default `false`), `OTELEndpoint` (default empty), `OTELHeaders` (default empty map).
- Standard OTEL SDK setup (resource, exporter, batch processor) wired to start only when `OTELEnabled` is true and `OTELEndpoint` is non-empty.
- Lifecycle wiring in `app.go`, scoped to `svcCtx`, with `Shutdown()` called on app shutdown and whenever the player disables export at runtime.

**Does not cover:**
- Actually exporting anything — Plans 9 and 10 subscribe this scaffolding to real data.

## Enables

Plans 9 and 10 each add one data mapping against an exporter that already starts, stops, and does nothing when disabled.

## Prerequisites

None beyond config/lifecycle patterns already in `app.go`/`config.go`.

## North Star

A player who never touches the OTEL setting sees zero behavior change and zero outbound connections for this purpose — not "connects but sends nothing," but never attempts a connection at all.

## Done Criteria

### Lifecycle
- Where `OTELEnabled` is false, the system shall not initialize any OTLP exporter, client, or connection.
- When `OTELEnabled` is true and `OTELEndpoint` is set, the system shall initialize a standard OTLP exporter (Go OpenTelemetry SDK) pointed at that endpoint, with `OTELHeaders` applied to every request.
- When the player disables export at runtime, the system shall call the SDK's `Shutdown()`, flushing anything in flight and leaving no residual connection or queued data.
- When the app shuts down with export enabled, the system shall call `Shutdown()` before exiting.

### Dependency hygiene
- The OTLP exporter dependency added shall be pure Go (no CGO) — verify this explicitly for whichever of the SDK's HTTP or gRPC exporters is chosen.

## Constraints

- **Design alignment**: `OTELEnabled` defaults to `false` — this is a product requirement (every player gets the capability; defaults to off), not a suggestion to be revisited per-build.
- **No bespoke retry/queue logic**: rely on the SDK's own batch processor and retry behavior; don't hand-roll either.

## References

- [design.md](../design.md) — architecture this implements
- [OpenTelemetry Go SDK](https://github.com/open-telemetry/opentelemetry-go) — exporter packages under `exporters/otlp/`
- `app.go`, `internal/config/config.go` — lifecycle/config patterns to mirror

## Error Policy

An exporter that fails to initialize (bad endpoint URL, etc.) logs the error and leaves export effectively disabled for that session — it never blocks app startup.
