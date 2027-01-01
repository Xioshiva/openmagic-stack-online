//! The game in a room: the engine's session, the bots and the clock.
//!
//! The engine is new and large, so it may fail. Then it panics, and the game
//! goes back to the moment before by playing its record again.

use crate::{Cards, Random};
use online_protocol::{ClockView, ErrorCode, Failure, Prefs};
use rules_bots::Agent;
use rules_core::{PlayerId, Rng};
use rules_formats::DeckRules;
use rules_session::{Record, Seat, Session, Update};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};

/// Nobody plays this long. Stops a game that never ends from filling the memory.
const MAX_ACTIONS: usize = 200_000;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Act {
    Choose(usize),
    TakeBack,
    Concede,
}

#[derive(Debug)]
pub(crate) enum Trouble {
    /// Nothing changed.
    Refused(Failure),
    /// The game can not go on.
    Lost(&'static str),
}

pub(crate) struct Running {
    pub session: Session,
    bots: BTreeMap<usize, (String, Box<dyn Agent>)>,
    /// The revision at which a person was asked. Only what comes later may be
    /// answered for them.
    pub asked: Option<usize>,
    /// Who decides now, and since when.
    pub decider: Option<(usize, u64)>,
    /// When a bot may move next.
    pub bot_at: u64,
    pub clock: Option<Clock>,
    seen: usize,
}

/// Time limits. All times are in milliseconds.
pub(crate) struct Clock {
    pub free: u64,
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
    pub fn start(cards: &Cards, format: &DeckRules, seats: Vec<Seat>, seed: u64) -> Result<Running, Failure> {
        let fail = |m: String| Failure::new(ErrorCode::Deck, m);
        let session = guard(|| Session::start(cards.db.clone(), format, seats, seed));
        let broken = || Failure::new(ErrorCode::Broken, "the rules engine failed at the start of this game");
        Ok(Self::with(session.ok_or_else(broken)?.map_err(fail)?))
    }

    pub fn load(cards: &Cards, record: &Record) -> Result<Running, String> {
        let session = guard(|| Session::from_record(cards.db.clone(), record));
        Ok(Self::with(session.ok_or("the rules engine failed")??))
    }

    fn with(session: Session) -> Running {
        Running {
            session,
            bots: BTreeMap::new(),
            asked: None,
            decider: None,
            bot_at: 0,
            clock: None,
            seen: 0,
        }
    }

    pub fn act(&mut self, cards: &Cards, seat: usize, act: Act) -> Result<(), Trouble> {
        if self.session.revision() >= MAX_ACTIONS {
            return Err(Trouble::Lost("the game went on for too long"));
        }
        let p = PlayerId(seat as u8);
        let s = &mut self.session;
        let done = guard(|| match act {
            Act::Choose(option) => s.choose(p, option),
            Act::TakeBack => s.take_back(p),
            Act::Concede => s.concede(p),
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
        guard(|| self.session.automatic(PlayerId(seat as u8), prefs)).flatten()
    }

    fn restore(&mut self, cards: &Cards) -> Result<(), Trouble> {
        let lost = Trouble::Lost("the rules engine failed, and the game could not be restored");
        let before = guard(|| Session::from_record(cards.db.clone(), &self.record()?).ok()).flatten();
        self.session = before.ok_or(lost)?;
        Ok(())
    }

    pub fn record(&self) -> Option<Record> {
        // Its summary reads the game, which may be half done after a failure.
        guard(|| Record {
            summary: None,
            ..self.session.record()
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
        let session = &self.session;
        let pick = guard(|| {
            let view = session.game().view(p);
            view.decision.as_ref().map(|d| agent.choose(&view, d))
        });
        if pick.is_none() {
            self.bots.remove(&seat);
        }
        let count = self.session.game().decision().map_or(1, |d| d.options.len());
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
        let news = guard(|| self.session.update(PlayerId(0), seen));
        news.is_some_and(|u| {
            self.seen = u.seen;
            u.events.iter().any(|e| e.text.is_some())
        })
    }

    pub fn update(&self, seat: usize, seen: usize) -> Result<Update, Trouble> {
        let update = guard(|| self.session.update(PlayerId(seat as u8), seen));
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
    pub fn new(free_s: u64, reserve: Vec<u64>) -> Clock {
        Clock {
            free: free_s * 1000,
            free_left: free_s * 1000,
            late: vec![0; reserve.len()],
            reserve,
            on: None,
            counted: false,
        }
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
        }
    }
}

pub(crate) fn number(random: &mut Random) -> u64 {
    let mut bytes = [0; 8];
    random(&mut bytes);
    u64::from_le_bytes(bytes)
}
