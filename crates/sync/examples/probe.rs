//! Sends one made-up event with a made-up token, which SC Bridge must
//! refuse: proves the HTTPS connection, the route and the 401 handling
//! without writing anything. Point it at staging.
//!
//! cargo run -p sync --example probe -- https://staging.scbridge.app/api

use companion_core::{store::Store, Event, Source};
use sync::{Client, Credential, Error};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let endpoint = std::env::args().nth(1).expect("usage: probe <api endpoint>");
    let store = Store::open_in_memory().unwrap();
    store.insert_event(&Event::new("ship_boarded", Source::Log, None)).unwrap();
    let client = Client::new(&endpoint, Credential::Session("not-a-real-token".into()));
    match client.sync_batch(&store, |_| true).await {
        Err(Error::AuthExpired) => println!("refused with 401, as it should be"),
        other => println!("unexpected: {other:?}"),
    }
}
