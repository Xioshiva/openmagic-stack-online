//! The server: rooms, and players who are connected to them.
//!
//! ```text
//! client <-WebSocket-> connection.rs <-> hub.rs <-> worker.rs <-pipe-> a room in its own process
//! ```

/// Like `eprintln!`, which panics if nobody can read it any more: a closed window, or a program that started the server and crashed.
#[macro_export]
macro_rules! note {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), $($text)*);
    }};
}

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
