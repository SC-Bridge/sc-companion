//! Signing in to SC Bridge and sending it the events the player chose to
//! share.

pub mod auth;
pub mod client;
pub mod oauth;

pub use auth::AuthInfo;
pub use client::{Client, Credential, Error};
pub use oauth::OAuthFlow;
