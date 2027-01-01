use crate::auto::{acts, automatic, way, Way};
use crate::decks::read_deck;
use crate::game::{number, Act, Clock, Running, Trouble};
use crate::save::{SavedDeck, SavedSeat, VERSION};
use crate::*;
use rules_formats::{builtin, Deck, DeckRules, Format};
use rules_session::Seat as EngineSeat;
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
/// Whoever does not say anything new about their voice is silent after this time.
const SILENCE: u64 = 1_000;
const SAVE_EVERY: u64 = 15_000;
/// Chat lines that somebody gets who comes back.
const CHAT: usize = 30;
/// How often in a row somebody can run out of time before a bot takes over.
const LATE: u8 = 3;
/// Decisions in one go, before messages are looked at again.
const AT_ONCE: usize = 50;
/// A game that takes more than this to describe is not fun any more.
const MAX_UPDATE: usize = 16 * 1024 * 1024;
const MAX_SIGNAL: usize = 16 * 1024;

pub struct Room {
    cards: Cards,
    formats: Vec<DeckRules>,
    random: Random,
    code: String,
    options: Options,
    phase: Phase,
    game: u32,
    host: usize,
    seats: Vec<Seat>,
    running: Option<Running>,
    chat: VecDeque<String>,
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
    Bot { name: String, bot: String, deck: OwnDeck },
}

#[derive(Clone)]
struct OwnDeck {
    name: String,
    deck: Deck,
}

struct Player {
    name: String,
    token: String,
    link: Option<Link>,
    away_since: u64,
    deck: Option<OwnDeck>,
    ready: bool,
    stand_in: Option<String>,
    prefs: Option<Prefs>,
    /// The last game that they played in.
    played: u32,
    /// They gave up their seat, but the game still has it.
    left: bool,
    /// How loud they speak, and since when.
    voice: (f32, u64),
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
        name: &str,
        options: Options,
    ) -> Result<Room, Failure> {
        let mut room = Room {
            cards,
            formats: builtin(),
            random,
            code,
            options: Options::default(),
            phase: Phase::Lobby,
            game: 0,
            host: 0,
            seats: vec![],
            running: None,
            chat: VecDeque::new(),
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
        room.sit_down(conn, name, 0)?;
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
            SavedSeat::Bot { name, bot, deck } => Seat::Bot {
                name,
                bot,
                deck: own(deck),
            },
            SavedSeat::Player {
                name,
                token,
                deck,
                ready,
                stand_in,
                prefs,
                played,
                left,
            } => Seat::Player(Player {
                name,
                token,
                link: None,
                away_since: now,
                deck: deck.map(own),
                ready,
                stand_in,
                prefs,
                played,
                left,
                voice: (0.0, now),
            }),
        };
        let mut room = Room {
            cards,
            formats: builtin(),
            random,
            code: saved.room,
            options: saved.options,
            phase: saved.phase,
            game: saved.game,
            host: saved.host,
            seats: saved.seats.into_iter().map(seat).collect(),
            running,
            chat: VecDeque::new(),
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
            r.clock = Some(Clock::new(c.free_s, left));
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
                    Entry::Join { name } => self.join(conn, &name),
                    Entry::Resume { token, seen } => self.resume(conn, &token, seen),
                };
                let refused = done.is_err();
                self.answer(conn, id, done);
                if refused {
                    self.out.push(Output::Refused { conn });
                }
            }
            Input::Request { conn, id, request } => {
                // A request can still be on its way when the seat is gone.
                let Some(seat) = self.seat_of(conn) else { return };
                let leaves = request == Request::Leave {};
                let done = self.request(seat, request);
                self.answer(conn, id, done);
                if leaves {
                    self.leave(seat);
                }
            }
            Input::Sent { conn } => {
                if let Some(link) = self.link_of(conn) {
                    link.idle = true;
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
            return self.end(true);
        }
        if self.save_at.is_some_and(|t| t <= self.now) {
            self.save();
        }
        if self.empty_since.is_some_and(|t| t + EMPTY <= self.now) {
            self.save();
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

    fn sit_down(&mut self, conn: Conn, name: &str, seat: usize) -> Outcome {
        let Some(name) = clean_name(name) else {
            return fail(ErrorCode::BadRequest, "you need a name");
        };
        let mut bytes = [0; 16];
        (self.random)(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.seats[seat] = Seat::Player(Player {
            name: self.unused(name),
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
        });
        self.connect(conn, seat, token, 0);
        Ok(())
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

    fn join(&mut self, conn: Conn, name: &str) -> Outcome {
        if self.phase == Phase::Playing {
            return fail(ErrorCode::NoSeat, "the game has already started");
        }
        if self.options.locked {
            return fail(ErrorCode::NoSeat, "the host has locked the room");
        }
        match self.seats.iter().position(|s| matches!(s, Seat::Free)) {
            Some(seat) => self.sit_down(conn, name, seat),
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
        let Some(seat) = self.seat_of(conn) else { return };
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
            let _ = self.act(seat, Act::Concede);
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

    fn request(&mut self, seat: usize, request: Request) -> Outcome {
        match request {
            Request::Hello { .. } | Request::Create { .. } | Request::Join { .. } | Request::Resume { .. } => {
                fail(ErrorCode::BadRequest, "you have a seat already; leave it first")
            }
            Request::Ping {} | Request::Leave {} => Ok(()),
            Request::Deck { list, name } => self.set_deck(seat, &list, &name),
            Request::Ready { ready } => self.set_ready(seat, ready),
            Request::Options { options } => self.set_options(seat, options),
            Request::Bot {
                seat: at,
                bot,
                list,
                name,
            } => self.set_bot(seat, at, bot, &list, name),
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
            Request::Concede {} => {
                self.must_play()?;
                self.act(seat, Act::Concede)
            }
            Request::Look { seen } => {
                if let Some(link) = &mut self.player(seat).link {
                    (link.game, link.room, link.seen) = (true, true, seen);
                }
                Ok(())
            }
            Request::Prefs(prefs) => {
                self.player(seat).prefs = Some(prefs);
                self.save_soon();
                Ok(())
            }
            Request::StandIn { seat: at, bot } => self.set_stand_in(seat, at, bot),
            Request::Say { text } => self.say(seat, &text),
            Request::Voice { level } => {
                let level = if level.is_finite() { level.clamp(0.0, 1.0) } else { 0.0 };
                self.speaks(seat, (level * 100.0).round() / 100.0);
                Ok(())
            }
            Request::Signal { to, data } => self.signal(seat, to, data),
            Request::Record {} => self.send_record(seat),
            Request::Cards { cards } => self.send_cards(seat, cards),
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
        let found = self.formats.iter().find(|f| f.id() == id);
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
        options.seats = options.seats.clamp(least.max(2), most.min(MAX_SEATS));
        Ok(options)
    }

    fn set_options(&mut self, seat: usize, options: Options) -> Outcome {
        self.must_host(seat)?;
        self.must_wait()?;
        let options = self.checked(options)?;
        let taken = self.seats.iter().filter(|s| !matches!(s, Seat::Free)).count();
        if options.seats < taken {
            return fail(ErrorCode::BadRequest, format!("{taken} seats are taken"));
        }
        while self.seats.len() > options.seats {
            let last = self.seats.iter().rposition(|s| matches!(s, Seat::Free));
            self.take_out(last.expect("fewer are taken than there are"));
        }
        self.seats.resize_with(options.seats, || Seat::Free);
        if (&options.format, &options.clock) != (&self.options.format, &self.options.clock) {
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
        let format = self.format(&self.options.format)?;
        let problems = format.check(deck, &self.cards.db);
        let Some(first) = problems.first() else { return Ok(()) };
        let more = match problems.len() {
            1 => String::new(),
            n => format!(" (and {} more)", n - 1),
        };
        Err(Failure {
            message: format!("{}{more}", first.message),
            problems: problems.into_iter().take(50).collect(),
            ..Failure::new(ErrorCode::Deck, "")
        })
    }

    fn set_deck(&mut self, seat: usize, list: &str, name: &str) -> Outcome {
        self.must_wait()?;
        let deck = read_deck(list, &self.cards)?;
        self.check(&deck)?;
        let name = clean(name, 40).unwrap_or_default();
        let player = self.player(seat);
        player.deck = Some(OwnDeck { name, deck });
        player.ready = false;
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

    fn set_bot(&mut self, seat: usize, at: usize, bot: String, list: &str, name: Option<String>) -> Outcome {
        self.must_host(seat)?;
        self.must_wait()?;
        must_be_bot(&bot)?;
        let old = match self.seats.get(at) {
            Some(Seat::Free) => None,
            Some(Seat::Bot { name, .. }) => Some(name.clone()),
            Some(Seat::Player(_)) => return fail(ErrorCode::NoSeat, "somebody sits there"),
            None => return fail(ErrorCode::NoSeat, "there is no such seat"),
        };
        let deck = read_deck(list, &self.cards)?;
        self.check(&deck)?;
        self.seats[at] = Seat::Free;
        let name = name
            .and_then(|n| clean_name(&n))
            .or(old)
            .unwrap_or_else(|| "Bot".into());
        self.seats[at] = Seat::Bot {
            name: self.unused(name),
            bot,
            deck: OwnDeck {
                name: String::new(),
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
                Seat::Bot { name, bot, deck } => (name, deck, Some(bot.clone())),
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
        let mut running = Running::start(&self.cards, &format, seats, number(&mut self.random))?;
        running.clock = self
            .options
            .clock
            .as_ref()
            .map(|c| Clock::new(c.free_s, vec![c.reserve_s * 1000; count]));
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
        self.save_at = Some(self.now);
        self.show_game();
        self.show();
        Ok(())
    }

    // ---- The game ----

    fn must_be_current(&self, revision: usize, game: Option<u32>) -> Outcome {
        self.must_play()?;
        let now = self.running.as_ref().map_or(0, |r| r.session.revision());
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
        let game = r.session.game();
        let chosen = game.decision().filter(|d| d.player.0 as usize == seat);
        let chosen = chosen.and_then(|d| Some((d, d.options.get(option)?)));
        let prefs = self.players_prefs(seat);
        let ends = prefs.is_some_and(|p| way(game, &p.skip) == Way::There) || chosen.is_some_and(|(d, c)| acts(d, c));
        self.act(seat, Act::Choose(option))?;
        if ends {
            if let Some(p) = &mut self.player(seat).prefs {
                p.skip = None;
            }
        }
        if let Some(c) = self.running.as_mut().and_then(|r| r.clock.as_mut()) {
            c.late[seat] = 0;
        }
        Ok(())
    }

    fn players_prefs(&self, seat: usize) -> Option<&Prefs> {
        match &self.seats[seat] {
            Seat::Player(p) => p.prefs.as_ref(),
            _ => None,
        }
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

    /// Lets the game go on until a person has to decide, or a bot has to wait.
    fn go_on(&mut self) {
        if self.phase != Phase::Playing {
            return;
        }
        for _ in 0..AT_ONCE {
            let Some(r) = &mut self.running else { return };
            let Some(seat) = r.session.waiting_for().map(|p| p.0 as usize) else {
                return self.finish();
            };
            let now = self.now;
            r.now_decides(seat, now);
            if self.empty_since.is_some() {
                // Without anybody here, the game stands still.
                if let Some(c) = &mut r.clock {
                    c.stop(now);
                }
                return;
            }
            let revision = r.session.revision();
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
                Seat::Player(p) if new => p
                    .prefs
                    .as_ref()
                    .and_then(|p| automatic(r.session.game(), rules_core::PlayerId(seat as u8), p)),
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
            if !self.bot_moves(seat, rules_bots::NAMES[0]) {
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
        let waits = self.running.as_ref().and_then(|r| r.decider);
        let waits = waits.is_some_and(|(s, since)| s == at && since + PATIENCE <= self.now);
        let own = at == seat;
        if !own {
            self.must_host(seat)?;
        }
        let player = match self.seats.get_mut(at) {
            Some(Seat::Player(p)) if !p.left => p,
            _ => return fail(ErrorCode::NoSeat, "nobody sits there"),
        };
        if !own && player.link.is_some() && !waits {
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
        let name = self.player(seat).name.clone();
        let text = Message::Said { seat, name, text }.to_json();
        self.chat.push_back(text.clone());
        if self.chat.len() > CHAT {
            self.chat.pop_front();
        }
        for conn in self.links().map(|(_, l)| l.conn).collect::<Vec<_>>() {
            self.out.push(Output::Send {
                conn,
                text: text.clone(),
            });
        }
        Ok(())
    }

    fn speaks(&mut self, seat: usize, level: f32) {
        let now = self.now;
        let voice = &mut self.player(seat).voice;
        let same = voice.0 == level;
        *voice = (level, now);
        if same {
            return;
        }
        for (i, link) in self.links() {
            if i != seat {
                link.voices[seat] = true;
            }
        }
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

    fn signal(&mut self, seat: usize, to: usize, data: serde_json::Value) -> Outcome {
        if data.to_string().len() > MAX_SIGNAL {
            return fail(ErrorCode::BadRequest, format!("data has at most {MAX_SIGNAL} bytes"));
        }
        let conn = self.links().find(|(i, _)| *i == to && to != seat).map(|(_, l)| l.conn);
        let Some(conn) = conn else {
            return fail(ErrorCode::NoSeat, "nobody is connected there");
        };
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
        if let Some(conn) = self.player(seat).link.as_ref().map(|l| l.conn) {
            self.send(conn, &Message::Cards { cards });
        }
        Ok(())
    }

    // ---- Sending ----

    fn send(&mut self, conn: Conn, message: &Message) {
        let text = message.to_json();
        self.out.push(Output::Send { conn, text });
    }

    fn answer(&mut self, conn: Conn, id: Option<Id>, done: Outcome) {
        match (done, id) {
            (Ok(()), Some(id)) => self.send(conn, &Message::Done { id }),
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

    fn view(&self, you: usize) -> RoomView {
        let deck = |d: &OwnDeck| DeckView {
            name: d.name.clone(),
            cards: Deck::count(&d.deck.main) + d.deck.commanders.len() as u64,
        };
        let seats = self.seats.iter().map(|s| match s {
            Seat::Free => SeatView::Free,
            Seat::Bot { name, bot, deck: d } => SeatView::Bot {
                name: name.clone(),
                bot: bot.clone(),
                deck: Some(deck(d)),
            },
            Seat::Player(p) => SeatView::Player {
                name: p.name.clone(),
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
                self.send(conn, &Message::Room(self.view(seat)));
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
                            clock: r.clock.as_ref().map(|c| c.view(self.now)),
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
            Seat::Bot { name, bot, deck } => SavedSeat::Bot {
                name: name.clone(),
                bot: bot.clone(),
                deck: own(deck),
            },
            Seat::Player(p) => SavedSeat::Player {
                name: p.name.clone(),
                token: p.token.clone(),
                deck: p.deck.as_ref().map(own),
                ready: p.ready,
                stand_in: p.stand_in.clone(),
                prefs: p.prefs.clone(),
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

fn must_be_bot(name: &str) -> Outcome {
    match rules_bots::NAMES.contains(&name) {
        true => Ok(()),
        false => fail(ErrorCode::BadRequest, "there is no such bot"),
    }
}
