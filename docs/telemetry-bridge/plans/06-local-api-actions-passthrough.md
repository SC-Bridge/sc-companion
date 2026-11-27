---
description: Wire /v1/actions and /v1/actions/trigger to the existing telemetry client, with a confirmation gate on hazardous actions
tags: [sc-companion, plan, local-api, safety]
audience: { human: 40, agent: 60 }
purpose: { plan: 100 }
---

# Plan: Local API Actions Passthrough

Implements: [design.md § The local HTTP+WebSocket API](../design.md#the-local-httpwebsocket-api), [design.md § Hazardous action confirmation](../design.md#hazardous-action-confirmation)

## Scope

**Covers:**
- `GET /v1/actions` — passthrough to `telemetry.Client.ListActions`.
- `POST /v1/actions/trigger` — passthrough to `telemetry.Client.TriggerAction`, for ordinary actions.
- `POST /v1/actions/arm` — mints a short-lived, single-use confirmation token for one of the nine named hazardous actions.
- The hazardous-action gate on `/v1/actions/trigger`: for `v_self_destruct`, `v_eject`, `v_emergency_exit`, `v_power_set_off`, `v_power_toggle`, `v_open_all_doors`, `v_toggle_all_doors`, `v_unlock_all_doors`, `v_unlock_all_ports` specifically, a valid token from a prior `/v1/actions/arm` call is required.
- New config field: `LocalAPIHazardousActionsEnabled` (default `false`).

**Does not cover:**
- Anything else — the two passthrough routes are thin wrappers around methods that already exist (`App.TriggerGameAction`, `App.ListTriggerableActions`, already bound for the Wails frontend). Only the confirmation-token mechanics are genuinely new.

## Enables

A local app (a future HUD quick-action button) can trigger an in-game action without being a Wails frontend itself — and, for the handful of actions whose accidental firing would actually hurt (self-destruct, eject, mass door/port unlock), can't do so without a deliberate two-step gesture.

## Prerequisites

- Plan 3 (local API scaffolding) for the routes to exist.
- The existing `telemetry.Client.TriggerAction`/`ListActions` — already built, already used by the Wails-bound methods in `app.go`.

## North Star

A local app's "trigger this action" button behaves identically whether it's SC-HUD calling the local API or the Wails frontend calling its bound method directly — same underlying call, same result — for every action except the nine hazardous ones, where the local API additionally refuses to fire without a fresh confirmation.

## Done Criteria

### `/v1/actions`
- The route shall return the same data as `App.ListTriggerableActions()`.
- Where the telemetry client isn't connected, the route shall return a clear "not connected" response, not a 500.

### `/v1/actions/arm`
- The route shall accept `{action_name}`.
- Where `action_name` is not one of the nine hazardous actions, the route shall reject the request — arming is only meaningful for hazardous actions.
- Where `LocalAPIHazardousActionsEnabled` is `false`, the route shall refuse every request — hazardous actions stay unreachable through the local API regardless of any token.
- The route shall return a short-lived, single-use `confirm_token` scoped to that specific `action_name`.
- A token shall expire after a short, fixed window (on the order of seconds) and shall be rejected by `/v1/actions/trigger` once expired, once used, or if it was minted for a different `action_name`.

### `/v1/actions/trigger`
- The route shall accept `{action_name, hold_ms}` and call `telemetry.Client.TriggerAction` with those values.
- Where `action_name` is one of the nine hazardous actions, the route shall additionally require a valid, matching, unexpired, unused `confirm_token` (also accepted as a request field) — without one, the route shall refuse the call before it ever reaches `telemetry.Client`, with a response that clearly says confirmation is required, not a generic error.
- Where `action_name` is not hazardous, the route shall behave exactly as it would with no gate at all.
- The route shall return the resulting status (OK/UNKNOWN_ACTION/MAP_INACTIVE/RATE_LIMITED/FAILED/HOLD_NOT_ALLOWED/FILTERED) as-is for every action that does reach the game — this plan does not reinterpret or filter the game's own response.
- Where the telemetry client isn't connected, the route shall return a clear "not connected" response, not a 500.

## Constraints

- **Design alignment**: the confirmation gate is a deliberateness check, not an authorization system — it does not change who can call the local API (anyone on loopback, same as every other route), only how intentional a hazardous call has to look. Don't grow it into a broader auth mechanism.
- **Fixed, named list**: the nine hazardous actions are the list in [design.md](../design.md#hazardous-action-confirmation), not a config option — don't make the list itself configurable without going back to the design first.
- **No new behavior for non-hazardous actions**: every action outside the nine-item list is pure passthrough, unchanged from the original scope of this plan.

## References

- [design.md](../design.md) — architecture this implements, including the hazardous-actions list and why
- `app.go` `TriggerGameAction`/`ListTriggerableActions` — the existing methods this wraps
- Plan 3 — the server this wires into
- [findings.md § What community telemetry projects reveal](../findings.md#what-community-telemetry-projects-reveal-schema-drifts-by-buildchannel) — notes that `TriggerGameAction` may not function on LIVE at all today; this gate still applies in full once/if PTU action-triggering is usable again

## Error Policy

Same as the underlying `telemetry.Client` methods for connectivity: a disconnected service is a clear, typed "not connected" response, never a generic error. A missing/invalid/expired confirmation token on a hazardous action is its own distinct, clearly-labeled error — never conflated with "not connected" or a generic 400.
