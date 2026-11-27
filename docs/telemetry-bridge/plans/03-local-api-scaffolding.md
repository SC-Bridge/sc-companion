---
description: Stand up the local HTTP+WebSocket server, reachable and callable, with no business logic yet
tags: [sc-companion, plan, local-api, scaffolding]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: Local API Scaffolding

Implements: [design.md § The local HTTP+WebSocket API](../design.md#the-local-httpwebsocket-api)

## Scope

**Covers:**
- A new package, `internal/localapi`, with an HTTP server bound to `127.0.0.1:<LocalAPIPort>`.
- New config fields: `LocalAPIEnabled` (default `true`), `LocalAPIPort` (default `7942`).
- Lifecycle wiring in `app.go`'s `startup()`, scoped to `svcCtx`, started and stopped the same way `startTelemetry`/`startSync` already are.
- All five routes existing and returning a typed (possibly empty) response: `GET /v1/snapshot`, `GET /v1/events`, `GET /v1/actions`, `POST /v1/actions/trigger`, `WS /v1/live`.

**Does not cover:**
- Real data on any route — that's Plans 4, 5, 6. This plan proves the server is reachable and every route is callable, nothing more.

## Enables

Plans 4, 5, and 6 each fill in exactly one group of routes against a server that already exists, already starts and stops cleanly, and already has a port to bind.

## Prerequisites

None beyond what already exists in `app.go`/`config.go`.

## North Star

A `curl` to any of the five routes, with sc-companion running and nothing else built yet, gets a real HTTP (or WebSocket upgrade) response — never connection-refused, never a 404.

## Done Criteria

### Server lifecycle
- The system shall start the local API server during `startup()` when `LocalAPIEnabled` is true, independent of whether `authInfo` exists.
- The system shall bind only to `127.0.0.1` — never `0.0.0.0` or any other interface, with no config option to change this.
- Where the configured port is already in use, the system shall log it and continue starting the rest of the app — this must never block or crash startup.
- The server shall stop cleanly when `svcCtx` is cancelled.

### Route scaffolding
- Each of the five routes shall exist and respond: the four HTTP routes return a valid (typed, possibly empty) JSON response; `/v1/live` accepts a WebSocket upgrade and holds the connection open.
- Where `LocalAPIEnabled` is false, no route shall be reachable — not disabled-with-an-error-response, but genuinely not listening.

## Constraints

- **Design alignment**: no authentication on any route — binding to loopback is the whole trust boundary, per [design.md § Cross-Cutting Concerns](../design.md#cross-cutting-concerns). Do not add a token, API key, or similar here or in any later plan without going back to the design first.
- **No business logic**: this plan is explicitly scaffolding. Resist wiring real data in "while you're in there" — that's what Plans 4–6 are for.

## References

- [design.md](../design.md) — architecture this implements
- `app.go` `startup()`, `startTelemetry` — the lifecycle pattern to mirror
- `internal/config/config.go` — where the new fields go

## Error Policy

Any route-handler error returns a proper HTTP error status with a JSON body describing it — never a bare 500 with no information, and never a panic that takes the server down.
