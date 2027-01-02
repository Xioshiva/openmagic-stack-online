//! The connection to the game server, as in docs/PROTOCOL.md and docs/VOICE.md.

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::{timeout, timeout_at, Instant};
use tokio_tungstenite::tungstenite::{Error, Message as Frame};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

const PROTOCOL: u32 = 1;
/// For connecting, and for an answer.
const ANSWER: Duration = Duration::from_secs(10);
/// The server sends a ping every 15 seconds. After this time without anything the connection is dead.
const QUIET: Duration = Duration::from_secs(50);

/// Which room on which server, and the key that lets us in. Not for printing.
pub struct Place {
    pub url: String,
    pub room: String,
    pub key: String,
}

/// The length of a room's code.
const CODE: usize = 6;

/// The code of the room and the key, out of what a game copies for the host: "Room: KXP7QD Key: 3f9a...", sometimes with
/// more before it. Discord can make one line of several, so spaces may be missing. Nothing for a key alone.
pub fn read_key(copied: &str) -> Option<(String, String)> {
    // Only these letters change, so the places stay the same.
    let small = copied.to_ascii_lowercase();
    let room = copied[small.rfind("room:")? + 5..].trim_start();
    let key = copied[small.rfind("key:")? + 4..].trim();
    let code: String = room.chars().take(CODE).collect();
    let fits = code.len() == CODE && code.chars().all(|c| c.is_ascii_alphanumeric()) && !key.is_empty();
    fits.then(|| (code, key.into()))
}

/// Somebody in `seat` speaks this loud now, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Voice {
    pub seat: usize,
    pub level: f32,
}

/// Why there is no connection, in words for people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gone {
    /// It may work again later.
    Lost(String),
    /// Nobody wants us there any more, so do not come back.
    Over(String),
}

impl Gone {
    pub fn why(self) -> String {
        match self {
            Gone::Lost(why) | Gone::Over(why) => why,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request<'a> {
    Hello { id: u32, protocol: u32, client: &'a str },
    Attach { id: u32, room: &'a str, key: &'a str },
    Voice { seat: usize, level: f32 },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message {
    Done {
        id: u32,
    },
    Error {
        id: Option<u32>,
        code: String,
        message: String,
    },
    Room {
        seats: Vec<Seat>,
    },
    Bye {
        code: String,
        message: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Seat {
    Player {
        name: String,
        #[serde(default)]
        left: bool,
    },
    #[serde(other)]
    Other,
}

/// The names of the people in the seats. Nothing for free seats, bots, and whoever gave up.
pub type Players = Vec<Option<String>>;

fn players(seats: Vec<Seat>) -> Players {
    let name = |seat| match seat {
        Seat::Player { name, left: false } => Some(name),
        _ => None,
    };
    seats.into_iter().map(name).collect()
}

pub struct Connection {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    heard_at: Instant,
    /// What came together with the answer to `attach`.
    waiting: Option<Players>,
}

impl Connection {
    /// Connects, says hello and attaches to the room.
    pub async fn open(place: &Place) -> Result<Connection, Gone> {
        let (socket, _) = timeout(ANSWER, connect_async(&place.url))
            .await
            .map_err(|_| Gone::Lost("The game server does not answer.".into()))?
            .map_err(|e| Gone::Lost(format!("The game server cannot be reached ({}).", kind(&e))))?;
        let mut connection = Connection {
            socket,
            heard_at: Instant::now(),
            waiting: None,
        };
        let client = concat!("online-discord ", env!("CARGO_PKG_VERSION"));
        let hello = Request::Hello {
            id: 1,
            protocol: PROTOCOL,
            client,
        };
        connection.ask(1, hello).await?;
        let (room, key) = (&place.room[..], &place.key[..]);
        connection.ask(2, Request::Attach { id: 2, room, key }).await?;
        Ok(connection)
    }

    async fn ask(&mut self, id: u32, request: Request<'_>) -> Result<(), Gone> {
        self.send(&request).await?;
        let end = Instant::now() + ANSWER;
        loop {
            let message = timeout_at(end, self.read())
                .await
                .map_err(|_| Gone::Lost("The game server does not answer.".into()))??;
            match message {
                Message::Done { id: of } if of == id => return Ok(()),
                Message::Error { id: of, code, message } if of.is_none_or(|of| of == id) => {
                    return Err(refusal(&code, &message));
                }
                Message::Room { seats } => self.waiting = Some(players(seats)),
                _ => {}
            }
        }
    }

    /// Waits until the room changes. May be given up at any time without losing anything.
    pub async fn next(&mut self) -> Result<Players, Gone> {
        loop {
            if let Some(players) = self.waiting.take() {
                return Ok(players);
            }
            if let Message::Room { seats } = self.read().await? {
                return Ok(players(seats));
            }
        }
    }

    pub async fn tell(&mut self, voice: Voice) -> Result<(), Gone> {
        let Voice { seat, level } = voice;
        self.send(&Request::Voice { seat, level }).await
    }

    pub async fn close(mut self) {
        let _ = timeout(ANSWER, self.socket.close(None)).await;
    }

    async fn send(&mut self, request: &Request<'_>) -> Result<(), Gone> {
        let text = serde_json::to_string(request).expect("requests are plain data");
        match timeout(ANSWER, self.socket.send(Frame::text(text))).await {
            Ok(Ok(())) => Ok(()),
            // A goodbye may have come before that.
            _ => Err(match timeout(Duration::from_secs(1), self.read_to_end()).await {
                Ok(gone) => gone,
                Err(_) => lost(),
            }),
        }
    }

    async fn read_to_end(&mut self) -> Gone {
        loop {
            if let Err(gone) = self.read().await {
                return gone;
            }
        }
    }

    async fn read(&mut self) -> Result<Message, Gone> {
        loop {
            let frame = match timeout_at(self.heard_at + QUIET, self.socket.next()).await {
                Ok(Some(Ok(frame))) => frame,
                _ => return Err(lost()),
            };
            self.heard_at = Instant::now();
            match frame {
                Frame::Text(text) => match serde_json::from_str(&text) {
                    Ok(Message::Bye { code, message }) => return Err(goodbye(&code, &message)),
                    Ok(message) => return Ok(message),
                    Err(_) => continue,
                },
                // The reason is the same code as in `bye`.
                Frame::Close(Some(frame)) => return Err(goodbye(&frame.reason, "it closed the connection")),
                Frame::Close(None) => return Err(lost()),
                _ => continue,
            }
        }
    }
}

fn lost() -> Gone {
    Gone::Lost("The connection to the game server is lost.".into())
}

fn says(message: &str) -> String {
    format!("The game server says: {}.", message.trim_end_matches('.'))
}

fn goodbye(code: &str, message: &str) -> Gone {
    let why = says(message);
    match code {
        "removed" | "taken_over" | "left" => Gone::Over(why),
        _ => Gone::Lost(why),
    }
}

/// Some errors go away by themselves, such as `full` and `too_fast`. These do not.
fn refusal(code: &str, message: &str) -> Gone {
    let why = says(message);
    match code {
        "token" | "no_room" | "protocol" | "bad_request" => Gone::Over(why),
        _ => Gone::Lost(why),
    }
}

/// What went wrong, without the address, which not everybody has to know.
fn kind(error: &Error) -> String {
    match error {
        // This is how trouble with TLS looks.
        Error::Io(e) if e.kind() == ErrorKind::InvalidData => "no safe connection, or a wrong certificate".into(),
        Error::Io(e) => e.kind().to_string(),
        Error::Url(_) | Error::HttpFormat(_) => "the address is wrong".into(),
        Error::Http(answer) => format!("it answers with the status {}", answer.status().as_u16()),
        _ => "it does not speak the game's protocol".into(),
    }
}

/// What people type as the address of a server.
pub fn address(typed: &str) -> String {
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

    #[test]
    fn one_text_has_the_room_and_the_key() {
        let both = Some(("KXP7QD".to_string(), "3f9a".to_string()));
        for copied in [
            "Room: KXP7QD Key: 3f9a",
            "Server: ws://127.0.0.1:7777/play\nRoom: KXP7QD\nKey: 3f9a\n",
            "Server: ws://127.0.0.1:7777/playRoom: KXP7QDKey: 3f9a",
            "  room:KXP7QD   KEY:3f9a ",
        ] {
            assert_eq!(read_key(copied), both, "{copied}");
        }
        for other in [
            "3f9a",
            "",
            "Room: KXP7QD",
            "Key: 3f9a",
            "Room: KXP7QD Key: ",
            "Room: K Key: 3f9a",
            "Room: ÄÖÜ€ßé Key: x",
            "Key: Room:",
        ] {
            assert_eq!(read_key(other), None, "{other}");
        }
    }

    #[test]
    fn messages_are_as_the_protocol_wants_them() {
        let voice = Request::Voice { seat: 2, level: 0.6 };
        let text = serde_json::to_string(&voice).unwrap();
        assert_eq!(text, r#"{"type":"voice","seat":2,"level":0.6}"#);
        let hello = Request::Hello {
            id: 1,
            protocol: 1,
            client: "x",
        };
        let text = serde_json::to_string(&hello).unwrap();
        assert_eq!(text, r#"{"type":"hello","id":1,"protocol":1,"client":"x"}"#);
    }

    #[test]
    fn rooms_become_names() {
        let room = r#"{"type": "room", "room": "KXP7QD", "phase": "playing", "you": null, "new": 1, "seats": [
            {"kind": "player", "name": "Ann", "figure": "otter", "connected": true, "left": false},
            {"kind": "player", "name": "Ben", "left": true},
            {"kind": "bot", "name": "Bot", "bot": "rules"},
            {"kind": "free"},
            {"kind": "something new", "name": "x"}]}"#;
        let Ok(Message::Room { seats }) = serde_json::from_str(room) else {
            panic!("not a room");
        };
        assert_eq!(players(seats), [Some("Ann".into()), None, None, None, None]);
        let other = serde_json::from_str(r#"{"type": "voice", "seat": 1, "level": 0.5}"#);
        assert!(matches!(other, Ok(Message::Other)));
    }
}
