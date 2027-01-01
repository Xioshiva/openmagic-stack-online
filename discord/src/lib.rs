//! What the bot does with the voices in a channel, without Discord itself: matching people with
//! seats, measuring loudness, and telling the game server. The part that talks to Discord is in
//! the program.

pub mod ears;
pub mod listening;
pub mod loudness;
pub mod matching;
pub mod server;
pub mod sound;
