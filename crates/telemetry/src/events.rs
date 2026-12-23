//! Turning telemetry frames into discrete events. Continuous state (shields,
//! fuel, speed) stays in the frame; only things that happen once become
//! events, so they can be stored and synced alongside `Game.log` events.

use crate::pb::{game_event::GameEventType, TelemetryStreamResponse};
use chrono::{DateTime, TimeZone, Utc};
use companion_core::{Event, Source};

/// Event types for the game's own discrete events. Prefixed `telemetry_` so
/// they never collide with a `Game.log` type.
fn game_event_kind(t: GameEventType) -> Option<&'static str> {
    Some(match t {
        GameEventType::ActorSpawn => "telemetry_actor_spawn",
        GameEventType::ActorDead => "telemetry_actor_dead",
        GameEventType::ActorEnterSeat => "telemetry_actor_enter_seat",
        GameEventType::ActorLeaveSeat => "telemetry_actor_leave_seat",
        GameEventType::ActorRespawn => "telemetry_actor_respawn",
        GameEventType::ActorDowned => "telemetry_actor_downed",
        GameEventType::Unspecified => return None,
    })
}

/// The discrete game events carried in one frame. Unknown and unspecified
/// event types are skipped.
pub fn translate_events(frame: &TelemetryStreamResponse) -> Vec<Event> {
    let Some(events) = &frame.events else { return Vec::new() };
    let timestamp = frame_timestamp(frame);
    events
        .events
        .iter()
        .filter_map(|e| GameEventType::try_from(e.r#type).ok().and_then(game_event_kind))
        .map(|kind| Event::new(kind, Source::Telemetry, Some(timestamp)))
        .collect()
}

/// Turns the player's aUEC balance, which every frame carries, into one
/// event each time it changes.
#[derive(Debug, Default)]
pub struct UecBalanceTracker {
    last: Option<i64>,
}

impl UecBalanceTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// The balance last seen, if any frame has carried one.
    pub fn balance(&self) -> Option<i64> {
        self.last
    }

    /// A `telemetry_uec_balance_changed` event when this frame's balance
    /// differs from the last. The first balance ever seen gives none: there
    /// is nothing to compare it with.
    pub fn observe(&mut self, frame: &TelemetryStreamResponse) -> Option<Event> {
        let balance = frame.actor.as_ref()?.state.as_ref()?.uec_balance;
        let previous = self.last.replace(balance)?;
        if previous == balance {
            return None;
        }
        Some(
            Event::new("telemetry_uec_balance_changed", Source::Telemetry, Some(frame_timestamp(frame)))
                .with("previous_balance", previous.to_string())
                .with("new_balance", balance.to_string()),
        )
    }
}

/// The frame's game time, or now when the frame has no header.
fn frame_timestamp(frame: &TelemetryStreamResponse) -> DateTime<Utc> {
    frame
        .header
        .as_ref()
        .filter(|h| h.game_time_unix_ms != 0)
        .and_then(|h| Utc.timestamp_millis_opt(h.game_time_unix_ms).single())
        .unwrap_or_else(Utc::now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::{ActorFrame, ActorState, EventsFrame, FrameHeader, GameEvent};

    fn with_balance(balance: i64) -> TelemetryStreamResponse {
        TelemetryStreamResponse {
            actor: Some(ActorFrame {
                state: Some(ActorState { uec_balance: balance, ..Default::default() }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn translates_known_events_and_skips_unspecified() {
        let frame = TelemetryStreamResponse {
            header: Some(FrameHeader { game_time_unix_ms: 1_700_000_000_000, ..Default::default() }),
            events: Some(EventsFrame {
                events: vec![
                    GameEvent { r#type: GameEventType::ActorEnterSeat as i32 },
                    GameEvent { r#type: GameEventType::ActorDowned as i32 },
                    GameEvent { r#type: GameEventType::Unspecified as i32 },
                    GameEvent { r#type: 99 },
                ],
            }),
            ..Default::default()
        };
        let got = translate_events(&frame);
        let kinds: Vec<_> = got.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["telemetry_actor_enter_seat", "telemetry_actor_downed"]);
        assert_eq!(got[0].source, Source::Telemetry);
        assert_eq!(got[0].timestamp, Utc.timestamp_millis_opt(1_700_000_000_000).single());
    }

    #[test]
    fn no_events_gives_nothing() {
        assert!(translate_events(&TelemetryStreamResponse::default()).is_empty());
    }

    #[test]
    fn first_balance_gives_no_event() {
        let mut t = UecBalanceTracker::new();
        assert_eq!(t.observe(&with_balance(100)), None);
        assert_eq!(t.balance(), Some(100));
    }

    #[test]
    fn one_event_per_change() {
        let mut t = UecBalanceTracker::new();
        t.observe(&with_balance(100));
        assert_eq!(t.observe(&with_balance(100)), None);
        let e = t.observe(&with_balance(134_682)).expect("a change");
        assert_eq!(e.kind, "telemetry_uec_balance_changed");
        assert_eq!(e.get("previous_balance"), "100");
        assert_eq!(e.get("new_balance"), "134682");
        assert_eq!(t.observe(&with_balance(134_682)), None);
    }

    #[test]
    fn frame_without_actor_is_safe() {
        let mut t = UecBalanceTracker::new();
        assert_eq!(t.observe(&TelemetryStreamResponse::default()), None);
        assert_eq!(t.balance(), None);
    }

    #[test]
    fn missing_header_falls_back_to_now() {
        let before = Utc::now();
        let got = frame_timestamp(&TelemetryStreamResponse::default());
        assert!(got >= before && got <= Utc::now());
    }
}
