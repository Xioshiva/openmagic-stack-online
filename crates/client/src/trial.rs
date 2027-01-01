//! Tries a server out: whole games between people, bots and bad networks, with
//! attempts to cheat in between, all over real connections. After each game
//! its record is played again here, to see that everybody got the true picture
//! of it and nothing else.

use crate::*;
use rules_core::CardDb;
use rules_session::{Record, Session};
use std::sync::mpsc::channel;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Trial {
    pub url: String,
    pub key: Option<String>,
    pub games: usize,
    /// Each with a connection of their own.
    pub people: usize,
    /// Computer players of the server.
    pub bots: usize,
    pub format: String,
    /// Dealt out in turn.
    pub decks: Vec<String>,
    /// After so many own decisions, a player lets a bot of the server go on.
    pub moves: usize,
    /// Of a thousand updates, how many are followed by a lost connection.
    pub losses: usize,
    /// The same for attempts to cheat.
    pub cheats: usize,
    pub seed: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub games: usize,
    pub decisions: usize,
    pub updates: usize,
    pub losses: usize,
    pub cheats: usize,
    /// Pictures of a game that were compared with its record.
    pub compared: usize,
    pub megabytes: f64,
    /// The longest wait for an answer.
    pub slowest: Duration,
}

impl Report {
    fn add(&mut self, o: Report) {
        self.games += o.games;
        self.decisions += o.decisions;
        self.updates += o.updates;
        self.losses += o.losses;
        self.cheats += o.cheats;
        self.compared += o.compared;
        self.megabytes += o.megabytes;
        self.slowest = self.slowest.max(o.slowest);
    }
}

/// Numbers that look random, the same ones for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.roll() % n.max(1) as u64) as usize
    }
    fn of_thousand(&mut self, n: usize) -> bool {
        self.below(1000) < n
    }
}

/// What one player remembers of a game.
#[derive(Default)]
struct Memory {
    log: Vec<Line>,
    pictures: Vec<(usize, PlayerView)>,
}

type Played = Result<(Client, Memory, Report), String>;

/// Plays the games one after another. The first thing that is not as it should
/// be is the error.
pub fn run(trial: &Trial, db: &Arc<CardDb>) -> Result<Report, String> {
    let mut report = Report::default();
    for game in 0..trial.games {
        let seed = trial.seed.wrapping_mul(1_000).wrapping_add(game as u64);
        report.add(one_game(trial, db, seed).map_err(|e| format!("game {} (seed {seed}): {e}", game + 1))?);
    }
    Ok(report)
}

fn one_game(trial: &Trial, db: &Arc<CardDb>, seed: u64) -> Result<Report, String> {
    let words = |e: Error| e.to_string();
    let deck = |i: usize| trial.decks[i % trial.decks.len()].clone();
    let mut host = Client::connect(&trial.url, trial.key.clone()).map_err(words)?;
    let options = Options {
        format: trial.format.clone(),
        seats: trial.people + trial.bots,
        pace_ms: 0,
        ..Options::default()
    };
    let room = host.create("Player 1", options).map_err(words)?;
    let mut people = vec![host];
    for n in 2..=trial.people {
        let mut c = Client::connect(&trial.url, None).map_err(words)?;
        c.join(&room, &format!("Player {n}")).map_err(words)?;
        people.push(c);
    }
    for (i, c) in people.iter_mut().enumerate() {
        let (list, name) = (deck(i), String::new());
        c.ask(Request::Deck { list, name }).map_err(words)?;
        c.ask(Request::Ready { ready: true }).map_err(words)?;
    }
    for seat in trial.people..trial.people + trial.bots {
        let bot = Request::Bot {
            seat,
            bot: "rules".into(),
            list: deck(seat),
            name: None,
            figure: None,
        };
        people[0].ask(bot).map_err(words)?;
    }
    people[0].ask(Request::Start {}).map_err(words)?;

    let (done, all_done) = channel();
    let count = people.len();
    for (i, client) in people.into_iter().enumerate() {
        let (trial, db, done) = (trial.clone(), db.clone(), done.clone());
        std::thread::spawn(move || {
            let player = Player::new(&trial, &db, client, i, seed);
            let _ = done.send((i, player.play()));
        });
    }
    let mut played: Vec<Option<(Client, Memory, Report)>> = (0..count).map(|_| None).collect();
    for _ in 0..count {
        let (i, result): (usize, Played) = all_done.recv().map_err(|e| e.to_string())?;
        played[i] = Some(result.map_err(|e| format!("player {}: {e}", i + 1))?);
    }
    let mut played: Vec<_> = played.into_iter().flatten().collect();

    let record = record(&mut played[0].0)?;
    let memories: Vec<&Memory> = played.iter().map(|p| &p.1).collect();
    let compared = compare(db, &record, &memories)?;
    let mut report = Report {
        games: 1,
        compared,
        ..Report::default()
    };
    for (mut client, _, r) in played {
        report.megabytes += client.received as f64 / 1e6;
        report.add(r);
        let _ = client.tell(Request::Leave {});
    }
    Ok(report)
}

fn record(client: &mut Client) -> Result<Record, String> {
    client.ask(Request::Record {}).map_err(|e| e.to_string())?;
    loop {
        match client.next(ANSWER).map_err(|e| e.to_string())? {
            Some(Event::Other(m)) if m.kind == "record" => {
                let record = m.body.get("record").cloned().unwrap_or_default();
                return serde_json::from_value(record).map_err(|e| e.to_string());
            }
            Some(_) => {}
            None => return Err("the record did not come".into()),
        }
    }
}

/// Plays the record again and looks at it from every seat. Returns how many
/// pictures were the same.
fn compare(db: &Arc<CardDb>, record: &Record, people: &[&Memory]) -> Result<usize, String> {
    let mut wanted: Vec<(usize, usize, &PlayerView)> = vec![];
    for (seat, m) in people.iter().enumerate() {
        wanted.extend(m.pictures.iter().map(|(revision, view)| (*revision, seat, view)));
    }
    wanted.sort_by_key(|w| w.0);
    let mut game = Session::from_record(
        db.clone(),
        &Record {
            actions: vec![],
            summary: None,
            ..record.clone()
        },
    )?;
    let mut actions = record.actions.iter();
    for (revision, seat, got) in &wanted {
        while game.revision() < *revision {
            use rules_session::Action;
            let action = actions.next().ok_or("the record is too short")?;
            let who = game.waiting_for();
            let done = match action {
                Action::Choose(option) => game.choose(who.ok_or("a move after the end")?, *option as usize),
                Action::TakeBack => game.take_back(who.ok_or("a move after the end")?),
                Action::Concede(p) => game.concede(*p),
            };
            done.map_err(|e| e.message)?;
        }
        let view = game.update(PlayerId(*seat as u8), usize::MAX).view;
        let there_and_back = serde_json::to_string(&view).and_then(|t| serde_json::from_str::<PlayerView>(&t));
        if there_and_back.map_err(|e| e.to_string())? != **got {
            return Err(format!(
                "player {} saw something else at revision {revision} than the record shows",
                seat + 1
            ));
        }
    }
    let whole = Session::from_record(db.clone(), record)?;
    for (seat, m) in people.iter().enumerate() {
        let texts = whole.update(PlayerId(seat as u8), 0).events.into_iter().map(|e| e.text);
        if !texts.eq(m.log.iter().map(|l| l.text.clone())) {
            return Err(format!("the log of player {} is not complete", seat + 1));
        }
    }
    Ok(wanted.len())
}

struct Player {
    client: Client,
    trial: Trial,
    brain: Box<dyn rules_bots::Agent>,
    dice: Dice,
    memory: Memory,
    report: Report,
    /// The last thing that came.
    revision: usize,
    moves: usize,
    troubles: usize,
    /// Something was allowed that is only right if the game had just ended.
    doubt: Option<String>,
}

impl Player {
    fn new(trial: &Trial, db: &Arc<CardDb>, client: Client, number: usize, seed: u64) -> Player {
        // One of them clicks at random, which leads to stranger games.
        let brain = if number == 1 { "random" } else { "rules" };
        let seed = seed ^ (number as u64) << 48;
        Player {
            client,
            trial: trial.clone(),
            brain: rules_bots::by_name(brain, db, seed).expect("there are these bots"),
            dice: Dice(seed),
            memory: Memory::default(),
            report: Report::default(),
            revision: 0,
            moves: 0,
            troubles: 0,
            doubt: None,
        }
    }

    fn play(mut self) -> Played {
        loop {
            let event = self.client.next(Duration::from_secs(90)).map_err(|e| e.to_string())?;
            let Some(event) = event else {
                return Err(format!(
                    "nothing happened for a long time at revision {}",
                    self.revision
                ));
            };
            match event {
                Event::Update(u) => {
                    if self.update(*u)? {
                        self.report.decisions =
                            self.revision * usize::from(self.client.seated.as_ref().is_some_and(|s| s.seat == 0));
                        return Ok((self.client, self.memory, self.report));
                    }
                }
                Event::Trouble(f) if self.troubles > 0 && f.code == ErrorCode::BadRequest => self.troubles -= 1,
                Event::Trouble(f) => return Err(format!("unexpected trouble: {}", f.message)),
                _ => {}
            }
        }
    }

    /// Returns whether the game is over.
    fn update(&mut self, u: GameUpdate) -> Result<bool, String> {
        self.report.updates += 1;
        self.revision = u.revision;
        self.memory.log.extend(u.events.iter().cloned());
        if self.memory.log.len() != u.seen {
            return Err(format!(
                "{} events came, and the server says {}",
                self.memory.log.len(),
                u.seen
            ));
        }
        let over = u.view.result.is_some();
        if over || self.dice.of_thousand(40) {
            self.memory.pictures.push((u.revision, u.view.clone()));
        }
        if over {
            return Ok(true);
        }
        if let Some(doubt) = self.doubt.take() {
            return Err(doubt);
        }
        if self.dice.of_thousand(self.trial.cheats) {
            self.cheat(&u)?;
        }
        if self.dice.of_thousand(self.trial.losses) {
            self.lose_connection()?;
            return Ok(false);
        }
        if let Some(d) = u.for_bots() {
            self.moves += 1;
            if self.moves > self.trial.moves {
                return self.step_back().map(|_| false);
            }
            let mut view = u.view;
            view.decision = Some(d.clone());
            let option = self.brain.choose(&view, &d).min(d.options.len() - 1);
            self.choose(u.game, u.revision, option)?;
        }
        Ok(false)
    }

    fn choose(&mut self, game: u32, revision: usize, option: usize) -> Result<(), String> {
        let start = Instant::now();
        let choose = |option| Request::Choose {
            revision,
            option,
            game: Some(game),
        };
        let answer = self.client.ask(choose(option));
        self.report.slowest = self.report.slowest.max(start.elapsed());
        match answer {
            Ok(()) => Ok(()),
            // Somebody else gave up meanwhile.
            Err(Error::Refused(f)) if matches!(f.code, ErrorCode::Stale | ErrorCode::GameOver) => Ok(()),
            Err(Error::Refused(f)) if f.code == ErrorCode::Broken && option > 0 => self.choose(game, revision, 0),
            Err(e) => Err(e.to_string()),
        }
    }

    fn step_back(&mut self) -> Result<(), String> {
        let seat = self.client.seated.as_ref().map_or(0, |s| s.seat);
        let bot = Some("rules".into());
        match self.client.ask(Request::StandIn { seat, bot }) {
            Err(Error::Refused(f)) if f.code != ErrorCode::GameOver => Err(f.message),
            Err(e @ (Error::Lost(_) | Error::Bye(..))) => Err(e.to_string()),
            _ => Ok(()),
        }
    }

    fn lose_connection(&mut self) -> Result<(), String> {
        self.report.losses += 1;
        if self.dice.below(3) > 0 {
            self.client.cut();
        }
        if self.dice.below(2) == 0 {
            std::thread::sleep(Duration::from_millis(self.dice.below(30) as u64));
        }
        self.client.come_back().map_err(|e| e.to_string())
    }

    /// Asks for something that nobody may do. It has to be refused.
    fn cheat(&mut self, u: &GameUpdate) -> Result<(), String> {
        use ErrorCode::*;
        self.report.cheats += 1;
        let revision = u.revision;
        let game = Some(u.game);
        let host = self.client.seated.as_ref().is_some_and(|s| s.seat == 0);
        let mine = u.decision.is_some();
        let choose = |revision, option| Request::Choose { revision, option, game };
        let (what, request, codes): (&str, Request, &[ErrorCode]) = match self.dice.below(9) {
            0 if !mine => (
                "another player's choice",
                choose(revision, 0),
                &[NotYourDecision, Stale, GameOver],
            ),
            0 | 1 => (
                "an option that is not there",
                choose(revision, 100_000),
                &[Illegal, NotYourDecision, Stale, GameOver],
            ),
            2 => (
                "an old revision",
                choose(revision.wrapping_sub(1), 0),
                &[Stale, GameOver],
            ),
            3 => ("the record with all cards", Request::Record {}, &[BadRequest]),
            4 => (
                "a new deck",
                Request::Deck {
                    list: "Deck\n60 Island".into(),
                    name: String::new(),
                },
                &[BadRequest],
            ),
            5 if !host => (
                "deciding for somebody else",
                Request::StandIn {
                    seat: 0,
                    bot: Some("random".into()),
                },
                &[NotHost],
            ),
            5 => (
                "deciding for nobody",
                Request::StandIn {
                    seat: 99,
                    bot: Some("random".into()),
                },
                &[NoSeat],
            ),
            6 => return self.rubbish(),
            7 => return self.stranger(),
            _ => ("another start", Request::Start {}, &[NotHost, BadRequest]),
        };
        // The game can end while the question is on its way, and then other things
        // are right. The next update shows whether it has.
        match self.client.ask(request) {
            Err(Error::Refused(f)) if codes.contains(&f.code) => {}
            Err(Error::Refused(f)) => self.doubt = Some(format!("{what} was refused as {:?}: {}", f.code, f.message)),
            Ok(()) => self.doubt = Some(format!("{what} was allowed")),
            Err(e) => return Err(e.to_string()),
        }
        Ok(())
    }

    fn rubbish(&mut self) -> Result<(), String> {
        let text = match self.dice.below(6) {
            0 => "{".to_string(),
            1 => "[".repeat(50_000),
            2 => r#"{"type": "choose"}"#.into(),
            3 => r#"{"type": "choose", "revision": 1e400, "option": -5}"#.into(),
            4 => format!(r#"{{"type": "{}"}}"#, "x".repeat(60_000)),
            _ => "null".into(),
        };
        self.troubles += 1;
        self.client.tell_raw(text).map_err(|e| e.to_string())
    }

    /// Somebody without a seat tries to get in.
    fn stranger(&mut self) -> Result<(), String> {
        let room = self.client.seated.as_ref().map(|s| s.room.clone()).unwrap_or_default();
        let mut c = Client::connect(&self.trial.url, None).map_err(|e| e.to_string())?;
        let token = format!("{:016x}{:016x}", self.dice.roll(), self.dice.roll());
        let guess = Request::Resume {
            room: room.clone(),
            token,
            seen: 0,
            game: None,
        };
        match c.ask(guess) {
            Err(Error::Refused(f)) if f.code == ErrorCode::Token => {}
            other => return Err(format!("a guessed token: {other:?}")),
        }
        match c.join(&room, "Stranger") {
            Err(Error::Refused(f)) if f.code == ErrorCode::NoSeat => Ok(()),
            other => Err(format!("joining a running game: {other:?}")),
        }
    }
}
