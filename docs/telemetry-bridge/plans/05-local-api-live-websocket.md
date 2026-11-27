---
description: Wire /v1/live to push discrete events and continuous state as they happen
tags: [sc-companion, plan, local-api, websocket]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: Local API Live WebSocket

Implements: [design.md § The local HTTP+WebSocket API](../design.md#the-local-httpwebsocket-api), [design.md § Cross-Cutting Concerns](../design.md#cross-cutting-concerns) (backpressure)

## Scope

**Covers:**
- `WS /v1/live` pushing both message kinds defined in the design's envelope (`{kind: "event" | "state", source, payload}`), sourced from `events.Bus` and the continuous-state fan-out (Plan 2).
- Per-connection bounded send buffer and disconnect-on-slow-consumer behavior.
- Supporting any number of concurrent connections independently.

**Does not cover:**
- Any HTTP route (Plans 4, 6).

## Enables

A local app gets state changes and events pushed to it the moment they happen, without polling — the core promise of [flows/local-app-reads-live-game-data.md](../flows/local-app-reads-live-game-data.md), stage 3.

## Prerequisites

- Plan 1 (discrete events on the bus) and Plan 2 (continuous-state fan-out) — this plan subscribes to both.
- Plan 3 (scaffolding) for the route to exist.

## North Star

Two local apps connected to `/v1/live` at once see the same events and state changes, on their own independent connections, and one of them being slow to read never affects the other or the server.

## Done Criteria

### Message delivery
- When a discrete event is published to `events.Bus`, every connected `/v1/live` client shall receive a `{kind: "event", ...}` message.
- When continuous state changes (fan-out from Plan 2), every connected `/v1/live` client shall receive a `{kind: "state", ...}` message.
- The system shall support multiple concurrent `/v1/live` connections, each receiving the full feed independently.

### Backpressure
- Each connection shall have a bounded outgoing buffer.
- When a connection's buffer is full because the consumer isn't reading fast enough, the system shall disconnect that connection rather than block delivery to any other connection or to the producers (log tailer, telemetry client).

### Reconnection
- When a `/v1/live` connection closes (client disconnect, server restart), the system shall accept a new connection on the same route with no special handshake — resync is the client's job (fetch a fresh snapshot via `/v1/snapshot`), not the server's.

## Constraints

- **Design alignment**: no message ordering guarantee across kinds is promised beyond "delivered in the order produced" — don't invent a stronger contract than the design specifies.
- **No auth**: same as every other local API route.

## References

- [design.md](../design.md) — architecture this implements, including the envelope shape
- Plan 1, Plan 2 — the two producers this subscribes to
- Plan 3 — the server this wires into

## Error Policy

A malformed outgoing payload (should not happen, but if a producer sends something unmarshalable) is logged and dropped for that one message — it never closes the connection or crashes the server.
