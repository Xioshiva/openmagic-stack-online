//! Tries a server out: whole games between people, bots and bad networks, with
//! attempts to cheat in between, all over real connections. After each game
//! its record is played again here, to see that everybody got the true picture
//! of it and nothing else.

use crate::*;
use rules_core::CardDb;
use rules_formats::DeckRules;
use rules_session::{Action, Match, Record};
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
    /// Games in a match, 1 for single ones.
    pub best_of: u32,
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
    /// How often somebody changed their deck between two games.
    pub changes: usize,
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
        self.changes += o.changes;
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

/// What one player remembers of a game or match.
#[derive(Default)]
struct Memory {
    /// What happened in each game.
    logs: Vec<Vec<Line>>,
    /// Games that ended while they were away, and how many events of them they never got.
    cut: Vec<usize>,
    missing: usize,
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
        best_of: trial.best_of,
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
            deck: String::new(),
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
    // Those of the server come without their pools of cards.
    let mut formats = rules_formats::formats(rules_cards::MAGIC_FORMATS, rules_cards::MAGIC_POOLS)?;
    formats.extend(played[0].0.welcome.formats.iter().cloned());
    let compared = compare(db, &formats, &record, &memories)?;
    let mut report = Report {
        games: memories[0].logs.len(),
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
fn compare(db: &Arc<CardDb>, formats: &[DeckRules], record: &Record, people: &[&Memory]) -> Result<usize, String> {
    let mut wanted: Vec<(usize, usize, &PlayerView)> = vec![];
    for (seat, m) in people.iter().enumerate() {
        wanted.extend(m.pictures.iter().map(|(revision, view)| (*revision, seat, view)));
    }
    wanted.sort_by_key(|w| w.0);
    let open = |record: &Record| {
        let format = |id: &str| formats.iter().find(|f| f.id == id).cloned();
        Match::from_record(db.clone(), record, |id| Some(Arc::new(format(id)?)))
    };
    let mut game = open(&Record {
        actions: vec![],
        summary: None,
        ..record.clone()
    })?;
    let mut actions = record.actions.iter();
    // What everybody should have read in each game.
    let mut logs: Vec<Vec<Vec<Option<String>>>> = vec![vec![]; people.len()];
    let read = |game: &Match, logs: &mut Vec<Vec<Vec<Option<String>>>>| {
        for (seat, logs) in logs.iter_mut().enumerate() {
            logs.truncate(game.number() - 1);
            let events = game.update(PlayerId(seat as u8), 0).events;
            logs.push(events.into_iter().map(|e| e.text).collect());
        }
    };
    let step = |game: &mut Match, logs: &mut _, action: &Action| {
        if matches!(action, Action::Sideboard { .. }) {
            read(game, logs);
        }
        let who = game.session().waiting_for();
        let who = || who.ok_or("a move after the end");
        let done = match action {
            Action::Choose(option) => game.choose(who()?, *option as usize),
            Action::TakeBack => game.take_back(who()?),
            Action::Concede(p) => game.concede(*p),
            Action::ConcedeMatch(p) => game.concede_match(*p),
            Action::Sideboard { seat, lists } => game.sideboard(*seat, lists.clone()),
        };
        done.map_err(|e| e.message)
    };
    for (revision, seat, got) in &wanted {
        while game.revision() < *revision {
            step(&mut game, &mut logs, actions.next().ok_or("the record is too short")?)?;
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
    for action in actions {
        step(&mut game, &mut logs, action)?;
    }
    read(&game, &mut logs);
    for (seat, (m, logs)) in people.iter().zip(logs).enumerate() {
        let mut missing = 0;
        let same = m.logs.iter().zip(&logs).enumerate().all(|(game, (got, all))| {
            missing += all.len().saturating_sub(got.len());
            let as_far_as_it_goes = got.iter().map(|l| &l.text).eq(all.iter().take(got.len()));
            as_far_as_it_goes && (got.len() == all.len() || m.cut.contains(&game))
        });
        if !same || m.logs.len() != logs.len() || missing != m.missing {
            return Err(format!("the log of player {} is not complete", seat + 1));
        }
    }
    // That nothing in it is wrong.
    open(record)?;
    Ok(wanted.len())
}

/// One copy of `out` leaves the list and one of `into` comes.
fn exchange(list: &mut Vec<(String, u32)>, out: &str, into: &str) {
    if let Some(card) = list.iter_mut().find(|c| c.0 == out && c.1 > 0) {
        card.1 -= 1;
    }
    match list.iter_mut().find(|c| c.0 == into) {
        Some(card) => card.1 += 1,
        None => list.push((into.into(), 1)),
    }
}

struct Player {
    client: Client,
    trial: Trial,
    brain: Box<dyn rules_bots::Agent>,
    dice: Dice,
    memory: Memory,
    report: Report,
    /// Counted from zero among the people of a game.
    number: usize,
    /// The last thing that came.
    revision: usize,
    moves: usize,
    /// The last game after which this player chose a deck.
    sideboarded: usize,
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
            number,
            revision: 0,
            moves: 0,
            sideboarded: 0,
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
        let number = u.of_match.as_ref().map_or(1, |m| m.game);
        let last = self.memory.logs.len();
        self.memory.logs.resize_with(number, Vec::new);
        self.memory.logs[number - 1].extend(u.events.iter().cloned());
        let came = self.memory.logs.iter().map(Vec::len).sum::<usize>() + self.memory.missing;
        // While we were away, a bot can have ended the last game for us and begun the next one.
        let by_bot = last > 0 && number > last && self.moves > self.trial.moves;
        if came < u.seen && by_bot {
            self.memory.missing += u.seen - came;
            self.memory.cut.extend(last - 1..number - 1);
        } else if came != u.seen {
            return Err(format!("{came} events came, and the server says {}", u.seen));
        }
        let over = u.is_over();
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
        if u.is_sideboarding() && self.sideboarded < number {
            self.sideboard(&u)?;
            self.sideboarded = number;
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

    /// Exchanges a card of the main deck, most of the time. The first player always does it at their first chance, so that
    /// every match has a changed deck.
    fn sideboard(&mut self, u: &GameUpdate) -> Result<(), String> {
        let next = u.of_match.as_ref().and_then(|m| m.next.as_ref());
        let mut deck = next.and_then(|n| n.deck.clone()).ok_or("nobody told me my deck")?;
        let mut request = Request::Sideboard {
            main: None,
            sideboard: None,
        };
        let there = |list: &[(String, u32)]| (0..list.len()).filter(|i| list[*i].1 > 0).collect::<Vec<_>>();
        let (main, side) = (there(&deck.main), there(&deck.sideboard));
        if !main.is_empty() && !side.is_empty() && (self.number + self.sideboarded == 0 || self.dice.below(4) > 0) {
            let out = main[self.dice.below(main.len())];
            let into = side[self.dice.below(side.len())];
            let (out, into) = (deck.main[out].0.clone(), deck.sideboard[into].0.clone());
            exchange(&mut deck.main, &out, &into);
            exchange(&mut deck.sideboard, &into, &out);
            request = Request::Sideboard {
                main: Some(deck.main),
                sideboard: Some(deck.sideboard),
            };
            self.report.changes += 1;
        }
        match self.client.ask(request) {
            Ok(()) => Ok(()),
            // A bot decides for them.
            Err(Error::Refused(f)) if f.code == ErrorCode::NotYourDecision => Ok(()),
            Err(e) => Err(e.to_string()),
        }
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
        let (what, request, codes): (&str, Request, &[ErrorCode]) = match self.dice.below(11) {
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
                &[NoSeat, GameOver],
            ),
            6 => return self.rubbish(),
            7 => return self.stranger(),
            8 => (
                "cards from nowhere",
                Request::Sideboard {
                    main: Some(vec![("Island".into(), 60)]),
                    sideboard: Some(vec![]),
                },
                &[Illegal, NotYourDecision, GameOver],
            ),
            9 if self.trial.people > 1 => (
                "the hand of somebody else",
                Request::ShowHand {
                    seat: Some((u.seat.0 as usize + 1) % self.trial.people),
                },
                &[BadRequest],
            ),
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
