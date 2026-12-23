//! Star Citizen `Game.log` parsing and tailing.
//!
//! [`Parser`] turns single log lines into events, joining the notifications
//! the game splits over two lines (money sent, party members joining and
//! leaving). [`Tailer`] follows a live log file and feeds whole lines to a
//! parser.

mod parser;
mod tailer;

pub use parser::Parser;
pub use tailer::Tailer;
