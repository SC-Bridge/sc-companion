---
description: Decide which telemetry-derived data, if any, reaches SC Bridge - full schema disposition table
tags: [sc-companion, plan, sync, allowlist, telemetry, sc-bridge]
audience: { human: 60, agent: 40 }
purpose: { plan: 90, reference: 10 }
---

# Plan: Sync Allowlist — Telemetry Types

Implements: [design.md § Upstream sync: no new mechanism needed](../design.md#upstream-sync-no-new-mechanism-needed), [flows/narrowing-what-reaches-sc-bridge.md](../flows/narrowing-what-reaches-sc-bridge.md)

## Scope

**Covers:**
- Adding `uec_balance` (from `ActorState`) to `events.SyncWorthyTypes`, once Plan 1's translator produces discrete events for state *changes* in that field.
- The complete disposition decision, below, for every other piece of data the telemetry schema exposes — recorded here so the decision is visible and auditable, not just implicit in which map entries exist.

**Does not cover:**
- `crime_stat`. **Downgraded from an earlier "Yes" after a community-proto cross-check** (see [findings.md § What community telemetry projects reveal](../findings.md#what-community-telemetry-projects-reveal-schema-drifts-by-buildchannel)): a proto extracted directly from this exact LIVE build shows `ActorState` has no `crime_stat` field at all — it was added in a later 5.0 PTU schema generation. This session's live-test reading of `crime_stat=0` is very likely an absent-field default, not real data. **Re-extracting the proto from LIVE specifically and confirming `crime_stat` actually arrives on the wire is a prerequisite for ever adding it to the allowlist** — not something to do speculatively. Tracked as a future candidate, same as the other "future candidate" rows in the table below, not as part of this plan's done criteria.
- The translator itself (Plan 1) — this plan assumes it exists and extends its output with one new sync-eligible type.
- Re-deciding anything already marked "no" below without a deliberate, separate decision later — see Constraints.

## Enables

SC Bridge's economy features get a structured, authoritative source for in-game currency, once telemetry is live — supplementing (not replacing) today's log-derived `money_sent`/`fined`/`transaction_complete`.

## Prerequisites

- Plan 1 (telemetry event translator) must exist and must be able to produce a discrete "value changed" event for `uec_balance` specifically — this is a continuous field, not a natively discrete occurrence, so this plan also requires a small addition to Plan 1's translator: emit a discrete event when this field changes value, not on every frame.
- **Schema verification**: before this plan's done criteria are met, confirm (e.g. by re-extracting LIVE's own proto, per [magmahindenburg/StarCitizenTelemetry](https://github.com/magmahindenburg/StarCitizenTelemetry)'s method) that `uec_balance` is genuinely present on whatever build this ships against — it was confirmed present on `4.10.201.48085` by two independent community extractions, but re-verify if the target build has moved on.

## North Star

Everything this codebase ever sends to SC Bridge is visible in one place — `events.SyncWorthyTypes` — whether it came from Game.log or from telemetry. The table below is the complete, current answer to "what does the game's telemetry service offer, and which of it goes to SC Bridge."

## The Full Disposition Table

Every message/field group the extracted `GameTelemetryService` schema exposes (`types.proto`, `api.proto`; see [findings.md](../findings.md)), and whether it syncs to SC Bridge:

| Message / Field | Kind | Description | Syncs to SC Bridge? | Rationale |
|---|---|---|---|---|
| `VehicleState.{name,class_name,manufacturer,type}` | continuous state | Current ship identity | **No** | Duplicates existing log-derived `ship_boarded`/`ship_exited`; future candidate as a more reliable source |
| `VehicleState.lights_enabled` | continuous state | Ship lights on/off | No | Cosmetic HUD state only |
| `VehicleState.doors` (`VehicleDoorState`) | continuous state | Per-door open/closed/locked | No | Cosmetic HUD state only |
| `VehicleState.annunciators` (`VehicleAnnunciator`) | continuous state | PWR/WPN/THR/SHLD/COOL/QDRV/RADR/PROX/HIT/MISL warning lights | No | HUD warning-light state, no SC Bridge product use |
| `VehicleState.flight` (`VehicleFlight`) | continuous state | Speed, hydrogen fuel, quantum fuel | No | Live flight HUD data, not fleet/economy relevant |
| `VehicleState.power` (`VehiclePowerState`) | continuous state | Live power distribution + thruster boost | No | Live HUD data only |
| `VehicleState.shields` (`VehicleShields`) | continuous state | Shield level + per-face state | No | Live combat HUD data only |
| `VehicleState.health` | continuous state | Live hull health | No | Live combat HUD data only |
| `VehicleState.master_mode` | continuous state | SCM/NAV/etc. mode | No | Live HUD data only |
| `VehicleState.quantum_travel` (`VehicleQuantumTravel`) | continuous state | QT state, spool/calibration ratio, destination, ETA, remaining distance | No | Live HUD data; destination overlaps `location_change` but not reliable enough yet — **future candidate** |
| `WeaponsFrame.*` | continuous state | Live weapon + countermeasure state | No | Combat HUD data only |
| `ForceFeedbackFrame.*` | continuous state | Hardware force-feedback axis data | No | Hardware feedback only; arguably not even worth local-API exposure |
| `GameEvent.ACTOR_SPAWN` | discrete event | Actor spawned | No | No product use; dashboard-only today for the log equivalent |
| `GameEvent.ACTOR_DEAD` / `DOWNED` | discrete event | Actor died or was downed | No | Matches precedent: Game.log's `actor_death` is dashboard-categorized but **not** in `SyncWorthyTypes` today |
| `GameEvent.ENTER_SEAT` / `LEAVE_SEAT` | discrete event | Actor entered/left a seat | No | Dashboard-only, no product use |
| `GameEvent.RESPAWN` | discrete event | Actor respawned | No | Dashboard-only, no product use |
| `ActorLocation` / `LocationName` | continuous state | Live player location | No | Duplicates existing log-derived `location_change`/`jurisdiction_entered`; **future candidate** if telemetry proves more reliable than log parsing |
| `ActorVitals.*` | continuous state | Health/oxygen/hunger/thirst/body temp/heart rate/gravity/pressure/intoxication | No | Local-only **by design** — biometric-flavored personal data, no product use |
| `ActorEnvironment.*` | continuous state | Live environmental context | No | Local-only, no product use |
| `ContractObjective`/`ContractDetails`/`ActorContract.tracked_contract` | continuous state | Live mission/contract tracking | No | Overlaps existing log-derived `contract_accepted`/`completed`/`failed`/`mission_ended`; **future candidate** as a higher-fidelity replacement |
| `ActorState.{locomotion,crew_role,seat_name,operator_mode,player_name}` | continuous state | Live player activity state | No | Local-only HUD/dashboard data |
| `ActorState.uec_balance` | continuous state | Live in-game currency balance | **Yes** — confirmed present on LIVE `4.10.201.48085` by two independent community proto extractions | Matches SC Bridge's existing economy category (`money_sent`/`fined`/`transaction_complete`) — authoritative structured balance is high product value |
| `ActorState.crime_stat` | continuous state | Live CrimeStat level | **Unconfirmed on LIVE — downgraded from an earlier "Yes"** | SC Bridge already tracks `fined`, and `crime_stat` would be the authoritative live value behind it *if present* — but a proto extracted directly from this LIVE build has no `crime_stat` field; it's a later-schema (5.0 PTU) addition. This session's `crime_stat=0` reading was almost certainly an absent-field default. Re-verify against a LIVE-extracted proto before adding to the allowlist |
| `TurretFrame.light_amplification` | continuous state | Turret light-amp state | No | Minimal/unfinished schema; no product use |
| `FrameHeader.{sequence,game_time_unix_ms}` | metadata | Frame sequencing | N/A | Used for local sequencing only, never a sync candidate |
| `GameDebugInfo.{fps,frame_times,gpu_ms,vram,network.ping_ms}` | continuous state | Live client performance diagnostics | No | Local perf-HUD data only |
| `GameDebugInfo.{shard_id,shard_name}` | continuous state | Current server shard | No | **Future candidate** for support/diagnostics correlation; no existing product surface |
| `GameDebugInfo.universe_time` | continuous state | In-game universe clock | No | Local-only, no product use |
| `GameFrame.{state,menu_open,game_mode}` | continuous state | Live game/menu state | No | Local-only session state |
| `TriggerGameAction` / `ListTriggerableActions` | command | Action-trigger RPCs | N/A | Commands, not telemetry data — never captured or synced |

Machine-readable copy: [reference/grpc-telemetry-field-disposition.csv](../reference/grpc-telemetry-field-disposition.csv).

## Done Criteria

### Schema verification (gates everything below)
- Before adding anything to `SyncWorthyTypes`, the implementer shall confirm `ActorState.uec_balance` is present in a proto extracted from the exact build/channel being shipped against — not assumed from a different build's extraction.

### Allowlist
- The system shall add `telemetry_uec_balance_changed` (or an equivalently named discrete event type) to `events.SyncWorthyTypes`.
- Where `ActorState.uec_balance` changes value between consecutive frames, the translator shall emit exactly one discrete event for that change — not one event per frame.
- `crime_stat` shall NOT be added to `SyncWorthyTypes` by this plan — it is unconfirmed on LIVE (see Scope). Adding it later requires its own schema-verification pass first, not just a map entry.
- No other telemetry-derived type shall be added to `SyncWorthyTypes` by this plan.

### Visibility
- `events.EventCategories()` shall include the new type under an appropriate category (e.g. "Economy"), consistent with how every other sync-worthy type is surfaced to the dashboard.

## Constraints

- **Decisions marked "No" above stand** until revisited as a deliberate, separate decision — this plan does not leave anything ambiguous for a future implementer to decide differently on a whim.
- **Future candidates are not a backlog**: items marked "future candidate" are not scheduled work; they're flagged so the next person who reaches for one of these fields knows the question was already considered once.

## References

- [design.md](../design.md), [flows/narrowing-what-reaches-sc-bridge.md](../flows/narrowing-what-reaches-sc-bridge.md)
- Plan 1 — the translator this extends
- `internal/events/bus.go` — `SyncWorthyTypes`, `EventCategories()`

## Error Policy

Not applicable beyond Plan 1's existing policy — this plan only adds map entries and a change-detection check, no new failure surface.
