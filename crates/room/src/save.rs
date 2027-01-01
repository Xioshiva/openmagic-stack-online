//! What is kept of a room, so that a game can go on after the server was
//! stopped or the room was closed.

use online_protocol::{Options, Phase, Prefs};
use rules_formats::Deck;
use rules_session::Record;
use serde::{Deserialize, Serialize};

pub(crate) const VERSION: u32 = 1;

/// Holds the seed and all decks, so nobody but the server may read it. Tokens
/// are not in it, only what is needed to recognise them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub version: u32,
    pub room: String,
    pub phase: Phase,
    pub game: u32,
    pub host: usize,
    pub options: Options,
    pub seats: Vec<SavedSeat>,
    /// Of the running or last game.
    pub record: Option<Record>,
    /// How many chat lines there were.
    #[serde(default)]
    pub said: u64,
    /// Milliseconds left for each player, if there is a clock.
    pub reserve: Option<Vec<u64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedSeat {
    Free,
    Player {
        name: String,
        #[serde(default)]
        figure: Option<String>,
        /// SHA-256 of the token, in hexadecimal.
        token: String,
        deck: Option<SavedDeck>,
        ready: bool,
        stand_in: Option<String>,
        prefs: Option<Prefs>,
        /// The last game that they played in.
        played: u32,
        left: bool,
    },
    Bot {
        name: String,
        #[serde(default)]
        figure: Option<String>,
        bot: String,
        deck: SavedDeck,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedDeck {
    pub name: String,
    pub deck: Deck,
}

impl Saved {
    pub fn read(text: &str) -> Result<Saved, String> {
        let saved: Saved = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if saved.version != VERSION {
            return Err(format!(
                "this room was saved with layout {}, not {VERSION}",
                saved.version
            ));
        }
        Ok(saved)
    }
}
