//! One room: its seats, decks and bots, the game in it, and what each player
//! gets to see.
//!
//! A room does no input or output. Everything that happens comes in as an
//! [`Input`], with the time in milliseconds, and what should happen outside
//! comes out as [`Output`]s. Whoever runs the room also calls [`Room::tick`] at the time that
//! [`Room::next`] names. So a room can live in a thread, in a process of its
//! own, or in a test that lets hours pass in no time.

use online_protocol::*;
use rules_core::CardDb;
use rules_formats::DeckRules;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod decks;
mod game;
mod room;
mod save;
pub use decks::{read_deck, MAX_CARDS_IN_DECK};
pub use room::Room;
pub use save::Saved;

/// A connection, numbered by whoever runs the room.
pub type Conn = u64;

/// Fills a buffer with random bytes that nobody can guess.
pub type Random = Box<dyn FnMut(&mut [u8]) + Send>;

/// What all rooms share.
#[derive(Clone)]
pub struct Cards {
    pub db: Arc<CardDb>,
    pub formats: Arc<[DeckRules]>,
}

impl Cards {
    pub fn new(db: Arc<CardDb>, formats: Vec<DeckRules>) -> Self {
        let formats = formats.into();
        Cards { db, formats }
    }
}

/// Who somebody wants to be.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Who {
    pub name: String,
    pub figure: Option<String>,
}

/// How somebody comes into the room.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry {
    Join(Who),
    Resume {
        token: String,
        seen: usize,
        game: Option<u32>,
    },
    /// A program that only tells who speaks.
    Attach {
        key: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Enter {
        conn: Conn,
        id: Option<Id>,
        entry: Entry,
    },
    Request {
        conn: Conn,
        id: Option<Id>,
        request: Request,
    },
    /// Everything before the last [`Output::Flush`] has left for the client.
    Sent {
        conn: Conn,
    },
    /// The connection ended.
    Gone {
        conn: Conn,
    },
    /// The server stops: save, and say goodbye to everybody.
    Stop,
    /// Answered with the same number, to see that the room still works.
    Beat {
        number: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    /// This connection has a seat now. Its requests go to the room from now on.
    Entered {
        conn: Conn,
    },
    /// It has none. It may try another room.
    Refused {
        conn: Conn,
    },
    /// A [`Message`] as JSON.
    Send {
        conn: Conn,
        text: String,
    },
    /// Answer with [`Input::Sent`] once everything before this has left.
    Flush {
        conn: Conn,
    },
    Close {
        conn: Conn,
        code: Goodbye,
        message: String,
    },
    /// Keep this, in place of what was kept before. See [`Saved`].
    Save {
        text: String,
    },
    Beat {
        number: u64,
    },
    /// The room is not needed any more: nobody is in it. What was saved stays
    /// if somebody may want to go on with it.
    End {
        forget: bool,
    },
}
