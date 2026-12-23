//! Client for Star Citizen's local `GameTelemetryService`, the gRPC service
//! the game hosts on `127.0.0.1:2942` that streams vehicle, weapon, actor and
//! game state about twenty times a second and accepts game actions.
//!
//! The player turns it on in the game (Options > Comms on 5.0, or
//! `server.game.telemetry.enabled=1` in `user.cfg`). From 5.0 every call must
//! carry `authorization: Bearer <passphrase>`; [`passphrase`] finds it.

mod client;
mod events;
pub mod passphrase;
mod snapshot;

pub use client::{Client, Config, ConnectionState, Error};
pub use events::{translate_events, UecBalanceTracker};
pub use snapshot::Snapshot;

/// The generated protobuf types and client.
pub mod pb {
    tonic::include_proto!("sc.game.telemetry.v1");
}
