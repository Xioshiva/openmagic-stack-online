use online_room::Cards;
use rules_formats::{builtin, formats};
use std::net::SocketAddr;
use std::path::PathBuf;

/// How to run the server. `docs/RUNNING.md` explains the options of the program.
#[derive(Clone, Debug)]
pub struct Config {
    pub listen: SocketAddr,
    /// Where rooms are kept, or nowhere.
    pub data: Option<PathBuf>,
    /// A folder with a web page to hand out, such as the browser interface.
    pub web: Option<PathBuf>,
    /// Whoever wants to make a room has to know this.
    pub key: Option<String>,
    pub cards: CardSet,
    pub max_rooms: usize,
    pub max_connections: usize,
    /// Connections from one address.
    pub per_address: usize,
    /// Requests from one connection in a second. Three times as many are fine for a moment.
    pub requests: u32,
    /// How many rooms one address may open in a minute, or codes, tokens and keys it may get wrong.
    pub tries: u32,
    /// Take the address of a client from the last entry of `X-Forwarded-For`.
    /// Only right behind a proxy that writes it.
    pub behind_proxy: bool,
    /// Web pages that may connect, such as `https://example.org`. If empty: pages
    /// from this server and pages opened from a file. Other programs always may.
    pub origins: Vec<String>,
    pub rooms: Rooms,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardSet {
    /// The real cards and the starter set.
    All,
    /// Only the original cards of the engine.
    Starter,
}

/// Where a room runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rooms {
    /// In a thread of the server. An endless loop or a lack of memory in one
    /// game then hurts all of them.
    Threads,
    /// In a process of its own: this program, started with the argument `room`.
    Processes { program: PathBuf, memory_mb: u64 },
}

impl Default for Config {
    fn default() -> Self {
        Config {
            listen: ([127, 0, 0, 1], 7777).into(),
            data: None,
            web: None,
            key: None,
            cards: CardSet::All,
            max_rooms: 30,
            max_connections: 300,
            per_address: 20,
            requests: 50,
            tries: 15,
            behind_proxy: false,
            origins: vec![],
            rooms: Rooms::Threads,
        }
    }
}

impl CardSet {
    pub fn name(self) -> &'static str {
        match self {
            CardSet::All => "all",
            CardSet::Starter => "starter",
        }
    }
    pub fn by_name(name: &str) -> Option<Self> {
        [CardSet::All, CardSet::Starter].into_iter().find(|c| c.name() == name)
    }
    pub fn load(self) -> Cards {
        match self {
            CardSet::All => {
                let formats = formats(rules_cards::MAGIC_FORMATS, rules_cards::MAGIC_POOLS);
                Cards::new(rules_cards::full_db(), formats.expect("the engine tests them"))
            }
            CardSet::Starter => Cards::new(rules_cards::starter_db(), builtin()),
        }
    }
}
