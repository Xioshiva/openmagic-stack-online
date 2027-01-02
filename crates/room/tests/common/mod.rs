//! A room with players who click at random, and a clock that the test turns.
#![allow(dead_code)]

use online_protocol::*;
use online_room::*;
use serde_json::value::RawValue;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub fn cards() -> Cards {
    static CARDS: OnceLock<Cards> = OnceLock::new();
    CARDS
        .get_or_init(|| Cards::new(rules_cards::starter_db(), rules_formats::builtin()))
        .clone()
}

/// Every real card, and the formats that go with them.
pub fn real_cards() -> Cards {
    static CARDS: OnceLock<Cards> = OnceLock::new();
    let load = || {
        let formats = rules_formats::formats(rules_cards::MAGIC_FORMATS, rules_cards::MAGIC_POOLS);
        Cards::new(rules_cards::full_db(), formats.unwrap())
    };
    CARDS.get_or_init(load).clone()
}

/// Numbers that look random, the same ones in every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.roll() % n.max(1) as u64) as usize
    }
}

pub fn random(seed: u64) -> Random {
    let mut dice = Dice(seed);
    Box::new(move |bytes| bytes.iter_mut().for_each(|b| *b = dice.roll() as u8))
}

/// What one connection knows.
#[derive(Default)]
pub struct Client {
    pub seat: usize,
    pub token: String,
    pub room: Option<RoomView>,
    /// The newest update, without its view.
    pub game: Value,
    /// Reading views takes time, so they stay as they came.
    pub raw: String,
    /// All events of the game.
    pub log: Vec<Value>,
    pub seen: u64,
    /// Everything else, in order.
    pub other: Vec<Value>,
    pub answers: BTreeMap<u64, Result<(), Failure>>,
    /// What came with the last answer.
    pub notes: Vec<String>,
    pub bye: Option<Goodbye>,
    /// Does not say that messages have left.
    pub slow: bool,
    pub updates: usize,
    /// All text that came, if the test wants it.
    pub keep: bool,
    pub heard: String,
}

impl Client {
    pub fn view(&self) -> Value {
        serde_json::from_str(&self.raw).unwrap()
    }
    pub fn decision(&self) -> &Value {
        &self.game["decision"]
    }
    pub fn count(&self) -> usize {
        self.decision()["options"].as_array().map_or(0, Vec::len)
    }
    pub fn revision(&self) -> usize {
        self.game["revision"].as_u64().unwrap() as usize
    }
    pub fn phase(&self) -> Phase {
        self.room.as_ref().unwrap().phase
    }
    /// Whether they have to say with which deck they play the next game.
    pub fn is_sideboarding(&self) -> bool {
        self.game["match"]["next"]["ready"][self.seat] == false
    }
    pub fn me(&self) -> &SeatView {
        &self.room.as_ref().unwrap().seats[self.seat]
    }
}

pub struct Table {
    pub room: Room,
    pub now: u64,
    pub clients: BTreeMap<Conn, Client>,
    pub saved: Option<String>,
    pub ended: Option<bool>,
    pub dice: Dice,
    next_id: u64,
}

pub fn options(format: &str, seats: usize) -> Options {
    Options {
        format: format.into(),
        seats,
        pace_ms: 0,
        ..Options::default()
    }
}

pub fn who(name: &str) -> Who {
    let figure = Some("otter".into());
    Who {
        name: name.into(),
        figure,
    }
}

/// The Commander decks of the engine.
pub fn deck(n: usize) -> &'static str {
    let all: Vec<_> = rules_cards::DECKS
        .iter()
        .filter(|(_, list)| list.contains("Commander"))
        .collect();
    all[n % all.len()].1
}

/// Attacks and lands, for games that end soon.
pub const SMALL: &str = "Deck\n24 Mountain\n16 Cindermaw Berserker\n10 Kiln Gambler\n10 Rushing Raider";

/// Between two games of a match.
pub const KEEP: Request = Request::Sideboard {
    main: None,
    sideboard: None,
};

impl Table {
    pub fn new(seed: u64, options: Options) -> Table {
        Self::of(cards(), seed, options)
    }

    pub fn of(cards: Cards, seed: u64, options: Options) -> Table {
        let room = Room::create(cards, random(seed), 0, "ABCDEF".into(), 1, Some(1), who("Ann"), options);
        Self::with(room.unwrap(), seed, 0)
    }

    pub fn with(room: Room, seed: u64, now: u64) -> Table {
        let mut t = Table {
            room,
            now,
            clients: BTreeMap::new(),
            saved: None,
            ended: None,
            dice: Dice(!seed),
            next_id: 100,
        };
        t.clients.insert(1, Client::default());
        t.pump();
        t
    }

    /// Goes on in a new room with what was saved last.
    pub fn restart(&self, seed: u64) -> Table {
        let saved = Saved::read(self.saved.as_ref().unwrap()).unwrap();
        let mut t = Self::with(
            Room::load(cards(), random(seed), self.now, saved).unwrap(),
            seed,
            self.now,
        );
        t.clients.clear();
        t.next_id = self.next_id;
        t
    }

    /// Carries messages until nothing more happens by itself.
    pub fn pump(&mut self) {
        for _ in 0..100_000 {
            if let Some(next) = self.room.next().filter(|t| *t <= self.now) {
                self.room.tick(next);
            }
            let out = self.room.take_output();
            if out.is_empty() && self.room.next().is_none_or(|t| t > self.now) {
                return;
            }
            out.into_iter().for_each(|o| self.deliver(o));
        }
        panic!("the room never rests");
    }

    fn deliver(&mut self, output: Output) {
        match output {
            Output::Entered { .. } | Output::Refused { .. } | Output::Beat { .. } => {}
            Output::Save { text } => self.saved = Some(text),
            Output::End { forget } => self.ended = Some(forget),
            Output::Close { conn, code, .. } => self.clients.get_mut(&conn).unwrap().bye = Some(code),
            Output::Flush { conn } => {
                if self.clients.get(&conn).is_some_and(|c| !c.slow) {
                    self.room.handle(self.now, Input::Sent { conn });
                }
            }
            Output::Send { conn, text } => {
                let c = self
                    .clients
                    .get_mut(&conn)
                    .expect("a message for somebody who never came");
                assert!(c.bye.is_none(), "a message after the goodbye");
                if c.keep {
                    c.heard.push_str(&text);
                }
                let got: BTreeMap<&str, &RawValue> = serde_json::from_str(&text).unwrap();
                let view = got.get("view").map_or("null", |v| v.get());
                let got = Received::read(&text.replacen(view, "null", 1)).unwrap();
                match &*got.kind {
                    "seated" => {
                        c.seat = got.number("seat").unwrap() as usize;
                        c.token = got.text("token").unwrap().into();
                    }
                    "room" => {
                        let room: RoomView = got.parse().unwrap();
                        if let Some(you) = room.you {
                            c.seat = you;
                        }
                        c.room = Some(room);
                    }
                    "update" => {
                        if c.game["game"] != got.body["game"] {
                            // Whoever comes back has a log already.
                            if !c.game.is_null() {
                                (c.seen, c.log) = (0, vec![]);
                            }
                        }
                        c.game = Value::Object(got.body);
                        c.raw = view.into();
                        c.updates += 1;
                        let events = c.game["events"].as_array().unwrap().clone();
                        let seen = c.game["seen"].as_u64().unwrap();
                        // Nothing is missing and nothing comes twice.
                        assert_eq!(c.seen + events.len() as u64, seen);
                        c.seen = seen;
                        c.log.extend(events);
                    }
                    "done" => {
                        c.answers.insert(got.number("id").unwrap(), Ok(()));
                        let notes = got
                            .body
                            .get("notes")
                            .map(|n| serde_json::from_value(n.clone()).unwrap());
                        c.notes = notes.unwrap_or_default();
                    }
                    "error" if got.number("id").is_some() => {
                        let e: Failure = got.parse().unwrap();
                        c.answers.insert(e.id.unwrap(), Err(e));
                    }
                    _ => c.other.push(serde_json::from_str(&text).unwrap()),
                }
            }
        }
    }

    pub fn enter(&mut self, conn: Conn, entry: Entry) -> Result<(), ErrorCode> {
        self.next_id += 1;
        let id = self.next_id;
        self.clients.entry(conn).or_default();
        self.room.handle(
            self.now,
            Input::Enter {
                conn,
                id: Some(id),
                entry,
            },
        );
        self.pump();
        self.answer(conn, id).map_err(|e| e.code)
    }

    pub fn join(&mut self, conn: Conn, name: &str) -> Result<(), ErrorCode> {
        self.enter(conn, Entry::Join(who(name)))
    }

    pub fn resume(&mut self, old: Conn, conn: Conn) -> Result<(), ErrorCode> {
        let (token, seen) = (self[old].token.clone(), self[old].seen);
        let client = Client {
            seen,
            log: self[old].log.clone(),
            ..Client::default()
        };
        self.clients.insert(conn, client);
        self.enter(
            conn,
            Entry::Resume {
                token,
                seen: seen as usize,
                game: None,
            },
        )
    }

    pub fn gone(&mut self, conn: Conn) {
        self.room.handle(self.now, Input::Gone { conn });
        self.pump();
    }

    pub fn ask(&mut self, conn: Conn, request: Request) -> Result<(), ErrorCode> {
        self.ask_why(conn, request).map_err(|e| e.code)
    }

    /// With everything that the server says about it.
    pub fn ask_why(&mut self, conn: Conn, request: Request) -> Result<(), Failure> {
        self.next_id += 1;
        let id = self.next_id;
        self.room.handle(
            self.now,
            Input::Request {
                conn,
                id: Some(id),
                request,
            },
        );
        self.pump();
        self.answer(conn, id)
    }

    fn answer(&mut self, conn: Conn, id: u64) -> Result<(), Failure> {
        let answer = self.clients.get_mut(&conn).unwrap().answers.remove(&id);
        answer.expect("every request is answered")
    }

    pub fn deck(&mut self, conn: Conn, list: &str) {
        let (list, name) = (list.to_string(), "mine".to_string());
        self.ask(conn, Request::Deck { list, name }).unwrap();
        self.ask(conn, Request::Ready { ready: true }).unwrap();
    }

    pub fn bot(&mut self, seat: usize, bot: &str, list: &str) {
        let (bot, list) = (bot.to_string(), list.to_string());
        self.ask(
            1,
            Request::Bot {
                seat,
                bot,
                list,
                name: None,
                figure: None,
                deck: String::new(),
            },
        )
        .unwrap();
    }

    /// Lets time pass, and what happens in it.
    pub fn wait(&mut self, ms: u64) {
        let end = self.now + ms;
        while let Some(t) = self.room.next().filter(|t| *t <= end) {
            self.now = self.now.max(t);
            self.pump();
        }
        self.now = end;
        self.pump();
    }

    /// Somebody who is asked picks an option, or keeps their deck for the next game.
    /// Returns false if nobody is.
    pub fn click(&mut self) -> bool {
        let beside = self
            .clients
            .iter()
            .find(|(_, c)| c.bye.is_none() && c.is_sideboarding());
        if let Some((conn, _)) = beside {
            self.ask(*conn, KEEP).unwrap();
            return true;
        }
        let asked = self.clients.iter().find(|(_, c)| c.bye.is_none() && c.count() > 0);
        let Some((conn, c)) = asked else { return false };
        let (conn, revision, count) = (*conn, c.revision(), c.count());
        let option = self.dice.below(count);
        let request = Request::Choose {
            revision,
            option,
            game: None,
        };
        match self.ask(conn, request) {
            Ok(()) | Err(ErrorCode::Broken) => true,
            Err(e) => panic!("option {option} of {count} at {revision} was refused: {e:?}"),
        }
    }

    pub fn phase(&self) -> Phase {
        let client = self.clients.values().find(|c| c.bye.is_none()).unwrap();
        client.phase()
    }

    pub fn play_to_the_end(&mut self) {
        for _ in 0..50_000 {
            if self.phase() == Phase::Over {
                return;
            }
            if !self.click() {
                let next = self.room.next().expect("somebody has to move");
                self.wait(next.saturating_sub(self.now));
            }
        }
        panic!("the game never ends");
    }
}

impl std::ops::Index<Conn> for Table {
    type Output = Client;
    fn index(&self, conn: Conn) -> &Client {
        &self.clients[&conn]
    }
}
impl std::ops::IndexMut<Conn> for Table {
    fn index_mut(&mut self, conn: Conn) -> &mut Client {
        self.clients.get_mut(&conn).unwrap()
    }
}
