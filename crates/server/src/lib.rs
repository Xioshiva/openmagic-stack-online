//! The server: rooms, and players who are connected to them.
//!
//! ```text
//! client <-WebSocket-> connection.rs <-> hub.rs <-> worker.rs <-pipe-> a room in its own process
//! ```

mod config;
mod connection;
mod http;
mod hub;
mod limits;
mod store;
mod worker;
pub use config::{CardSet, Config, Rooms};
pub use http::{serve, Server};
pub use worker::{limit_memory, run_room};

/// Random bytes from the operating system.
pub fn random() -> online_room::Random {
    Box::new(|bytes| getrandom::fill(bytes).expect("the operating system has random numbers"))
}
