//! A client for the game server in a few lines: no threads, no async.
//!
//! ```text
//! let mut c = Client::connect("ws://127.0.0.1:7777", None)?;
//! c.join("K7WM2P", "Ann")?;
//! while let Some(event) = c.next(Duration::from_secs(60))? { ... }
//! ```

use flate2::read::GzDecoder;
use online_protocol::*;
use rules_core::{Choice, Decision, DecisionKind, GameResult, PlayerId, PlayerView};
use rules_formats::Deck;
use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::Read;
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message as Frame, WebSocket};

pub mod trial;

/// No honest server sends more in one message.
const MAX_MESSAGE: u64 = 64 * 1024 * 1024;
const ANSWER: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub enum Error {
    /// The server said no.
    Refused(Failure),
    /// The server ended the connection, and says why.
    Bye(Goodbye, String),
    /// The connection is gone. [`Client::come_back`] may help.
    Lost(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Refused(e) => write!(f, "{}", e.message),
            Error::Bye(_, message) => write!(f, "the server ended the connection: {message}"),
            Error::Lost(why) => write!(f, "the connection is lost: {why}"),
        }
    }
}
impl std::error::Error for Error {}

fn lost(e: impl std::fmt::Display) -> Error {
    Error::Lost(e.to_string())
}

/// What the server tells. Answers to requests come from [`Client::ask`].
#[derive(Debug)]
pub enum Event {
    Room(RoomView),
    Update(Box<GameUpdate>),
    Said {
        name: String,
        text: String,
    },
    Emoted {
        seat: usize,
        emote: String,
    },
    Voice {
        seat: usize,
        level: f32,
    },
    /// Trouble that belongs to no request.
    Trouble(Failure),
    /// Anything else, as it came.
    Other(Received),
}

#[derive(Clone, Debug, Deserialize)]
pub struct GameUpdate {
    pub game: u32,
    pub clock: Option<ClockView>,
    pub seat: PlayerId,
    pub revision: usize,
    pub names: Vec<String>,
    pub events: Vec<Line>,
    pub seen: usize,
    pub view: PlayerView,
    pub decision: Option<Question>,
    pub can_take_back: bool,
    /// Only there in a match of several games.
    #[serde(default, rename = "match")]
    pub of_match: Option<Standing>,
}

/// Where a match stands.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Standing {
    pub best_of: u32,
    /// The number of the game that the rest of the update is about, from 1 on.
    pub game: usize,
    pub wins: Vec<u32>,
    pub results: Vec<GameResult>,
    pub result: Option<GameResult>,
    /// Only there between two games.
    pub next: Option<NextGame>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct NextGame {
    pub ready: Vec<bool>,
    pub chooser: PlayerId,
    /// What this seat plays with, and what it came with.
    pub deck: Option<Deck>,
    pub original: Option<Deck>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Line {
    pub text: Option<String>,
    pub event: Value,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Question {
    pub kind: DecisionKind,
    pub acts_for: Option<PlayerId>,
    pub question: String,
    pub options: Vec<Answer>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Answer {
    pub index: usize,
    pub text: String,
    pub choice: Choice,
}

impl GameUpdate {
    /// Whether nothing more comes, also no other game of a match.
    pub fn is_over(&self) -> bool {
        match &self.of_match {
            Some(m) => m.result.is_some(),
            None => self.view.result.is_some(),
        }
    }

    /// Whether this seat has to say with which deck it plays the next game.
    pub fn is_sideboarding(&self) -> bool {
        let next = self.of_match.as_ref().and_then(|m| m.next.as_ref());
        next.is_some_and(|n| n.ready.get(self.seat.0 as usize) == Some(&false))
    }

    /// The decision as the engine's bots want it.
    pub fn for_bots(&self) -> Option<Decision> {
        let q = self.decision.as_ref()?;
        Some(Decision {
            player: self.seat,
            kind: q.kind.clone(),
            acts_for: q.acts_for,
            options: q.options.iter().map(|o| o.choice.clone()).collect(),
        })
    }
}

/// A seat, and what is needed to come back to it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Seated {
    pub room: String,
    pub seat: usize,
    pub token: String,
}

pub struct Client {
    url: String,
    key: Option<String>,
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
    pub welcome: Welcome,
    pub seated: Option<Seated>,
    /// What came with the last answer: guesses about a deck list.
    pub notes: Vec<String>,
    /// How many events of the game came so far.
    pub seen: usize,
    game: u32,
    next_id: Id,
    waiting: VecDeque<Received>,
    /// Bytes that came, as they were sent.
    pub received: u64,
}

impl Client {
    pub fn connect(url: &str, key: Option<String>) -> Result<Client, Error> {
        let url = address(url);
        let (socket, _) = tungstenite::connect(&url).map_err(lost)?;
        let welcome = Welcome {
            protocol: 0,
            server: String::new(),
            formats: vec![],
            bots: vec![],
            cards: 0,
            card_set: String::new(),
            key_needed: false,
            can: vec![],
        };
        let mut client = Client {
            url,
            key: key.clone(),
            socket,
            welcome,
            seated: None,
            notes: vec![],
            seen: 0,
            game: 0,
            next_id: 1,
            waiting: VecDeque::new(),
            received: 0,
        };
        client.hello()?;
        Ok(client)
    }

    fn hello(&mut self) -> Result<(), Error> {
        let client = concat!("online-cli ", env!("CARGO_PKG_VERSION")).to_string();
        self.ask(Request::Hello {
            protocol: PROTOCOL,
            client,
            gzip: true,
            key: self.key.clone(),
        })?;
        let at = self.waiting.iter().position(|m| m.kind == "welcome");
        let welcome = at.and_then(|i| self.waiting.remove(i)).ok_or(lost("no welcome"))?;
        self.welcome = welcome.parse().map_err(lost)?;
        Ok(())
    }

    pub fn create(&mut self, name: &str, options: Options) -> Result<String, Error> {
        let name = name.to_string();
        self.ask(Request::Create {
            name,
            figure: None,
            options,
        })?;
        Ok(self.seated.as_ref().ok_or(lost("no seat"))?.room.clone())
    }

    pub fn join(&mut self, room: &str, name: &str) -> Result<(), Error> {
        self.ask(Request::Join {
            room: room.into(),
            name: name.into(),
            figure: None,
        })
    }

    /// Connects again and takes the same seat. Nothing of the game is missed.
    pub fn come_back(&mut self) -> Result<(), Error> {
        let Seated { room, token, .. } = self.seated.clone().ok_or(lost("there is no seat to go back to"))?;
        let (socket, _) = tungstenite::connect(&self.url).map_err(lost)?;
        self.socket = socket;
        // What came before and was not read yet counts as not seen.
        self.waiting.clear();
        self.hello()?;
        let (seen, game) = (self.seen, Some(self.game));
        self.ask(Request::Resume {
            room,
            token,
            seen,
            game,
        })
    }

    /// Cuts the connection without a word, as a bad network does.
    pub fn cut(&mut self) {
        let stream = match self.socket.get_mut() {
            MaybeTlsStream::Plain(s) => s,
            MaybeTlsStream::Rustls(s) => &mut s.sock,
            _ => return,
        };
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }

    /// Sends a request and waits for its answer. Everything else that comes
    /// meanwhile waits for [`Client::next`].
    pub fn ask(&mut self, request: Request) -> Result<(), Error> {
        let id = self.tell(request)?;
        let end = Instant::now() + ANSWER;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let m = self.read(left)?.ok_or(lost("the server does not answer"))?;
            if m.number("id") == Some(id) {
                let notes = m.body.get("notes").cloned();
                self.notes = notes.and_then(|n| serde_json::from_value(n).ok()).unwrap_or_default();
                return match &*m.kind {
                    "error" => Err(Error::Refused(m.parse().map_err(lost)?)),
                    _ => Ok(()),
                };
            }
            if m.kind == "bye" {
                return Err(bye(&m));
            }
            self.waiting.push_back(m);
        }
    }

    /// Sends a request and does not wait.
    pub fn tell(&mut self, request: Request) -> Result<Id, Error> {
        let id = self.next_id;
        self.next_id += 1;
        self.tell_raw(Numbered { id: Some(id), request }.to_json())?;
        Ok(id)
    }

    /// Sends any text, also one that makes no sense.
    pub fn tell_raw(&mut self, text: String) -> Result<(), Error> {
        self.timeout(Some(ANSWER))?;
        self.socket.send(Frame::text(text)).map_err(lost)
    }

    /// What happens next, or nothing if nothing does in this time.
    pub fn next(&mut self, wait: Duration) -> Result<Option<Event>, Error> {
        let m = match self.waiting.pop_front() {
            Some(m) => m,
            None => match self.read(wait)? {
                Some(m) => m,
                None => return Ok(None),
            },
        };
        let text = |f: &str| m.text(f).unwrap_or_default().to_string();
        Ok(Some(match &*m.kind {
            "room" => Event::Room(m.parse().map_err(lost)?),
            "update" => {
                let u: GameUpdate = m.parse().map_err(lost)?;
                (self.game, self.seen) = (u.game, u.seen);
                Event::Update(Box::new(u))
            }
            "said" => Event::Said {
                name: text("name"),
                text: text("text"),
            },
            "emoted" => Event::Emoted {
                seat: m.number("seat").unwrap_or_default() as usize,
                emote: text("emote"),
            },
            "voice" => Event::Voice {
                seat: m.number("seat").unwrap_or_default() as usize,
                level: m.body.get("level").and_then(Value::as_f64).unwrap_or_default() as f32,
            },
            "error" => Event::Trouble(m.parse().map_err(lost)?),
            "bye" => return Err(bye(&m)),
            _ => Event::Other(m),
        }))
    }

    fn timeout(&mut self, t: Option<Duration>) -> Result<(), Error> {
        let stream = match self.socket.get_ref() {
            MaybeTlsStream::Plain(s) => s,
            MaybeTlsStream::Rustls(s) => &s.sock,
            _ => return Ok(()),
        };
        stream
            .set_write_timeout(t)
            .and(stream.set_read_timeout(t))
            .map_err(lost)
    }

    fn read(&mut self, wait: Duration) -> Result<Option<Received>, Error> {
        let end = Instant::now() + wait;
        loop {
            let left = end
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            self.timeout(Some(left))?;
            let text = match self.socket.read() {
                Ok(Frame::Text(t)) => {
                    self.received += t.len() as u64;
                    t.to_string()
                }
                Ok(Frame::Binary(b)) => {
                    self.received += b.len() as u64;
                    let mut text = String::new();
                    GzDecoder::new(&b[..])
                        .take(MAX_MESSAGE)
                        .read_to_string(&mut text)
                        .map_err(lost)?;
                    text
                }
                Ok(Frame::Close(_)) => return Err(lost("closed")),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                {
                    if Instant::now() >= end {
                        return Ok(None);
                    }
                    continue;
                }
                Err(e) => return Err(lost(e)),
            };
            let m = Received::read(&text).map_err(lost)?;
            if m.kind == "seated" {
                self.seated = Some(m.parse().map_err(lost)?);
                continue;
            }
            return Ok(Some(m));
        }
    }
}

fn bye(m: &Received) -> Error {
    let code = m.body.get("code").cloned().unwrap_or_default();
    let code = serde_json::from_value(code).unwrap_or(Goodbye::Closing);
    Error::Bye(code, m.text("message").unwrap_or_default().into())
}

/// What people type as the address of a server.
fn address(typed: &str) -> String {
    let typed = typed.trim().trim_end_matches('/');
    let url = match typed.split_once("://") {
        Some(("http", rest)) => format!("ws://{rest}"),
        Some(("https", rest)) => format!("wss://{rest}"),
        Some(_) => typed.to_string(),
        None => format!("ws://{typed}"),
    };
    match url.ends_with("/play") {
        true => url,
        false => url + "/play",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(address("localhost:7777"), "ws://localhost:7777/play");
        assert_eq!(address("https://example.org/"), "wss://example.org/play");
        assert_eq!(address("ws://10.0.0.1:7777/play"), "ws://10.0.0.1:7777/play");
    }
}
