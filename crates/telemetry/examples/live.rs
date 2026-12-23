//! Connects to the running game and prints the connection state and, once a
//! second, the frame rate and a few values. The passphrase is read from the
//! game profile next to the given Game.log and is never printed.
//!
//! cargo run -p telemetry --example live -- "D:\Roberts Space Industries\StarCitizen\LIVE\Game.log" [seconds]

use std::path::Path;
use std::time::{Duration, Instant};
use telemetry::passphrase::profile_attributes_path;
use telemetry::{Client, Config, UecBalanceTracker};

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let log = args.next().expect("usage: live <Game.log> [seconds]");
    let seconds: u64 = args.next().map_or(20, |s| s.parse().expect("seconds"));

    let cfg = Config { profile_path: profile_attributes_path(Path::new(&log)), ..Config::default() };
    let client = Client::new(cfg);
    let mut balance = UecBalanceTracker::new();
    let (mut frames, mut window) = (0u32, Instant::now());

    let run = client.run(
        |frame| {
            frames += 1;
            if let Some(e) = balance.observe(&frame) {
                println!("balance changed: {} -> {}", e.get("previous_balance"), e.get("new_balance"));
            }
            for e in telemetry::translate_events(&frame) {
                println!("event: {}", e.kind);
            }
            if window.elapsed() >= Duration::from_secs(1) {
                let ship = frame.vehicle.as_ref().and_then(|v| v.state.as_ref()).map_or("on foot", |v| v.name.as_str());
                println!("{frames} frames/s, balance {:?}, {ship}", balance.balance());
                frames = 0;
                window = Instant::now();
            }
        },
        |state| println!("state: {state:?}"),
    );
    let _ = tokio::time::timeout(Duration::from_secs(seconds), run).await;
}
