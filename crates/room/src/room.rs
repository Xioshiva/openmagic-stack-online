use crate::decks::{check, read_deck};
use crate::game::{number, Act, Clock, Running, Trouble};
use crate::save::{SavedDeck, SavedSeat, VERSION};
use crate::*;
use rules_formats::{Deck, DeckRules, Format};
use rules_session::{DeckLists, Seat as EngineSeat};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, VecDeque};

/// A room without anybody in it closes after this time. All times here are in milliseconds.
const EMPTY: u64 = 5 * 60_000;
/// A host who is away for this long is not the host any more.
const HOST_AWAY: u64 = 60_000;
/// Before a game, somebody who is away for this long loses the seat.
const GUEST_AWAY: u64 = 10 * 60_000;
/// After waiting this long for somebody, the host may let a bot decide for them.
const PATIENCE: u64 = 120_000;
/// So long do players have between two games of a match, if there is a clock or they are away.
const SIDEBOARDING: u64 = 3 * 60_000;
/// Whoever does not say anything new about their voice is silent after this time.
const SILENCE: u64 = 1_000;
const SAVE_EVERY: u64 = 15_000;
/// For so many triggers a player can say what they always answer. It is looked up at each question.
const HABITS: usize = 200;
/// Chat lines that somebody gets who comes back.
const CHAT: usize = 30;
/// How often in a row somebody can run out of time before a bot takes over.
const LATE: u8 = 3;
/// Decisions in one go, before messages are looked at again.
const AT_ONCE: usize = 50;
/// A game that takes more than this to describe is not fun any more.
const MAX_UPDATE: usize = 16 * 1024 * 1024;
const MAX_SIGNAL: usize = 16 * 1024;
/// Chat lines at once, and how many more come back in a second.
const CHAT_LINES: (f64, f64) = (6.0, 0.5);
/// The same for the bytes that one player passes on to others with `signal`.
/// Setting up a call takes a few thousand.
const SIGNAL_BYTES: (f64, f64) = (64_000.0, 4_000.0);
/// The same for emotes.
const EMOTES: (f64, f64) = (3.0, 0.25);

pub struct Room {
    cards: Cards,
    /// For whoever asked: what was guessed about their deck.
    notes: Vec<String>,
    random: Random,
    code: String,
    options: Options,
    phase: Phase,
    game: u32,
    host: usize,
    seats: Vec<Seat>,
    running: Option<Running>,
    chat: VecDeque<String>,
    /// How many chat lines there were.
    said: u64,
    ears: Option<Ears>,
    now: u64,
    /// Since when nobody is connected.
    empty_since: Option<u64>,
    /// When to save, if there is something new.
    save_at: Option<u64>,
    saved_at: u64,
    /// There is more to do right away.
    busy: bool,
    ended: bool,
    out: Vec<Output>,
}

enum Seat {
    Free,
    Player(Player),
    Bot {
        name: String,
        figure: Option<String>,
        bot: String,
        deck: OwnDeck,
    },
}

#[derive(Clone)]
struct OwnDeck {
    name: String,
    deck: Deck,
}

struct Player {
    name: String,
    figure: Option<String>,
    token: String,
    link: Option<Link>,
    away_since: u64,
    deck: Option<OwnDeck>,
    ready: bool,
    stand_in: Option<String>,
    prefs: Option<Box<Prefs>>,
    /// The last game that they played in.
    played: u32,
    /// They gave up their seat, but the game still has it.
    left: bool,
    /// How loud they speak, and since when.
    voice: (f32, u64),
    chat: Budget,
    signals: Budget,
    emotes: Budget,
}

/// Fills up steadily, and everything that is sent takes something out. So
/// nobody can bury the others under messages.
struct Budget {
    left: f64,
    at: u64,
}

impl Budget {
    fn full((most, _): (f64, f64), now: u64) -> Budget {
        Budget { left: most, at: now }
    }

    fn take(&mut self, (most, a_second): (f64, f64), now: u64, cost: f64) -> Outcome {
        let passed = now.saturating_sub(self.at) as f64 / 1000.0;
        self.left = (self.left + passed * a_second).min(most);
        self.at = now;
        if self.left < cost {
            return fail(ErrorCode::TooFast, "that is too much at once; wait a moment");
        }
        self.left -= cost;
        Ok(())
    }
}

struct Link {
    conn: Conn,
    /// Whether the last batch has left. New ones wait for that, so that a slow
    /// client gets fewer updates instead of a growing heap of old ones.
    idle: bool,
    room: bool,
    game: bool,
    /// Seats whose voice changed.
    voices: [bool; MAX_SEATS],
    /// Events of the game that were sent.
    seen: usize,
}

/// A program of the host that hears the players somewhere else, such as a bot in
/// a voice channel, and tells who speaks. It has no seat and sees no game.
struct Ears {
    /// SHA-256 of what it has to know.
    key: String,
    conn: Option<Conn>,
    idle: bool,
    /// Whether it should get the room again.
    room: bool,
}

type Outcome = Result<(), Failure>;

fn fail<T>(code: ErrorCode, message: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::new(code, message))
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Room {
    /// A new room. Whoever makes it sits in its first seat.
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        cards: Cards,
        random: Random,
        now: u64,
        code: String,
        conn: Conn,
        id: Option<Id>,
        who: Who,
        options: Options,
    ) -> Result<Room, Failure> {
        let mut room = Room {
            cards,
            notes: vec![],
            random,
            code,
            options: Options::default(),
            phase: Phase::Lobby,
            game: 0,
            host: 0,
            seats: vec![],
            running: None,
            chat: VecDeque::new(),
            said: 0,
            ears: None,
            now,
            empty_since: None,
            save_at: Some(now),
            saved_at: now,
            busy: false,
            ended: false,
            out: vec![],
        };
        room.options = room.checked(options)?;
        room.seats.resize_with(room.options.seats, || Seat::Free);
        room.sit_down(conn, who, 0)?;
        room.answer(conn, id, Ok(()));
        room.show();
        Ok(room)
    }

    /// Goes on with a saved room. Nobody is connected yet.
    pub fn load(cards: Cards, random: Random, now: u64, saved: Saved) -> Result<Room, String> {
        let running = match &saved.record {
            Some(r) => Some(Running::load(&cards, r)?),
            None if saved.phase == Phase::Playing => return Err("the game is missing".into()),
            None => None,
        };
        let own = |d: SavedDeck| OwnDeck {
            name: d.name,
            deck: d.deck,
        };
        let seat = |s: SavedSeat| match s {
            SavedSeat::Free => Seat::Free,
            SavedSeat::Bot {
                name,
                figure,
                bot,
                deck,
            } => Seat::Bot {
                name,
                figure,
                bot,
                deck: own(deck),
            },
            SavedSeat::Player {
                name,
                figure,
                token,
                deck,
                ready,
                stand_in,
                prefs,
                played,
                left,
            } => Seat::Player(Player {
                name,
                figure,
                token,
                link: None,
                away_since: now,
                deck: deck.map(own),
                ready,
                stand_in,
                prefs: prefs.map(Box::new),
                played,
                left,
                voice: (0.0, now),
                chat: Budget::full(CHAT_LINES, now),
                signals: Budget::full(SIGNAL_BYTES, now),
                emotes: Budget::full(EMOTES, now),
            }),
        };
        let mut room = Room {
            cards,
            notes: vec![],
            random,
            code: saved.room,
            options: saved.options,
            phase: saved.phase,
            game: saved.game,
            host: saved.host,
            seats: saved.seats.into_iter().map(seat).collect(),
            running,
            chat: VecDeque::new(),
            said: saved.said,
            ears: None,
            now,
            empty_since: Some(now),
            save_at: None,
            saved_at: now,
            busy: false,
            ended: false,
            out: vec![],
        };
        let clock = room.options.clock.clone();
        if let (Some(r), Some(c), Some(left)) = (&mut room.running, clock, saved.reserve) {
            r.clock = Some(Clock::new(&c, left));
        }
        Ok(room)
    }

    /// What is to be done outside since the last call.
    pub fn take_output(&mut self) -> Vec<Output> {
        std::mem::take(&mut self.out)
    }

    /// Whether the room is done. It answers nothing any more.
    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn handle(&mut self, now: u64, input: Input) {
        if self.ended {
            return;
        }
        self.now = self.now.max(now);
        match input {
            Input::Enter { conn, id, entry } => {
                let done = match entry {
                    Entry::Join(who) => self.join(conn, who),
                    Entry::Resume { token, seen, game } => {
                        let seen = self.seen_of(seen, game);
                        self.resume(conn, &token, seen)
                    }
                    Entry::Attach { key } => self.attach(conn, &key),
                };
                let refused = done.is_err();
                self.answer(conn, id, done);
                if refused {
                    self.out.push(Output::Refused { conn });
                }
            }
            Input::Request { conn, id, request } => {
                // A request can still be on its way when the seat is gone.
                let Some(seat) = self.seat_of(conn) else {
                    return self.request_of_ears(conn, id, request);
                };
                let leaves = request == Request::Leave {};
                let done = self.request(seat, id, request);
                self.answer(conn, id, done);
                if leaves {
                    self.leave(seat);
                }
            }
            Input::Sent { conn } => {
                if let Some(link) = self.link_of(conn) {
                    link.idle = true;
                } else if let Some(e) = self.ears.as_mut().filter(|e| e.conn == Some(conn)) {
                    e.idle = true;
                }
            }
            Input::Gone { conn } => self.gone(conn),
            Input::Beat { number } => self.out.push(Output::Beat { number }),
            Input::Stop => {
                self.say_goodbye(Goodbye::Closing, "the server stops; your seat waits for you");
                self.save();
                self.end(false);
                return;
            }
        }
        self.tick(now);
    }

    /// When [`Room::tick`] should be called at the latest, if nothing else happens.
    pub fn next(&self) -> Option<u64> {
        if self.ended {
            return None;
        }
        if self.busy {
            return Some(self.now);
        }
        let mut times = vec![];
        times.extend(self.empty_since.map(|t| t + EMPTY));
        times.extend(self.save_at);
        for p in self.players().filter(|p| !p.left) {
            if p.voice.0 > 0.0 {
                times.push(p.voice.1 + SILENCE);
            }
        }
        if self.empty_since.is_none() {
            for (i, s) in self.seats.iter().enumerate() {
                match s {
                    Seat::Player(p) if p.link.is_none() && !p.left => {
                        if i == self.host {
                            times.push(p.away_since + HOST_AWAY);
                        } else if self.phase != Phase::Playing {
                            times.push(p.away_since + GUEST_AWAY);
                        }
                    }
                    _ => {}
                }
            }
            if let (Phase::Playing, Some(r)) = (self.phase, &self.running) {
                times.extend((0..self.seats.len()).filter_map(|s| self.keeps_deck_at(s)));
                match r.decider {
                    Some((seat, _)) if self.bot_for(seat).is_some() => times.push(r.bot_at),
                    _ => times.extend(r.clock.as_ref().and_then(Clock::ends)),
                }
            }
        }
        times.into_iter().min()
    }

    /// Does what is due.
    pub fn tick(&mut self, now: u64) {
        if self.ended {
            return;
        }
        self.now = self.now.max(now);
        self.busy = false;
        self.fall_silent();
        self.go_on();
        if self.ended {
            return;
        }
        self.look_after_seats();
        if self.players().all(|p| p.left) {
            self.say_goodbye(Goodbye::Closing, "everybody has left");
            return self.end(true);
        }
        if self.save_at.is_some_and(|t| t <= self.now) {
            self.save();
        }
        if self.empty_since.is_some_and(|t| t + EMPTY <= self.now) {
            self.save();
            self.say_goodbye(Goodbye::Closing, "nobody is here any more");
            return self.end(false);
        }
        self.flush();
    }

    // ---- Who is here ----

    fn players(&self) -> impl Iterator<Item = &Player> {
        self.seats.iter().filter_map(|s| match s {
            Seat::Player(p) => Some(p),
            _ => None,
        })
    }

    fn player(&mut self, seat: usize) -> &mut Player {
        match &mut self.seats[seat] {
            Seat::Player(p) => p,
            _ => unreachable!("only players send requests"),
        }
    }

    fn links(&mut self) -> impl Iterator<Item = (usize, &mut Link)> {
        self.seats.iter_mut().enumerate().filter_map(|(i, s)| match s {
            Seat::Player(p) => Some((i, p.link.as_mut()?)),
            _ => None,
        })
    }

    fn link_of(&mut self, conn: Conn) -> Option<&mut Link> {
        self.links().map(|(_, l)| l).find(|l| l.conn == conn)
    }

    fn seat_of(&mut self, conn: Conn) -> Option<usize> {
        self.links().find(|(_, l)| l.conn == conn).map(|(i, _)| i)
    }

    fn sit_down(&mut self, conn: Conn, who: Who, seat: usize) -> Outcome {
        let Some(name) = clean_name(&who.name) else {
            return fail(ErrorCode::BadRequest, "you need a name");
        };
        let token = self.secret();
        self.seats[seat] = Seat::Player(Player {
            name: self.unused(name),
            figure: figure(who.figure),
            token: hash(&token),
            link: None,
            away_since: self.now,
            deck: None,
            ready: false,
            stand_in: None,
            prefs: None,
            played: 0,
            left: false,
            voice: (0.0, self.now),
            chat: Budget::full(CHAT_LINES, self.now),
            signals: Budget::full(SIGNAL_BYTES, self.now),
            emotes: Budget::full(EMOTES, self.now),
        });
        self.connect(conn, seat, token, 0);
        Ok(())
    }

    /// Nobody can guess it.
    fn secret(&mut self) -> String {
        let mut bytes = [0; 16];
        (self.random)(&mut bytes);
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The name, with a number if somebody here is called that already.
    fn unused(&self, name: String) -> String {
        let taken = |n: &str| {
            let same = |other: &String| other.to_lowercase() == n.to_lowercase();
            self.seats.iter().any(|s| match s {
                Seat::Free => false,
                Seat::Player(Player { name, .. }) | Seat::Bot { name, .. } => same(name),
            })
        };
        if !taken(&name) {
            return name;
        }
        let short: String = name.chars().take(MAX_NAME - 2).collect();
        let numbered = (2..).map(|i| format!("{} {i}", short.trim_end()));
        let mut free = numbered.filter(|n| !taken(n));
        free.next().expect("there are always more numbers")
    }

    fn connect(&mut self, conn: Conn, seat: usize, token: String, seen: usize) {
        self.player(seat).link = Some(Link {
            conn,
            idle: true,
            room: true,
            game: true,
            voices: [false; MAX_SEATS],
            seen,
        });
        self.empty_since = None;
        self.out.push(Output::Entered { conn });
        let room = self.code.clone();
        self.send(conn, &Message::Seated { room, seat, token });
        for text in self.chat.iter().cloned() {
            self.out.push(Output::Send { conn, text });
        }
        self.show();
    }

    fn join(&mut self, conn: Conn, who: Who) -> Outcome {
        if self.phase == Phase::Playing {
            return fail(ErrorCode::NoSeat, "the game has already started");
        }
        if self.options.locked {
            return fail(ErrorCode::NoSeat, "the host has locked the room");
        }
        match self.seats.iter().position(|s| matches!(s, Seat::Free)) {
            Some(seat) => self.sit_down(conn, who, seat),
            None => fail(ErrorCode::NoSeat, "all seats are taken"),
        }
    }

    fn resume(&mut self, conn: Conn, token: &str, seen: usize) -> Outcome {
        let hashed = hash(token);
        let fits = |s: &Seat| matches!(s, Seat::Player(p) if p.token == hashed && !p.left);
        let Some(seat) = self.seats.iter().position(fits) else {
            return fail(
                ErrorCode::Token,
                "this token fits no seat here; the seat may have been freed",
            );
        };
        let player = self.player(seat);
        player.stand_in = None;
        if let Some(old) = player.link.take() {
            self.close(
                old.conn,
                Goodbye::TakenOver,
                "your seat was taken over by a new connection",
            );
        }
        self.connect(conn, seat, token.into(), seen);
        Ok(())
    }

    fn gone(&mut self, conn: Conn) {
        let Some(seat) = self.seat_of(conn) else {
            return self.unplug_ears(conn);
        };
        let now = self.now;
        let player = self.player(seat);
        player.link = None;
        player.away_since = now;
        self.silence(seat);
        self.nobody_here();
        self.show();
    }

    fn nobody_here(&mut self) {
        if self.links().next().is_none() && self.empty_since.is_none() {
            self.empty_since = Some(self.now);
            self.save_at = Some(self.now);
        }
    }

    fn leave(&mut self, seat: usize) {
        if self.phase == Phase::Playing {
            // It is refused if they are out already.
            let _ = self.act(seat, Act::ConcedeMatch);
        }
        self.remove(seat, Goodbye::Left, "you left the room");
    }

    /// Takes a player out of the room. In a game, their seat stays empty.
    fn remove(&mut self, seat: usize, code: Goodbye, message: &str) {
        self.silence(seat);
        if let Some(link) = self.player(seat).link.take() {
            self.close(link.conn, code, message);
        }
        if self.phase == Phase::Playing {
            let player = self.player(seat);
            player.left = true;
            player.stand_in = None;
            player.token.clear();
        } else {
            self.seats[seat] = Seat::Free;
        }
        if seat == self.host {
            self.new_host();
        }
        self.nobody_here();
        self.show();
    }

    /// Somebody who is connected, or else anybody.
    fn new_host(&mut self) {
        let here =
            |s: &Seat, connected: bool| matches!(s, Seat::Player(p) if !p.left && (p.link.is_some() || !connected));
        let next = self.seats.iter().position(|s| here(s, true));
        let next = next.or_else(|| self.seats.iter().position(|s| here(s, false)));
        self.host = next.unwrap_or(0);
        self.show();
    }

    fn look_after_seats(&mut self) {
        if self.empty_since.is_some() {
            return;
        }
        let now = self.now;
        let away = |s: &Seat, limit| matches!(s, Seat::Player(p) if p.link.is_none() && !p.left && p.away_since + limit <= now);
        if self
            .seats
            .get(self.host)
            .is_none_or(|s| away(s, HOST_AWAY) || matches!(s, Seat::Player(p) if p.left))
        {
            self.new_host();
        }
        if self.phase != Phase::Playing {
            for seat in 0..self.seats.len() {
                if away(&self.seats[seat], GUEST_AWAY) {
                    self.remove(seat, Goodbye::Removed, "you were away for too long");
                }
            }
        }
    }

    // ---- Requests ----

    fn request(&mut self, seat: usize, id: Option<Id>, request: Request) -> Outcome {
        match request {
            Request::Hello { .. }
            | Request::Create { .. }
            | Request::Join { .. }
            | Request::Resume { .. }
            | Request::Attach { .. } => fail(ErrorCode::BadRequest, "you have a seat already; leave it first"),
            Request::Ping {} | Request::Leave {} => Ok(()),
            Request::Deck { list, name } => self.set_deck(seat, &list, &name),
            Request::Ready { ready } => self.set_ready(seat, ready),
            Request::Options { options } => self.set_options(seat, options),
            Request::Bot {
                seat: at,
                bot,
                list,
                name,
                figure,
                deck,
            } => self.set_bot(
                seat,
                at,
                bot,
                (&list, &deck),
                Who {
                    name: name.unwrap_or_default(),
                    figure,
                },
            ),
            Request::Figure { figure: new } => {
                self.must_wait()?;
                self.player(seat).figure = figure(new);
                self.show();
                Ok(())
            }
            Request::Name { name } => self.set_name(seat, &name),
            Request::Free { seat: at } => self.free(seat, at),
            Request::Start {} => self.start(seat),
            Request::Choose { revision, option, game } => {
                self.must_be_current(revision, game)?;
                self.choose(seat, option)
            }
            Request::TakeBack { revision, game } => {
                self.must_be_current(revision, game)?;
                self.decides_alone(seat)?;
                self.act(seat, Act::TakeBack)
            }
            Request::Payment { revision, option, game } => {
                self.must_be_current(revision, game)?;
                let payment = self.running.as_ref().and_then(|r| r.payment(seat, option));
                self.tell(seat, &Message::Payment { id, revision, payment })
            }
            Request::ForeseeFight { revision, plan, game } => {
                self.must_be_current(revision, game)?;
                if plan.len() > MAX_PLAN {
                    return fail(
                        ErrorCode::BadRequest,
                        format!("a plan has at most {MAX_PLAN} creatures"),
                    );
                }
                let Some(r) = &self.running else { return Ok(()) };
                let seen = r.foresee_fight(seat, &plan)?;
                self.tell(seat, &Message::FightForeseen { id, revision, seen })
            }
            Request::Concede {} => {
                self.must_play()?;
                self.act(seat, Act::Concede)
            }
            Request::ConcedeMatch {} => {
                self.must_play()?;
                self.act(seat, Act::ConcedeMatch)
            }
            Request::Sideboard { main, sideboard } => {
                self.must_play()?;
                self.decides_alone(seat)?;
                let lists = match (main, sideboard) {
                    (None, None) => None,
                    (Some(main), Some(sideboard)) => Some(DeckLists { main, sideboard }),
                    _ => return fail(ErrorCode::BadRequest, "a new deck needs both lists, main and sideboard"),
                };
                self.act(seat, Act::Sideboard(lists))
            }
            Request::NextCard { seat: at } => self.look_back(seat, at, Act::NextCard),
            Request::ShowHand { seat: at } => self.look_back(seat, at, Act::ShowHand),
            Request::Look { seen, game } => {
                let seen = self.seen_of(seen, game);
                if let Some(link) = &mut self.player(seat).link {
                    (link.game, link.room, link.seen) = (true, true, seen);
                }
                Ok(())
            }
            Request::Prefs(prefs) => {
                if prefs.triggers.len() > HABITS {
                    return fail(
                        ErrorCode::BadRequest,
                        format!("at most {HABITS} triggers can have an answer"),
                    );
                }
                self.player(seat).prefs = Some(prefs.into());
                self.save_soon();
                Ok(())
            }
            Request::StandIn { seat: at, bot } => self.set_stand_in(seat, at, bot),
            Request::Say { text } => self.say(seat, &text),
            Request::Emote { emote } => self.emote(seat, emote),
            Request::Voice { seat: Some(at), .. } if at != seat => {
                fail(ErrorCode::BadRequest, "you only speak for yourself")
            }
            Request::Voice { level, .. } => {
                self.speaks(seat, level);
                Ok(())
            }
            Request::VoiceKey {} => self.new_ears(seat),
            Request::Signal { to, data } => self.signal(seat, to, data),
            Request::Record {} => self.send_record(seat),
            Request::Cards { cards } => self.send_cards(seat, cards),
        }
    }

    /// How much somebody has seen of the game that is on now.
    fn seen_of(&self, seen: usize, game: Option<u32>) -> usize {
        match game.is_none_or(|g| g == self.game) {
            true => seen,
            false => 0,
        }
    }

    fn must_host(&self, seat: usize) -> Outcome {
        match seat == self.host {
            true => Ok(()),
            false => fail(ErrorCode::NotHost, "only the host can do this"),
        }
    }
    fn must_play(&self) -> Outcome {
        match self.phase {
            Phase::Playing => Ok(()),
            Phase::Over => fail(ErrorCode::GameOver, "the game is over"),
            Phase::Lobby => fail(ErrorCode::BadRequest, "there is no game yet"),
        }
    }
    fn must_wait(&self) -> Outcome {
        match self.phase {
            Phase::Playing => fail(ErrorCode::BadRequest, "not during a game"),
            _ => Ok(()),
        }
    }

    fn format(&self, id: &str) -> Result<DeckRules, Failure> {
        let found = self.cards.formats.iter().find(|f| f.id() == id);
        found
            .cloned()
            .ok_or_else(|| Failure::new(ErrorCode::BadRequest, "there is no such format"))
    }

    fn checked(&self, mut options: Options) -> Result<Options, Failure> {
        if let Some(problem) = options.problem() {
            return fail(ErrorCode::BadRequest, problem);
        }
        let format = self.format(&options.format)?;
        let (least, most) = (*format.players().start(), *format.players().end());
        if !format.has_matches() || !format.players().contains(&2) {
            options.best_of = 1;
        }
        if options.best_of > 1 {
            options.seats = 2;
        }
        options.seats = options.seats.clamp(least.max(2), most.min(MAX_SEATS));
        Ok(options)
    }

    fn set_options(&mut self, seat: usize, changes: Changes) -> Outcome {
        self.must_host(seat)?;
        self.must_wait()?;
        let options = self.checked(changes.onto(&self.options))?;
        let taken = self.seats.iter().filter(|s| !matches!(s, Seat::Free)).count();
        if options.seats < taken {
            let why = match options.best_of {
                1 => "",
                _ => ", and a match of several games is for two players",
            };
            return fail(ErrorCode::BadRequest, format!("{taken} seats are taken{why}"));
        }
        while self.seats.len() > options.seats {
            let last = self.seats.iter().rposition(|s| matches!(s, Seat::Free));
            self.take_out(last.expect("fewer are taken than there are"));
        }
        self.seats.resize_with(options.seats, || Seat::Free);
        let rules = |o: &Options| (o.format.clone(), o.clock.clone(), o.best_of);
        if rules(&options) != rules(&self.options) {
            self.nobody_ready();
        }
        self.options = options;
        self.show();
        Ok(())
    }

    /// The seats after it move up.
    fn take_out(&mut self, seat: usize) {
        self.seats.remove(seat);
        if self.host > seat {
            self.host -= 1;
        }
        // The last game belongs to other seat numbers now.
        for (_, link) in self.links() {
            link.game = false;
        }
        if self.phase == Phase::Over {
            self.phase = Phase::Lobby;
            self.running = None;
        }
    }

    fn nobody_ready(&mut self) {
        for s in &mut self.seats {
            if let Seat::Player(p) = s {
                p.ready = false;
            }
        }
    }

    fn check(&self, deck: &Deck) -> Outcome {
        check(deck, &self.format(&self.options.format)?, &self.cards)
    }

    fn read_deck(&mut self, list: &str) -> Result<Deck, Failure> {
        let (deck, notes) = read_deck(list, &self.format(&self.options.format)?, &self.cards)?;
        self.notes = notes;
        Ok(deck)
    }

    fn set_deck(&mut self, seat: usize, list: &str, name: &str) -> Outcome {
        self.must_wait()?;
        let deck = self.read_deck(list)?;
        let name = clean(name, 40).unwrap_or_default();
        let player = self.player(seat);
        player.deck = Some(OwnDeck { name, deck });
        player.ready = false;
        self.show();
        Ok(())
    }

    fn set_name(&mut self, seat: usize, name: &str) -> Outcome {
        self.must_wait()?;
        let Some(name) = clean_name(name) else {
            return fail(ErrorCode::BadRequest, "you need a name");
        };
        // Their old name is free from now on, also for themselves.
        self.player(seat).name.clear();
        self.player(seat).name = self.unused(name);
        self.show();
        Ok(())
    }

    fn set_ready(&mut self, seat: usize, ready: bool) -> Outcome {
        self.must_wait()?;
        if ready {
            let deck = self.player(seat).deck.clone();
            let Some(deck) = deck else {
                return fail(ErrorCode::NotReady, "choose a deck first");
            };
            self.check(&deck.deck)?;
        }
        self.player(seat).ready = ready;
        self.show();
        Ok(())
    }

    fn set_bot(&mut self, seat: usize, at: usize, bot: String, (list, called): (&str, &str), who: Who) -> Outcome {
        self.must_host(seat)?;
        self.must_wait()?;
        must_be_bot(&bot)?;
        let old = match self.seats.get(at) {
            Some(Seat::Free) => None,
            Some(Seat::Bot { name, figure, .. }) => Some((name.clone(), figure.clone())),
            Some(Seat::Player(_)) => return fail(ErrorCode::NoSeat, "somebody sits there"),
            None => return fail(ErrorCode::NoSeat, "there is no such seat"),
        };
        let deck = self.read_deck(list)?;
        self.seats[at] = Seat::Free;
        let (old_name, old_figure) = old.unwrap_or(("Bot".into(), None));
        let name = clean_name(&who.name).unwrap_or(old_name);
        self.seats[at] = Seat::Bot {
            name: self.unused(name),
            figure: figure(who.figure).or(old_figure),
            bot,
            deck: OwnDeck {
                name: clean(called, 40).unwrap_or_default(),
                deck,
            },
        };
        self.show();
        Ok(())
    }

    fn free(&mut self, seat: usize, at: usize) -> Outcome {
        self.must_host(seat)?;
        self.must_wait()?;
        if at == seat {
            return fail(ErrorCode::BadRequest, "to free your own seat, leave");
        }
        match self.seats.get(at) {
            Some(Seat::Player(_)) => self.remove(at, Goodbye::Removed, "the host freed your seat"),
            Some(Seat::Bot { .. }) => self.seats[at] = Seat::Free,
            Some(Seat::Free) => {}
            None => return fail(ErrorCode::NoSeat, "there is no such seat"),
        }
        self.show();
        Ok(())
    }

    fn start(&mut self, seat: usize) -> Outcome {
        self.must_host(seat)?;
        self.must_wait()?;
        let format = self.format(&self.options.format)?;
        let mut seats = vec![];
        for s in &self.seats {
            let (name, deck, bot) = match s {
                Seat::Free => continue,
                Seat::Player(Player {
                    name,
                    deck: Some(deck),
                    ready: true,
                    ..
                }) => (name, deck, None),
                Seat::Player(p) => return fail(ErrorCode::NotReady, format!("{} is not ready", p.name)),
                Seat::Bot { name, bot, deck, .. } => (name, deck, Some(bot.clone())),
            };
            self.check(&deck.deck).map_err(|e| Failure {
                message: format!("the deck of {name}: {}", e.message),
                ..e
            })?;
            seats.push(EngineSeat {
                name: name.clone(),
                deck: deck.deck.clone(),
                bot,
            });
        }
        if seats.len() < 2 {
            return fail(ErrorCode::NotReady, "a game needs at least two players");
        }
        let count = seats.len();
        let (seed, best_of) = (number(&mut self.random), self.options.best_of);
        let mut running = Running::start(&self.cards, format, seats, seed, best_of)?;
        running.clock = self
            .options
            .clock
            .as_ref()
            .map(|c| Clock::new(c, vec![c.reserve_s * 1000; count]));
        while let Some(free) = self.seats.iter().position(|s| matches!(s, Seat::Free)) {
            self.take_out(free);
        }
        self.running = Some(running);
        self.phase = Phase::Playing;
        self.game += 1;
        let game = self.game;
        for s in &mut self.seats {
            if let Seat::Player(p) = s {
                (p.played, p.stand_in) = (game, None);
            }
        }
        for (_, link) in self.links() {
            link.seen = 0;
        }
        self.stop_skipping();
        self.save_at = Some(self.now);
        self.show_game();
        self.show();
        Ok(())
    }

    // ---- The game ----

    /// Players skip to a turn of the game that is on, and not of the next one.
    fn stop_skipping(&mut self) {
        for s in &mut self.seats {
            if let Seat::Player(Player { prefs: Some(prefs), .. }) = s {
                prefs.skip = None;
            }
        }
    }

    fn must_be_current(&self, revision: usize, game: Option<u32>) -> Outcome {
        self.must_play()?;
        let now = self.running.as_ref().map_or(0, |r| r.play.revision());
        if revision != now || game.is_some_and(|g| g != self.game) {
            return fail(
                ErrorCode::Stale,
                format!("this answers revision {revision}, the game is at {now}"),
            );
        }
        Ok(())
    }

    fn decides_alone(&mut self, seat: usize) -> Outcome {
        match self.player(seat).stand_in {
            Some(_) => fail(
                ErrorCode::NotYourDecision,
                "a bot decides for you; take your seat back first",
            ),
            None => Ok(()),
        }
    }

    fn choose(&mut self, seat: usize, option: usize) -> Outcome {
        self.decides_alone(seat)?;
        let Some(r) = &self.running else { return Ok(()) };
        let mut prefs = self.players_prefs(seat).cloned();
        if let Some(p) = &mut prefs {
            p.chose(r.play.session().game(), option);
        }
        self.act(seat, Act::Choose(option))?;
        self.player(seat).prefs = prefs.map(Box::new);
        if let Some(c) = self.running.as_mut().and_then(|r| r.clock.as_mut()) {
            c.late[seat] = 0;
        }
        Ok(())
    }

    fn players_prefs(&self, seat: usize) -> Option<&Prefs> {
        match &self.seats[seat] {
            Seat::Player(p) => p.prefs.as_deref(),
            _ => None,
        }
    }

    /// After a game, everybody decides about their own cards, and anybody about those of a bot.
    fn look_back(&mut self, seat: usize, at: Option<usize>, act: Act) -> Outcome {
        let game = self.game;
        let was_there = self.player(seat).played == game;
        let Some(r) = self.running.as_ref().filter(|_| was_there) else {
            return fail(ErrorCode::BadRequest, "there is no game of yours to look back at");
        };
        let at = at.unwrap_or(seat);
        if at != seat && !r.is_bot(at) {
            return fail(ErrorCode::BadRequest, "only they can show their cards");
        }
        self.act(at, act)
    }

    fn act(&mut self, seat: usize, act: Act) -> Outcome {
        let Some(r) = &mut self.running else { return Ok(()) };
        let done = r.act(&self.cards, seat, act);
        self.settle(done)
    }

    /// Ends the game if the engine is lost.
    fn settle(&mut self, done: Result<(), Trouble>) -> Outcome {
        match done {
            Ok(()) => {
                self.show_game();
                Ok(())
            }
            Err(Trouble::Refused(e)) => Err(e),
            Err(Trouble::Lost(why)) => {
                self.lose_game(why);
                fail(ErrorCode::Broken, why)
            }
        }
    }

    fn lose_game(&mut self, why: &str) {
        let text = format!("This game cannot go on: {why}.");
        for conn in self.links().map(|(_, l)| l.conn).collect::<Vec<_>>() {
            self.send(conn, &Message::Error(Failure::new(ErrorCode::Broken, &*text)));
        }
        self.save();
        self.running = None;
        self.finish();
    }

    /// The bot that decides for this seat, if it is not a person.
    fn bot_for(&self, seat: usize) -> Option<&str> {
        match &self.seats[seat] {
            Seat::Bot { bot, .. } => Some(bot),
            Seat::Player(p) => p.stand_in.as_deref(),
            Seat::Free => None,
        }
    }

    /// Who left during a game within the game only gave up that one, and is
    /// still in the outer one when it goes on.
    fn left_but_playing(&self) -> Option<usize> {
        let players = self.running.as_ref()?.play.session().game().innermost().players();
        let left = |seat: usize| matches!(self.seats.get(seat), Some(Seat::Player(p)) if p.left);
        (0..players.len()).find(|seat| !players[*seat].lost && left(*seat))
    }

    /// Between two games: when this seat plays on with the deck that it has, without
    /// having said so.
    fn keeps_deck_at(&self, seat: usize) -> Option<u64> {
        let r = self.running.as_ref()?;
        let since = r.beside.filter(|_| r.is_sideboarding(seat))?;
        // Everybody who is here gets to see how the last game ended.
        let waits = |p: &Player| p.link.as_ref().is_some_and(|l| l.game);
        if self.players().any(waits) {
            return None;
        }
        match &self.seats[seat] {
            Seat::Player(p) if p.stand_in.is_none() => match &p.link {
                _ if r.clock.is_some() => Some(since + SIDEBOARDING),
                None => Some(since.max(p.away_since) + SIDEBOARDING),
                Some(_) => None,
            },
            _ => Some(since),
        }
    }

    /// Between two games. Returns whether there is more to do, because somebody who does
    /// not choose a deck got the one from before.
    fn keep_decks(&mut self) -> bool {
        let now = self.now;
        let Some(r) = &mut self.running else { return false };
        if let Some(c) = &mut r.clock {
            c.stop(now);
        }
        r.decider = None;
        if self.empty_since.is_some() {
            // Without anybody here, nothing happens, and then the time begins anew.
            r.beside = None;
            return false;
        }
        r.beside.get_or_insert(now);
        let due = (0..self.seats.len()).find(|s| self.keeps_deck_at(*s).is_some_and(|t| t <= now));
        let Some(seat) = due else { return false };
        let done = self.act(seat, Act::Sideboard(None)).is_ok();
        if !done && self.running.is_some() {
            self.lose_game("the next game could not begin");
        }
        done
    }

    /// Lets the game go on until a person has to decide, or a bot has to wait.
    fn go_on(&mut self) {
        if self.phase != Phase::Playing {
            return;
        }
        for _ in 0..AT_ONCE {
            if let Some(seat) = self.left_but_playing() {
                if self.act(seat, Act::Concede).is_ok() {
                    continue;
                }
            }
            let Some(r) = &mut self.running else { return };
            let Some(seat) = r.play.waiting_for().map(|p| p.0 as usize) else {
                return self.finish();
            };
            if r.is_sideboarding(seat) {
                match self.keep_decks() {
                    true => continue,
                    false => return,
                }
            }
            if r.new_game() {
                self.stop_skipping();
                // So that a crash never leads back into the game before.
                self.save_at = Some(self.now);
                continue;
            }
            let now = self.now;
            r.now_decides(seat, now);
            if self.empty_since.is_some() {
                // Without anybody here, the game stands still.
                if let Some(c) = &mut r.clock {
                    c.stop(now);
                }
                return;
            }
            let revision = r.play.revision();
            let new = r.asked != Some(revision);
            let bot = self.bot_for(seat).map(str::to_string);
            let Some(r) = &mut self.running else { return };
            if let Some(bot) = bot {
                if let Some(c) = &mut r.clock {
                    c.stop(now);
                }
                if r.bot_at > now || !self.bot_moves(seat, &bot) {
                    return;
                }
                continue;
            }
            let answer = match &self.seats[seat] {
                Seat::Player(Player { prefs: Some(prefs), .. }) if new => r.automatic(seat, prefs),
                _ => None,
            };
            if let Some(option) = answer {
                r.asked = Some(revision);
                if self.act(seat, Act::Choose(option)).is_ok() {
                    continue;
                }
                return;
            }
            r.asked = Some(revision);
            let Some(c) = &mut r.clock else { return };
            c.run(seat, now);
            if c.ends().is_some_and(|end| end > now) {
                return;
            }
            c.stop(now);
            if !c.counted {
                c.counted = true;
                c.late[seat] += 1;
                if c.late[seat] >= LATE {
                    c.late[seat] = 0;
                    self.player(seat).stand_in = Some(rules_bots::NAMES[0].into());
                    self.show();
                }
            }
            // Nobody finds that they cast something which they never chose.
            let nothing = self.running.as_ref().and_then(Running::says_nothing);
            let said = nothing.is_some_and(|option| self.act(seat, Act::Choose(option)).is_ok());
            if !said && !self.bot_moves(seat, rules_bots::NAMES[0]) {
                return;
            }
        }
        self.busy = true;
    }

    /// Returns whether the game goes on.
    fn bot_moves(&mut self, seat: usize, bot: &str) -> bool {
        let Some(r) = &mut self.running else { return false };
        let moved = r.bot_moves(&self.cards, seat, bot, &mut self.random);
        if let Ok(visible) = moved {
            r.bot_at = self.now + if visible { self.options.pace_ms } else { 0 };
        }
        self.settle(moved.map(|_| ())).is_ok()
    }

    fn finish(&mut self) {
        self.phase = Phase::Over;
        if let Some(c) = self.running.as_mut().and_then(|r| r.clock.as_mut()) {
            c.stop(self.now);
        }
        for s in &mut self.seats {
            match s {
                Seat::Player(p) if p.left => *s = Seat::Free,
                Seat::Player(p) => (p.ready, p.stand_in) = (false, None),
                _ => {}
            }
        }
        if self.options.seats > self.seats.len() {
            self.seats.resize_with(self.options.seats, || Seat::Free);
        }
        self.save_at = Some(self.now);
        self.show_game();
        self.show();
    }

    fn set_stand_in(&mut self, seat: usize, at: usize, bot: Option<String>) -> Outcome {
        self.must_play()?;
        if let Some(bot) = &bot {
            must_be_bot(bot)?;
        }
        let waits = self.running.as_ref().is_some_and(|r| {
            let decides = r.decider.filter(|(s, _)| *s == at).map(|(_, since)| since);
            let since = decides.or(r.beside.filter(|_| r.is_sideboarding(at)));
            since.is_some_and(|t| t + PATIENCE <= self.now)
        });
        let own = at == seat;
        if !own {
            self.must_host(seat)?;
        }
        let player = match self.seats.get_mut(at) {
            Some(Seat::Player(p)) if !p.left => p,
            _ => return fail(ErrorCode::NoSeat, "nobody sits there"),
        };
        if !own && bot.is_some() && player.link.is_some() && !waits {
            return fail(
                ErrorCode::BadRequest,
                format!("{} is here; wait a little longer", player.name),
            );
        }
        player.stand_in = bot;
        if let Some(r) = &mut self.running {
            if let Some(c) = &mut r.clock {
                c.late[at] = 0;
            }
        }
        self.show();
        Ok(())
    }

    // ---- Talking ----

    fn say(&mut self, seat: usize, text: &str) -> Outcome {
        let Some(text) = clean(text, MAX_TEXT) else {
            return fail(ErrorCode::BadRequest, "there is no text");
        };
        let now = self.now;
        self.player(seat).chat.take(CHAT_LINES, now, 1.0)?;
        let name = self.player(seat).name.clone();
        self.said += 1;
        let number = self.said;
        let said = Message::Said {
            seat,
            name,
            text,
            number,
        };
        let text = said.to_json();
        self.chat.push_back(text.clone());
        if self.chat.len() > CHAT {
            self.chat.pop_front();
        }
        self.tell_everybody(text);
        Ok(())
    }

    /// Nobody gets it later: a feeling is for the moment.
    fn emote(&mut self, seat: usize, emote: String) -> Outcome {
        if !is_emote(&emote) {
            return fail(
                ErrorCode::BadRequest,
                format!("an emote has 1 to {MAX_EMOTE} small letters or _"),
            );
        }
        let now = self.now;
        self.player(seat).emotes.take(EMOTES, now, 1.0)?;
        self.tell_everybody(Message::Emoted { seat, emote }.to_json());
        Ok(())
    }

    fn tell_everybody(&mut self, text: String) {
        for conn in self.links().map(|(_, l)| l.conn).collect::<Vec<_>>() {
            self.out.push(Output::Send {
                conn,
                text: text.clone(),
            });
        }
    }

    /// Returns whether that is new.
    fn speaks(&mut self, seat: usize, level: f32) -> bool {
        let now = self.now;
        let level = if level.is_finite() { level.clamp(0.0, 1.0) } else { 0.0 };
        let level = (level * 100.0).round() / 100.0;
        let voice = &mut self.player(seat).voice;
        let same = voice.0 == level;
        *voice = (level, now);
        if same {
            return false;
        }
        for (i, link) in self.links() {
            if i != seat {
                link.voices[seat] = true;
            }
        }
        true
    }

    fn silence(&mut self, seat: usize) {
        self.speaks(seat, 0.0);
    }

    fn fall_silent(&mut self) {
        for seat in 0..self.seats.len() {
            if matches!(&self.seats[seat], Seat::Player(p) if p.voice.0 > 0.0 && p.voice.1 + SILENCE <= self.now) {
                self.silence(seat);
            }
        }
    }

    /// A new key. A program with the old one has to go.
    fn new_ears(&mut self, seat: usize) -> Outcome {
        self.must_host(seat)?;
        if let Some(conn) = self.ears.take().and_then(|e| e.conn) {
            self.close(conn, Goodbye::Removed, "the host asked for a new key");
        }
        let key = self.secret();
        self.ears = Some(Ears {
            key: hash(&key),
            conn: None,
            idle: true,
            room: true,
        });
        if let Some(conn) = self.player(seat).link.as_ref().map(|l| l.conn) {
            self.send(conn, &Message::VoiceKey { key });
        }
        Ok(())
    }

    fn attach(&mut self, conn: Conn, key: &str) -> Outcome {
        let hashed = hash(key);
        let Some(ears) = self.ears.as_mut().filter(|e| e.key == hashed) else {
            return fail(
                ErrorCode::Token,
                "this key fits no voice here; the host may have asked for a new one",
            );
        };
        let old = ears.conn.replace(conn);
        (ears.idle, ears.room) = (true, true);
        if let Some(old) = old {
            self.close(old, Goodbye::TakenOver, "a new connection with the same key came");
        }
        self.out.push(Output::Entered { conn });
        Ok(())
    }

    fn request_of_ears(&mut self, conn: Conn, id: Option<Id>, request: Request) {
        if self.ears.as_ref().is_none_or(|e| e.conn != Some(conn)) {
            return;
        }
        let done = match request {
            Request::Voice {
                seat: Some(seat),
                level,
            } => {
                if matches!(self.seats.get(seat), Some(Seat::Player(p)) if !p.left) {
                    let new = self.speaks(seat, level);
                    // They do not measure it themselves, so they get to know, too.
                    if let Seat::Player(Player { link: Some(link), .. }) = &mut self.seats[seat] {
                        link.voices[seat] |= new;
                    }
                    Ok(())
                } else {
                    fail(ErrorCode::NoSeat, "nobody sits there")
                }
            }
            Request::Ping {} | Request::Leave {} => Ok(()),
            _ => fail(ErrorCode::BadRequest, "you can only tell who speaks"),
        };
        self.answer(conn, id, done);
        if request == (Request::Leave {}) {
            self.unplug_ears(conn);
            self.close(conn, Goodbye::Left, "you left the room");
        }
        self.tick(self.now);
    }

    fn unplug_ears(&mut self, conn: Conn) {
        if let Some(e) = self.ears.as_mut().filter(|e| e.conn == Some(conn)) {
            e.conn = None;
        }
    }

    fn signal(&mut self, seat: usize, to: usize, data: serde_json::Value) -> Outcome {
        let size = data.to_string().len();
        if size > MAX_SIGNAL {
            return fail(ErrorCode::BadRequest, format!("data has at most {MAX_SIGNAL} bytes"));
        }
        let conn = self.links().find(|(i, _)| *i == to && to != seat).map(|(_, l)| l.conn);
        let Some(conn) = conn else {
            return fail(ErrorCode::NoSeat, "nobody is connected there");
        };
        let now = self.now;
        self.player(seat).signals.take(SIGNAL_BYTES, now, size as f64)?;
        self.send(conn, &Message::Signal { from: seat, data });
        Ok(())
    }

    // ---- What clients can ask for ----

    fn send_record(&mut self, seat: usize) -> Outcome {
        if self.phase == Phase::Playing {
            return fail(
                ErrorCode::BadRequest,
                "the record holds all hidden cards, so you get it after the game",
            );
        }
        let game = self.game;
        let player = self.player(seat);
        let (was_there, conn) = (player.played == game, player.link.as_ref().map(|l| l.conn));
        let record = self.running.as_ref().filter(|_| was_there).and_then(Running::record);
        let (Some(record), Some(conn)) = (record, conn) else {
            return fail(ErrorCode::BadRequest, "there is no game of yours to send");
        };
        self.send(
            conn,
            &Message::Record {
                record: Box::new(record),
            },
        );
        Ok(())
    }

    fn send_cards(&mut self, seat: usize, numbers: Vec<u32>) -> Outcome {
        if numbers.len() > MAX_CARDS {
            return fail(
                ErrorCode::BadRequest,
                format!("ask for at most {MAX_CARDS} cards at once"),
            );
        }
        let db = &self.cards.db;
        let mut cards = BTreeMap::new();
        for n in numbers {
            // The highest bits say which side is up. The definition has all sides.
            let front = n & 0x0fff_ffff;
            if (front as usize) < db.len() {
                if let Ok(def) = db.read(rules_core::CardId(front)) {
                    cards.insert(n, serde_json::to_value(&**def).unwrap_or_default());
                }
            }
        }
        self.tell(seat, &Message::Cards { cards })
    }

    // ---- Sending ----

    fn send(&mut self, conn: Conn, message: &Message) {
        let text = message.to_json();
        self.out.push(Output::Send { conn, text });
    }

    /// Only this player hears it, if they are connected.
    fn tell(&mut self, seat: usize, message: &Message) -> Outcome {
        if let Some(conn) = self.player(seat).link.as_ref().map(|l| l.conn) {
            self.send(conn, message);
        }
        Ok(())
    }

    fn answer(&mut self, conn: Conn, id: Option<Id>, done: Outcome) {
        let notes = std::mem::take(&mut self.notes);
        match (done, id) {
            (Ok(()), Some(id)) => self.send(conn, &Message::Done { id, notes }),
            (Ok(()), None) => {}
            (Err(e), id) => self.send(conn, &Message::Error(e.with_id(id))),
        }
    }

    fn close(&mut self, conn: Conn, code: Goodbye, message: &str) {
        let message = message.to_string();
        self.out.push(Output::Close { conn, code, message });
    }

    /// The room changed: everybody gets to know, and it is worth saving.
    fn show(&mut self) {
        for (_, link) in self.links() {
            link.room = true;
        }
        if let Some(e) = &mut self.ears {
            e.room = true;
        }
        self.save_soon();
    }

    fn show_game(&mut self) {
        for (_, link) in self.links() {
            link.game = true;
        }
        self.save_soon();
    }

    fn save_soon(&mut self) {
        self.save_at.get_or_insert(self.now.max(self.saved_at + SAVE_EVERY));
    }

    fn view(&self, you: Option<usize>) -> RoomView {
        let deck = |d: &OwnDeck| DeckView {
            name: d.name.clone(),
            cards: Deck::count(&d.deck.main) + d.deck.commanders.len() as u64,
        };
        let seats = self.seats.iter().map(|s| match s {
            Seat::Free => SeatView::Free,
            Seat::Bot {
                name,
                figure,
                bot,
                deck: d,
            } => SeatView::Bot {
                name: name.clone(),
                figure: figure.clone(),
                bot: bot.clone(),
                deck: Some(deck(d)),
            },
            Seat::Player(p) => SeatView::Player {
                name: p.name.clone(),
                figure: p.figure.clone(),
                connected: p.link.is_some(),
                ready: p.ready,
                deck: p.deck.as_ref().map(deck),
                stand_in: p.stand_in.clone(),
                left: p.left,
            },
        });
        RoomView {
            room: self.code.clone(),
            phase: self.phase,
            game: self.game,
            host: self.host,
            you,
            options: self.options.clone(),
            seats: seats.collect(),
        }
    }

    /// Sends what is new to everybody whose last batch has left.
    fn flush(&mut self) {
        let mut lost = None;
        for seat in 0..self.seats.len() {
            let played = matches!(&self.seats[seat], Seat::Player(p) if p.played == self.game);
            let Seat::Player(Player { link: Some(link), .. }) = &mut self.seats[seat] else {
                continue;
            };
            if !link.idle || !(link.room || link.game || link.voices.contains(&true)) {
                continue;
            }
            let conn = link.conn;
            let (room, game, mut seen) = (link.room, link.game, link.seen);
            let voices = std::mem::take(&mut link.voices);
            (link.room, link.game) = (false, false);
            let before = self.out.len();
            if room {
                self.send(conn, &Message::Room(self.view(Some(seat))));
            }
            for (i, _) in voices.iter().enumerate().filter(|(_, changed)| **changed) {
                let level = match self.seats.get(i) {
                    Some(Seat::Player(p)) => p.voice.0,
                    _ => 0.0,
                };
                self.send(conn, &Message::Voice { seat: i, level });
            }
            if let Some(r) = self.running.as_ref().filter(|_| game && played) {
                match r.update(seat, seen) {
                    Ok(update) => {
                        seen = update.seen;
                        let text = Message::Update(Box::new(GameView {
                            game: self.game,
                            clock: r.clock_view(self.now, SIDEBOARDING),
                            update,
                        }))
                        .to_json();
                        if text.len() > MAX_UPDATE {
                            lost = Some("it has grown too large");
                        } else {
                            self.out.push(Output::Send { conn, text });
                        }
                    }
                    Err(Trouble::Lost(why)) => lost = Some(why),
                    Err(Trouble::Refused(_)) => {}
                }
            }
            if let Seat::Player(Player { link: Some(link), .. }) = &mut self.seats[seat] {
                link.seen = seen;
                if self.out.len() > before {
                    link.idle = false;
                    self.out.push(Output::Flush { conn });
                }
            }
        }
        if let Some(Ears {
            conn: Some(conn),
            idle: idle @ true,
            room: room @ true,
            ..
        }) = &mut self.ears
        {
            let conn = *conn;
            (*idle, *room) = (false, false);
            self.send(conn, &Message::Room(self.view(None)));
            self.out.push(Output::Flush { conn });
        }
        if let Some(why) = lost.filter(|_| self.phase == Phase::Playing) {
            self.lose_game(why);
            self.busy = true;
        }
    }

    // ---- The end ----

    fn say_goodbye(&mut self, code: Goodbye, message: &str) {
        for conn in self.links().map(|(_, l)| l.conn).collect::<Vec<_>>() {
            self.close(conn, code, message);
        }
        if let Some(conn) = self.ears.take().and_then(|e| e.conn) {
            self.close(conn, code, message);
        }
    }

    fn end(&mut self, forget: bool) {
        self.ended = true;
        self.out.push(Output::End { forget });
    }

    fn save(&mut self) {
        self.save_at = None;
        self.saved_at = self.now;
        let own = |d: &OwnDeck| SavedDeck {
            name: d.name.clone(),
            deck: d.deck.clone(),
        };
        let seats = self.seats.iter().map(|s| match s {
            Seat::Free => SavedSeat::Free,
            Seat::Bot {
                name,
                figure,
                bot,
                deck,
            } => SavedSeat::Bot {
                name: name.clone(),
                figure: figure.clone(),
                bot: bot.clone(),
                deck: own(deck),
            },
            Seat::Player(p) => SavedSeat::Player {
                name: p.name.clone(),
                figure: p.figure.clone(),
                token: p.token.clone(),
                deck: p.deck.as_ref().map(own),
                ready: p.ready,
                stand_in: p.stand_in.clone(),
                prefs: p.prefs.as_deref().cloned(),
                played: p.played,
                left: p.left,
            },
        });
        let clock = self.running.as_ref().and_then(|r| r.clock.as_ref());
        let saved = Saved {
            version: VERSION,
            room: self.code.clone(),
            phase: self.phase,
            game: self.game,
            host: self.host,
            options: self.options.clone(),
            seats: seats.collect(),
            record: self.running.as_ref().and_then(Running::record),
            said: self.said,
            reserve: clock.map(|c| c.view(self.now).reserve_ms),
        };
        // A room that cannot be written down goes on without.
        if saved.record.is_none() && self.running.is_some() {
            return;
        }
        if let Ok(text) = serde_json::to_string(&saved) {
            self.out.push(Output::Save { text });
        }
    }
}

fn figure(typed: Option<String>) -> Option<String> {
    clean(&typed?, MAX_FIGURE)
}

fn must_be_bot(name: &str) -> Outcome {
    match rules_bots::NAMES.contains(&name) {
        true => Ok(()),
        false => fail(ErrorCode::BadRequest, "there is no such bot"),
    }
}
