---
description: What great looks like for sc-companion as the single local integration point with Star Citizen
tags: [sc-companion, telemetry, sc-hud, north-star, declaration-chain]
audience: { human: 60, agent: 40 }
purpose: { north-star: 100 }
---

# SC Companion as the Local Game-Data Bridge: What Great Looks Like

> One companion app talks to the game. Everything else talks to the companion app.

A player installs sc-companion once. From that moment, every tool they run alongside Star Citizen — the in-game HUD overlay, a future SteamDeck companion, a script they write themselves, their own Grafana dashboard — gets a consistent, complete picture of what's happening in the game, without any of those tools ever needing to know how to talk to the game itself. SC Bridge, the website, sees only the narrow slice of that picture it actually needs to run fleets, missions, and economy features — never more. If the player wants their own long-term history of play, they point sc-companion at a collector they already run, and it starts flowing, with zero code written anywhere else. None of this waits on Star Citizen's own telemetry feature working — it's just as true today, built on what already works, as it will be once that feature lights up.

---

## Local completeness

- A local app running on the player's machine should be able to get the full game state sc-companion knows about, without implementing anything the game itself requires (log parsing, telemetry protocols, retry/reconnect logic).
- A local app should be able to get that state live, as it changes, and should be able to ask for what happened recently without having been running at the time.
- A player should be able to run as many local apps against sc-companion as they want without any of them needing special permission beyond running on their own machine.
- A local app's access to sc-companion's data should not depend on what kind of app it is — a native app and a browser-hosted overlay should be equally capable of consuming the full feed.

## A narrow, deliberate upstream surface

- A player should be able to trust that only a known, named set of events ever leaves their machine for SC Bridge — never "everything, filtered after the fact."
- Someone auditing what sc-companion sends upstream should be able to point at one place and see the complete list of what qualifies, for any kind of locally-captured data, not just today's log-derived events.

## Durable local history, independent of SC Bridge

- A player should be able to see their own play history build up locally even when SC Bridge is unreachable, in maintenance, or simply not something they've logged into.
- A player should be able to trust that losing their SC Bridge session never loses their local history.

## Opt-in long-term observability, on the player's own terms

- A player should be able to route everything sc-companion captures to an observability backend they choose and control, with no SC Bridge-hosted component in the path.
- A player who never asks for this should see zero behavior change and zero data leave their machine for this purpose.

## Resilience to the game's own feature state

- A player should get real value from sc-companion's local-bridge capability today, using only what the game already reliably provides, not just once a future game update arrives.
- When the game eventually provides richer live data, a local app already built against sc-companion should gain that richness automatically, without being rewritten.

---

## What Great Looks Like

| Declaration | Why It Matters |
|---|---|
| Any local app gets the full feed without touching the game | Every future tool (HUD, SteamDeck, player scripts) is built once, against one stable local source, forever |
| Only a named allowlist reaches SC Bridge | The player's trust in what leaves their machine doesn't rest on reading code — it's a visible, auditable list |
| Local history survives SC Bridge being down or unused | The companion app's value isn't hostage to the website's uptime or the player's login state |
| OTEL export is opt-in and off by default | Nobody pays an observability tax, in exposure or behavior, who didn't ask for it |
| None of this is blocked on CIG shipping a working telemetry build | The player benefits now; the value compounds later, it isn't deferred until later |

---

## Anti-Patterns

| Don't | Do Instead |
|---|---|
| "The local server implements a WebSocket protocol" | "A local app can get live updates without polling" |
| "Only sync-worthy event types are synced" (restates code) | "A player can audit exactly what leaves their machine" |
| "The telemetry client retries forever" | Omit — that's an implementation detail serving a declaration already stated |

---

*One companion app talks to the game. Everything else talks to the companion app.*
