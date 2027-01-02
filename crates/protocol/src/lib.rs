//! The messages between the server and its clients, as in `docs/PROTOCOL.md`.
//! No network here: a client in Rust can use this crate, and so does the server.

use rules_formats::{DeckRules, Problem};
use rules_session::Update;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

mod code;
mod request;
pub use code::*;
pub use request::*;
/// What the server may answer for a player. The engine has it for every interface.
pub use rules_session::{Always, AutoPay, Habit, Prefs, Skip, StopAt, Stops};

pub const PROTOCOL: u32 = 1;
/// Bytes in one message to the server.
pub const MAX_MESSAGE: usize = 64 * 1024;
pub const MAX_SEATS: usize = 6;
/// A room plays single games or matches of best of three.
pub const LENGTHS: [u32; 2] = [1, 3];
/// Letters in a name.
pub const MAX_NAME: usize = 24;
/// Letters that say which character stands for a player.
pub const MAX_FIGURE: usize = 40;
/// Letters in one chat message.
pub const MAX_TEXT: usize = 300;
/// Letters in the name of an emote.
pub const MAX_EMOTE: usize = 24;
/// Card numbers in one `cards` request.
pub const MAX_CARDS: usize = 200;
/// Attackers or blocks in one `foresee_fight` request.
pub const MAX_PLAN: usize = 1000;
/// What this server understands beyond the first version of the protocol, for `welcome.can`.
pub const CAN: [&str; 6] = ["emote", "after", "payment", "foresee_fight", "name", "bot_deck"];
/// Longer messages are compressed for clients that want it.
pub const GZIP_FROM: usize = 1024;

pub type Id = u64;

/// Everything the server sends.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    Welcome(Welcome),
    Seated {
        room: String,
        seat: usize,
        token: String,
    },
    Room(RoomView),
    Update(Box<GameView>),
    Done {
        id: Id,
        /// What was guessed in a deck list, or left out.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        notes: Vec<String>,
    },
    Error(Failure),
    Said {
        seat: usize,
        name: String,
        text: String,
        /// Counts the lines of a room, so that nobody shows one twice.
        number: u64,
    },
    /// Somebody shows a feeling.
    Emoted {
        seat: usize,
        emote: String,
    },
    Voice {
        seat: usize,
        level: f32,
    },
    /// For `attach`.
    VoiceKey {
        key: String,
    },
    Signal {
        from: usize,
        data: Value,
    },
    Cards {
        cards: BTreeMap<u32, Value>,
    },
    Record {
        record: Box<rules_session::Record>,
    },
    /// The answer to `payment`: `null` if there is nothing to pay for.
    Payment {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<Id>,
        revision: usize,
        payment: Option<rules_core::AutoPayment>,
    },
    /// The answer to `foresee_fight`.
    FightForeseen {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<Id>,
        revision: usize,
        #[serde(flatten)]
        seen: rules_core::Foreseen,
    },
    Bye {
        code: Goodbye,
        message: String,
    },
}

impl Message {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("messages are plain data")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub protocol: u32,
    pub server: String,
    pub formats: Vec<DeckRules>,
    pub bots: Vec<String>,
    /// How many cards the server knows.
    pub cards: usize,
    /// `all` with the real cards, `starter` with only the engine's own.
    pub card_set: String,
    /// Whether making a room needs the server's key.
    pub key_needed: bool,
    /// What it understands that older servers do not, see [`CAN`].
    #[serde(default)]
    pub can: Vec<String>,
}

/// The room as one of its players sees it. There is nothing secret in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoomView {
    pub room: String,
    pub phase: Phase,
    /// Counts the games in this room. 0 before the first one.
    pub game: u32,
    pub host: usize,
    /// Nothing for a program that came with `attach`.
    pub you: Option<usize>,
    pub options: Options,
    pub seats: Vec<SeatView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Lobby,
    Playing,
    Over,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SeatView {
    Free,
    Player {
        name: String,
        /// Which character stands for them. Clients agree on what it means.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        figure: Option<String>,
        connected: bool,
        ready: bool,
        deck: Option<DeckView>,
        /// The bot that decides for them.
        stand_in: Option<String>,
        /// They gave up their seat during this game.
        left: bool,
    },
    Bot {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        figure: Option<String>,
        bot: String,
        deck: Option<DeckView>,
    },
}

/// What the others may know about a deck.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckView {
    pub name: String,
    pub cards: u64,
}

/// The engine's update for one seat.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GameView {
    pub game: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<ClockView>,
    #[serde(flatten)]
    pub update: Update,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClockView {
    /// Who uses time right now.
    pub seat: Option<usize>,
    pub free_ms: u64,
    pub reserve_ms: Vec<u64>,
    /// Only between two games of a match: what is left for choosing a deck.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sideboard_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    pub code: ErrorCode,
    pub message: String,
    /// What is wrong with a deck.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<Problem>,
}

impl Failure {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Failure {
            id: None,
            code,
            message: message.into(),
            problems: vec![],
        }
    }
    pub fn with_id(mut self, id: Option<Id>) -> Self {
        self.id = id;
        self
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for Failure {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    Protocol,
    Key,
    NoRoom,
    NoSeat,
    Token,
    NotHost,
    Deck,
    NotReady,
    TooFast,
    Full,
    /// The engine failed. The game stands as before.
    Broken,
    NotYourDecision,
    Stale,
    Illegal,
    GameOver,
}

impl From<rules_session::ErrorCode> for ErrorCode {
    fn from(code: rules_session::ErrorCode) -> Self {
        use rules_session::ErrorCode as E;
        match code {
            E::BadRequest | E::UnknownSeat => ErrorCode::BadRequest,
            E::NotYourDecision => ErrorCode::NotYourDecision,
            E::Stale => ErrorCode::Stale,
            E::Illegal => ErrorCode::Illegal,
            E::GameOver => ErrorCode::GameOver,
        }
    }
}

/// Why the server ends a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goodbye {
    /// The seat is connected elsewhere.
    TakenOver,
    /// The host freed the seat.
    Removed,
    /// The player gave up their seat.
    Left,
    /// The server stops.
    Closing,
    /// The client reads too slowly, or says nothing.
    TooSlow,
    /// Too many connections.
    TooMany,
    /// The room broke.
    Broken,
}

impl Goodbye {
    /// As it is written in messages.
    pub fn name(self) -> String {
        let name = serde_json::to_value(self).ok();
        name.and_then(|n| n.as_str().map(str::to_string)).unwrap_or_default()
    }
}

/// A message from the server, as far as a client has to understand it. The
/// parts that are long or come from the engine stay JSON.
#[derive(Clone, Debug)]
pub struct Received {
    pub kind: String,
    pub body: Map<String, Value>,
}

impl Received {
    pub fn read(text: &str) -> Result<Self, String> {
        let mut body: Map<String, Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
        match body.remove("type") {
            Some(Value::String(kind)) => Ok(Received { kind, body }),
            _ => Err("a message without a type".into()),
        }
    }

    /// Reads the whole message as one of the types above.
    pub fn parse<T: for<'de> Deserialize<'de>>(&self) -> Result<T, String> {
        serde_json::from_value(Value::Object(self.body.clone())).map_err(|e| e.to_string())
    }

    pub fn number(&self, field: &str) -> Option<u64> {
        self.body.get(field)?.as_u64()
    }
    pub fn text(&self, field: &str) -> Option<&str> {
        self.body.get(field)?.as_str()
    }
}
