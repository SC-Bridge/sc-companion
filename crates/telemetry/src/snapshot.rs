//! A flat view of the latest telemetry frame, for the local API and the UI.
//! The same fields and JSON names as the Go build's `telemetry.Snapshot`.
//! The full frame is still there for anything that needs more.
//!
//! A zero is left out of the JSON, as Go's `omitempty` does, so "really
//! zero" and "this game build doesn't send it" look the same. Enums are
//! written by their proto names, such as `VEHICLE_MASTER_MODE_SCM`.

use crate::pb::{
    vehicle_annunciator::AnnunciatorState, vehicle_door_state::DoorLockState, vehicle_door_state::DoorOpenState,
    ActorCrewRole, ActorLocomotionState, QuantumTravelState, TelemetryStreamResponse, VehicleMasterMode,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub connected: bool,
    /// When the frame arrived. Null before the first frame.
    pub updated_at: Option<DateTime<Utc>>,

    #[serde(skip_serializing_if = "String::is_empty")]
    pub ship_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ship_class: String,
    #[serde(skip_serializing_if = "zero32")]
    pub ship_health: f32,
    #[serde(skip_serializing_if = "no")]
    pub lights_on: bool,

    #[serde(skip_serializing_if = "zero32")]
    pub shield_level: f32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shield_faces: Vec<f32>,

    #[serde(skip_serializing_if = "String::is_empty")]
    pub master_mode: String,
    #[serde(skip_serializing_if = "no")]
    pub master_mode_spooled: bool,

    #[serde(skip_serializing_if = "String::is_empty")]
    pub door_open_state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub door_lock_state: String,

    /// Warning lights, keyed pwr, wpn, thr, shld, cool, qdrv, radr, prox, hit, misl.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub annunciators: BTreeMap<&'static str, String>,

    #[serde(skip_serializing_if = "zero32")]
    pub fuel_hydrogen: f32,
    #[serde(skip_serializing_if = "zero32")]
    pub fuel_quantum: f32,
    /// Metres per second.
    #[serde(skip_serializing_if = "zero32")]
    pub speed: f32,

    #[serde(skip_serializing_if = "String::is_empty")]
    pub quantum_travel_state: String,
    #[serde(skip_serializing_if = "zero32")]
    pub quantum_spool_ratio: f32,
    #[serde(skip_serializing_if = "zero32")]
    pub quantum_calibration_ratio: f32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quantum_destination: String,
    #[serde(skip_serializing_if = "zero32")]
    pub quantum_eta_seconds: f32,
    #[serde(rename = "quantumRemainingDistanceM", skip_serializing_if = "zero64")]
    pub quantum_remaining_distance_m: f64,

    #[serde(skip_serializing_if = "zero32")]
    pub player_health: f32,
    #[serde(skip_serializing_if = "zero32")]
    pub player_oxygen: f32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub player_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub locomotion: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub crew_role: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub seat_name: String,
    #[serde(skip_serializing_if = "zero_i64")]
    pub uec_balance: i64,
    #[serde(skip_serializing_if = "zero_u32")]
    pub crime_stat: u32,

    #[serde(rename = "fps", skip_serializing_if = "zero32")]
    pub fps: f32,
    #[serde(skip_serializing_if = "zero32")]
    pub ping_ms: f32,
    #[serde(rename = "shardId", skip_serializing_if = "String::is_empty")]
    pub shard_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shard_name: String,
}

fn zero32(v: &f32) -> bool {
    *v == 0.0
}
fn zero64(v: &f64) -> bool {
    *v == 0.0
}
fn zero_i64(v: &i64) -> bool {
    *v == 0
}
fn zero_u32(v: &u32) -> bool {
    *v == 0
}
fn no(v: &bool) -> bool {
    !*v
}

/// An enum's proto name, or its number when this build doesn't know it.
fn named<E: TryFrom<i32>>(value: i32, name: fn(&E) -> &'static str) -> String {
    E::try_from(value).map(|e| name(&e).to_string()).unwrap_or_else(|_| value.to_string())
}

impl Snapshot {
    pub fn from_frame(frame: &TelemetryStreamResponse) -> Self {
        Self::from_frame_at(frame, Utc::now())
    }

    pub fn from_frame_at(frame: &TelemetryStreamResponse, at: DateTime<Utc>) -> Self {
        let mut s = Snapshot { connected: true, updated_at: Some(at), ..Snapshot::default() };

        if let Some(v) = frame.vehicle.as_ref().and_then(|f| f.state.as_ref()) {
            s.ship_name = v.name.clone();
            s.ship_class = v.class_name.clone();
            s.ship_health = v.health;
            s.lights_on = v.lights_enabled;
            if let Some(sh) = &v.shields {
                s.shield_level = sh.level;
                s.shield_faces = sh.faces.clone();
            }
            if let Some(mm) = &v.master_mode {
                s.master_mode = named(mm.mode, VehicleMasterMode::as_str_name);
                s.master_mode_spooled = mm.spooled;
            }
            if let Some(d) = &v.doors {
                s.door_open_state = named(d.open_state, DoorOpenState::as_str_name);
                s.door_lock_state = named(d.lock_state, DoorLockState::as_str_name);
            }
            if let Some(a) = &v.annunciators {
                let lamp = |v: i32| named(v, AnnunciatorState::as_str_name);
                s.annunciators = [
                    ("pwr", lamp(a.pwr)),
                    ("wpn", lamp(a.wpn)),
                    ("thr", lamp(a.thr)),
                    ("shld", lamp(a.shld)),
                    ("cool", lamp(a.cool)),
                    ("qdrv", lamp(a.qdrv)),
                    ("radr", lamp(a.radr)),
                    ("prox", lamp(a.prox)),
                    ("hit", lamp(a.hit)),
                    ("misl", lamp(a.misl)),
                ]
                .into();
            }
            if let Some(i) = v.flight.as_ref().and_then(|f| f.instruments.as_ref()) {
                s.fuel_hydrogen = i.hydrogen_fuel;
                s.fuel_quantum = i.quantum_fuel;
                s.speed = i.speed;
            }
            if let Some(q) = &v.quantum_travel {
                s.quantum_travel_state = named(q.state, QuantumTravelState::as_str_name);
                s.quantum_spool_ratio = q.spool_ratio;
                s.quantum_calibration_ratio = q.calibration_ratio;
                s.quantum_destination = q.destination.as_ref().map(|d| d.display_name.clone()).unwrap_or_default();
                s.quantum_eta_seconds = q.eta_seconds;
                s.quantum_remaining_distance_m = q.remaining_distance_m;
            }
        }

        if let Some(actor) = &frame.actor {
            if let Some(a) = &actor.state {
                s.player_name = a.player_name.clone();
                s.locomotion = named(a.locomotion, ActorLocomotionState::as_str_name);
                s.crew_role = named(a.crew_role, ActorCrewRole::as_str_name);
                s.seat_name = a.seat_name.clone();
                s.uec_balance = a.uec_balance;
                s.crime_stat = a.crime_stat;
            }
            if let Some(v) = &actor.vitals {
                s.player_health = v.health.as_ref().map(|g| g.current).unwrap_or_default();
                s.player_oxygen = v.oxygen.as_ref().map(|g| g.current).unwrap_or_default();
            }
        }

        if let Some(g) = frame.game.as_ref().and_then(|g| g.debug.as_ref()) {
            s.fps = g.fps;
            s.ping_ms = g.network.as_ref().map(|n| n.ping_ms).unwrap_or_default();
            s.shard_id = g.shard_id.clone();
            s.shard_name = g.shard_name.clone();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::*;

    #[test]
    fn empty_snapshot_is_just_not_connected() {
        assert_eq!(serde_json::to_string(&Snapshot::default()).unwrap(), r#"{"connected":false,"updatedAt":null}"#);
    }

    #[test]
    fn frame_fields_land_under_go_names() {
        let frame = TelemetryStreamResponse {
            vehicle: Some(VehicleFrame {
                state: Some(VehicleState {
                    name: "Origin M60".into(),
                    health: 0.5,
                    master_mode: Some(VehicleMasterModeState { mode: VehicleMasterMode::Scm as i32, spooled: true }),
                    flight: Some(VehicleFlight {
                        instruments: Some(VehicleFlightInstruments { speed: 33.0, ..Default::default() }),
                        ..Default::default()
                    }),
                    annunciators: Some(VehicleAnnunciator { qdrv: 99, ..Default::default() }),
                    ..Default::default()
                }),
            }),
            actor: Some(ActorFrame {
                state: Some(ActorState { uec_balance: 12345, player_name: "TestPilot".into(), ..Default::default() }),
                ..Default::default()
            }),
            game: Some(GameFrame {
                debug: Some(GameDebugInfo {
                    shard_id: "shard-1".into(),
                    network: Some(NetworkStats { ping_ms: 40.0, ..Default::default() }),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let json = serde_json::to_value(Snapshot::from_frame(&frame)).unwrap();
        assert_eq!(json["connected"], true);
        assert_eq!(json["shipName"], "Origin M60");
        assert_eq!(json["masterMode"], "VEHICLE_MASTER_MODE_SCM");
        assert_eq!(json["masterModeSpooled"], true);
        assert_eq!(json["speed"], 33.0);
        assert_eq!(json["annunciators"]["pwr"], "ANNUNCIATOR_STATE_UNSPECIFIED");
        assert_eq!(json["annunciators"]["qdrv"], "99");
        assert_eq!(json["uecBalance"], 12345);
        assert_eq!(json["locomotion"], "ACTOR_LOCOMOTION_STATE_UNSPECIFIED");
        assert_eq!(json["pingMs"], 40.0);
        assert_eq!(json["shardId"], "shard-1");
        assert!(json.get("shieldLevel").is_none());
        assert!(json.get("lightsOn").is_none());
    }
}
