//! The game or match in a room: the engine's part of it, the bots and the clock.
//!
//! The engine is new and large, so it may fail. Then it panics, and the game
//! goes back to the moment before by playing its record again.

use crate::{Cards, Random};
use online_protocol::{ClockView, ErrorCode, Failure, Prefs};
use rules_bots::Agent;
use rules_core::{AutoPayment, Choice, DecisionKind, Foreseen, PlayerId, Rng};
use rules_formats::DeckRules;
use rules_formats::Format;
use rules_session::{DeckLists, Fight, Match, Record, Seat, Update};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

/// Nobody plays this long. Stops a game that never ends from filling the memory.
const MAX_ACTIONS: usize = 200_000;

#[derive(Clone, Debug)]
pub(crate) enum Act {
    Choose(usize),
    TakeBack,
    Concede,
    ConcedeMatch,
    Sideboard(Option<DeckLists>),
    /// These two are for after a game.
    NextCard,
    ShowHand,
}

#[derive(Debug)]
pub(crate) enum Trouble {
    /// Nothing changed.
    Refused(Failure),
    /// The game can not go on.
    Lost(&'static str),
}

pub(crate) struct Running {
    /// Also a single game is one.
    pub play: Match,
    bots: BTreeMap<usize, (String, Box<dyn Agent>)>,
    /// The revision at which a person was asked. Only what comes later may be
    /// answered for them.
    pub asked: Option<usize>,
    /// Who decides now, and since when.
    pub decider: Option<(usize, u64)>,
    /// When a bot may move next.
    pub bot_at: u64,
    pub clock: Option<Clock>,
    /// Since when players can change their decks, between two games.
    pub beside: Option<u64>,
    /// Which game of the match all this is about.
    number: usize,
    seen: usize,
}

/// Time limits. All times are in milliseconds.
pub(crate) struct Clock {
    pub free: u64,
    /// For each game.
    full: u64,
    /// What is left of the free time of whoever decides now.
    pub free_left: u64,
    pub reserve: Vec<u64>,
    /// Who uses time, since when.
    pub on: Option<(usize, u64)>,
    /// How often in a row each player ran out of time.
    pub late: Vec<u8>,
    /// Whether that was already counted for the decision now.
    pub counted: bool,
}

fn guard<T>(f: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(f)).ok()
}

impl Running {
    pub fn start(
        cards: &Cards,
        format: DeckRules,
        seats: Vec<Seat>,
        seed: u64,
        best_of: u32,
    ) -> Result<Running, Failure> {
        let fail = |m: String| Failure::new(ErrorCode::Deck, m);
        let play = guard(|| Match::start(cards.db.clone(), Arc::new(format), seats, seed, best_of, None));
        let broken = || Failure::new(ErrorCode::Broken, "the rules engine failed at the start of this game");
        Ok(Self::with(play.ok_or_else(broken)?.map_err(fail)?))
    }

    pub fn load(cards: &Cards, record: &Record) -> Result<Running, String> {
        let play = guard(|| Self::open(cards, record));
        Ok(Self::with(play.ok_or("the rules engine failed")??))
    }

    fn open(cards: &Cards, record: &Record) -> Result<Match, String> {
        let format = |id: &str| {
            let found = cards.formats.iter().find(|f| f.id() == id)?;
            Some(Arc::new(found.clone()) as Arc<dyn Format>)
        };
        Match::from_record(cards.db.clone(), record, format)
    }

    fn with(play: Match) -> Running {
        Running {
            number: play.number(),
            play,
            bots: BTreeMap::new(),
            asked: None,
            decider: None,
            bot_at: 0,
            clock: None,
            beside: None,
            seen: 0,
        }
    }

    pub fn act(&mut self, cards: &Cards, seat: usize, act: Act) -> Result<(), Trouble> {
        if self.play.revision() >= MAX_ACTIONS {
            return Err(Trouble::Lost("the game went on for too long"));
        }
        let p = PlayerId(seat as u8);
        let m = &mut self.play;
        let done = guard(|| match act {
            Act::Choose(option) => m.choose(p, option),
            Act::TakeBack => m.take_back(p),
            Act::Concede => m.concede(p),
            Act::ConcedeMatch => m.concede_match(p),
            Act::Sideboard(lists) => m.sideboard(p, lists),
            Act::NextCard => m.next_card(p),
            Act::ShowHand => m.show_hand(p),
        });
        match done {
            Some(Ok(())) => Ok(()),
            Some(Err(e)) => Err(Trouble::Refused(Failure::new(e.code.into(), e.message))),
            None => {
                self.restore(cards)?;
                let message = "the rules engine failed at this, which is a bug in it; please choose something else";
                Err(Trouble::Refused(Failure::new(ErrorCode::Broken, message)))
            }
        }
    }

    /// The option that this player's settings stand for, if they do not have
    /// to be asked.
    pub fn automatic(&self, seat: usize, prefs: &Prefs) -> Option<usize> {
        guard(|| self.play.automatic(PlayerId(seat as u8), prefs)).flatten()
    }

    /// What the engine would use to pay for this option, or for what is being announced.
    pub fn payment(&self, seat: usize, option: Option<usize>) -> Option<AutoPayment> {
        guard(|| self.play.payment(PlayerId(seat as u8), option)).flatten()
    }

    /// How the fight would end, with what this player has in mind.
    pub fn foresee_fight(&self, seat: usize, plan: &[Fight]) -> Result<Foreseen, Failure> {
        let seen = guard(|| self.play.session().foresee_fight(PlayerId(seat as u8), plan));
        match seen {
            Some(Ok(seen)) => Ok(seen),
            Some(Err(e)) => Err(Failure::new(e.code.into(), e.message)),
            None => Err(Failure::new(ErrorCode::Broken, "the rules engine failed at this fight")),
        }
    }

    /// What counts as the answer of somebody who has run out of time: to pass, to attack and block
    /// with nothing more, and to keep the hand. `None` for everything else, and where the
    /// rules do not allow that, such as for a creature that has to attack.
    pub fn says_nothing(&self) -> Option<usize> {
        let decision = self.play.session().game().decision()?;
        let answer = match decision.kind {
            DecisionKind::Priority => Choice::Pass,
            DecisionKind::DeclareAttackers | DecisionKind::DeclareBlockers => Choice::Done,
            DecisionKind::Mulligan { .. } => Choice::Keep,
            _ => return None,
        };
        decision.options.iter().position(|o| *o == answer)
    }

    /// Whether the game has a bot in this seat from the start. It has nothing to hide after it.
    pub fn is_bot(&self, seat: usize) -> bool {
        self.play.seats().get(seat).is_some_and(|s| s.bot.is_some())
    }

    /// Whether this seat still has to say with which deck it plays the next game.
    pub fn is_sideboarding(&self, seat: usize) -> bool {
        self.play.is_sideboarding(PlayerId(seat as u8))
    }

    /// Returns whether the next game of a match has begun since the last call.
    pub fn new_game(&mut self) -> bool {
        if self.number == self.play.number() {
            return false;
        }
        self.number = self.play.number();
        (self.beside, self.decider) = (None, None);
        // What they remember is about the last one.
        self.bots.clear();
        if let Some(c) = &mut self.clock {
            c.new_game();
        }
        true
    }

    pub fn clock_view(&self, now: u64, limit: u64) -> Option<ClockView> {
        let view = self.clock.as_ref()?.view(now);
        let left = |since: u64| (since + limit).saturating_sub(now);
        Some(ClockView {
            sideboard_ms: self.beside.map(left),
            ..view
        })
    }

    fn restore(&mut self, cards: &Cards) -> Result<(), Trouble> {
        let lost = Trouble::Lost("the rules engine failed, and the game could not be restored");
        let before = guard(|| Self::open(cards, &self.record()?).ok()).flatten();
        self.play = before.ok_or(lost)?;
        Ok(())
    }

    pub fn record(&self) -> Option<Record> {
        // Its summary reads the game, which may be half done after a failure.
        guard(|| Record {
            summary: None,
            ..self.play.record()
        })
    }

    /// Lets a bot decide for this seat. Returns whether there was something to see.
    pub fn bot_moves(&mut self, cards: &Cards, seat: usize, bot: &str, random: &mut Random) -> Result<bool, Trouble> {
        let p = PlayerId(seat as u8);
        if self.bots.get(&seat).is_none_or(|(name, _)| name != bot) {
            let new = rules_bots::by_name(bot, &cards.db, number(random));
            let new = new.ok_or(Trouble::Lost("there is no such bot"))?;
            self.bots.insert(seat, (bot.into(), new));
        }
        let agent = &mut self.bots.get_mut(&seat).expect("it was just put there").1;
        let game = self.play.session().game();
        let pick = guard(|| {
            let view = game.view(p);
            view.decision.as_ref().map(|d| agent.choose(&view, d))
        });
        if pick.is_none() {
            self.bots.remove(&seat);
        }
        let count = self.play.session().game().decision().map_or(1, |d| d.options.len());
        let mut rng = Rng::new(number(random));
        let mut option = pick.flatten().filter(|o| *o < count).unwrap_or(count - 1);
        // If the engine fails at it, something else may work.
        for _ in 0..8 {
            match self.act(cards, seat, Act::Choose(option)) {
                Err(Trouble::Refused(_)) => option = rng.below(count),
                other => {
                    other?;
                    return Ok(self.something_to_see());
                }
            }
        }
        Err(Trouble::Lost("the rules engine failed at everything the bot tried"))
    }

    fn something_to_see(&mut self) -> bool {
        let seen = self.seen;
        let news = guard(|| self.play.update(PlayerId(0), seen));
        news.is_some_and(|u| {
            self.seen = u.seen;
            u.events.iter().any(|e| e.text.is_some())
        })
    }

    pub fn update(&self, seat: usize, seen: usize) -> Result<Update, Trouble> {
        let update = guard(|| self.play.update(PlayerId(seat as u8), seen));
        update.ok_or(Trouble::Lost("the rules engine failed to show the game"))
    }

    /// Notes who has to decide. Time starts anew when that is somebody else.
    pub fn now_decides(&mut self, seat: usize, now: u64) {
        if self.decider.is_some_and(|(s, _)| s == seat) {
            return;
        }
        self.decider = Some((seat, now));
        if let Some(c) = &mut self.clock {
            c.stop(now);
            c.free_left = c.free;
            c.counted = false;
        }
    }
}

impl Clock {
    /// `reserve` is what the players have left in this game.
    pub fn new(limits: &online_protocol::Clock, reserve: Vec<u64>) -> Clock {
        Clock {
            free: limits.free_s * 1000,
            full: limits.reserve_s * 1000,
            free_left: limits.free_s * 1000,
            late: vec![0; reserve.len()],
            reserve,
            on: None,
            counted: false,
        }
    }

    fn new_game(&mut self) {
        self.on = None;
        self.reserve.fill(self.full);
        self.late.fill(0);
    }

    pub fn stop(&mut self, now: u64) {
        let Some((seat, since)) = self.on.take() else { return };
        let used = now.saturating_sub(since);
        let more = used.saturating_sub(self.free_left);
        self.free_left = self.free_left.saturating_sub(used);
        self.reserve[seat] = self.reserve[seat].saturating_sub(more);
    }

    pub fn run(&mut self, seat: usize, now: u64) {
        if self.on.is_none_or(|(s, _)| s != seat) {
            self.stop(now);
            self.on = Some((seat, now));
        }
    }

    /// When whoever uses time has none left.
    pub fn ends(&self) -> Option<u64> {
        let (seat, since) = self.on?;
        Some(since + self.free_left + self.reserve[seat])
    }

    pub fn view(&self, now: u64) -> ClockView {
        let mut c = Clock {
            reserve: self.reserve.clone(),
            late: vec![],
            ..*self
        };
        c.stop(now);
        ClockView {
            seat: self.on.map(|(s, _)| s),
            free_ms: c.free_left,
            reserve_ms: c.reserve,
            sideboard_ms: None,
        }
    }
}

pub(crate) fn number(random: &mut Random) -> u64 {
    let mut bytes = [0; 8];
    random(&mut bytes);
    u64::from_le_bytes(bytes)
}
