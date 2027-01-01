//! One voice channel and one table: who is who, and whose mouth is open.

use crate::loudness::{power, Mouth};
use crate::matching::{fit, Claim, Person, User};
use crate::server::Voice;
use std::collections::BTreeMap;
use std::time::Instant;

/// Everything that the program knows about a table. It holds names and the last level of each
/// speaker, and no sound.
#[derive(Debug, Default)]
pub struct Listening {
    /// For every seat the name of its player, if it is a person.
    players: Vec<Option<String>>,
    people: Vec<Person>,
    claims: BTreeMap<User, Claim>,
    fits: BTreeMap<User, usize>,
    mouths: BTreeMap<User, Mouth>,
    /// Mouths to close at seats that somebody spoke for until now.
    close: Vec<usize>,
    /// Any sound has come at all. Good to know when nothing moves.
    heard: bool,
}

impl Listening {
    /// The table as it is now.
    pub fn set_players(&mut self, players: Vec<Option<String>>) {
        if players != self.players {
            self.players = players;
            self.match_again();
        }
    }

    /// Everybody who is in the voice channel now, without bots.
    pub fn set_people(&mut self, people: Vec<Person>) {
        if people != self.people {
            self.people = people;
            self.match_again();
        }
    }

    /// Somebody says which seat is theirs, counted from 1, or 0 for none. Returns the name of
    /// its player. The name is what counts from then on, because seats move when a game starts.
    pub fn claim(&mut self, user: User, number: usize) -> Result<Option<String>, String> {
        let claim = match number.checked_sub(1) {
            None => Claim::Nobody,
            Some(seat) => match self.players.get(seat) {
                Some(Some(name)) => Claim::Player(name.clone()),
                Some(None) => return Err(format!("Nobody plays in seat {number}.")),
                None => return Err(format!("There is no seat {number}.")),
            },
        };
        let name = match &claim {
            Claim::Player(name) => Some(name.clone()),
            Claim::Nobody => None,
        };
        // Whoever says it last is right.
        self.claims.retain(|_, c| *c == Claim::Nobody || *c != claim);
        self.claims.insert(user, claim);
        self.match_again();
        Ok(name)
    }

    fn match_again(&mut self) {
        let old = std::mem::take(&mut self.fits);
        self.fits = fit(&self.people, &self.players, &self.claims);
        for (user, seat) in old {
            if self.fits.get(&user) != Some(&seat) {
                let mouth = self.mouths.remove(&user);
                if mouth.is_some_and(|m| m.is_open()) && self.players.get(seat).is_some_and(Option::is_some) {
                    self.close.push(seat);
                }
            }
        }
    }

    /// Somebody speaks. Returns whether to listen to them: only people with a seat are measured.
    pub fn speaks(&mut self, user: User) -> bool {
        self.heard = true;
        self.fits.contains_key(&user)
    }

    /// Whether anybody has spoken at all.
    pub fn has_heard(&self) -> bool {
        self.heard
    }

    /// Takes what was heard from each speaker in the last 20 milliseconds, and returns what the
    /// game server should know. Call it also when nobody speaks, so that mouths close.
    pub fn hear(&mut self, now: Instant, sounds: &[(User, Vec<i16>)]) -> Vec<Voice> {
        let closed = self.close.drain(..).map(|seat| Voice { seat, level: 0.0 });
        let mut out: Vec<Voice> = closed.collect();
        for (user, seat) in &self.fits {
            let own = sounds.iter().filter(|(u, _)| u == user);
            let power = own.map(|(_, samples)| power(samples)).fold(0.0, f32::max);
            let mouth = self.mouths.entry(*user).or_default();
            if let Some(level) = mouth.hear(now, power) {
                out.push(Voice { seat: *seat, level });
            }
        }
        out
    }

    /// Every player with the number of their seat, and who in the voice channel that is.
    pub fn table(&self) -> Vec<(usize, &str, Option<&Person>)> {
        let who = |seat| self.people.iter().find(|p| self.fits.get(&p.user) == Some(&seat));
        let seats = self.players.iter().enumerate();
        seats
            .filter_map(|(i, name)| Some((i + 1, name.as_deref()?, who(i))))
            .collect()
    }

    /// Those in the voice channel who have no seat.
    pub fn others(&self) -> Vec<&Person> {
        self.people
            .iter()
            .filter(|p| !self.fits.contains_key(&p.user))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn person(user: User, name: &str) -> Person {
        let names = vec![name.into()];
        Person { user, names }
    }
    fn players(names: &[&str]) -> Vec<Option<String>> {
        names.iter().map(|n| (!n.is_empty()).then(|| n.to_string())).collect()
    }
    fn table(l: &Listening) -> Vec<(usize, &str, Option<User>)> {
        let table = l.table().into_iter();
        table.map(|(n, name, who)| (n, name, who.map(|p| p.user))).collect()
    }

    #[test]
    fn a_claim_follows_the_player() {
        let mut l = Listening::default();
        l.set_people(vec![person(1, "Ann"), person(2, "xX_dragon_Xx")]);
        l.set_players(players(&["Ann", "", "Ben"]));
        assert_eq!(table(&l), [(1, "Ann", Some(1)), (3, "Ben", None)]);
        assert_eq!(l.others().len(), 1);
        assert!(l.claim(2, 2).is_err());
        assert!(l.claim(2, 4).is_err());
        assert_eq!(
            (l.has_heard(), l.speaks(1), l.speaks(2), l.has_heard()),
            (false, true, false, true)
        );
        assert_eq!(l.claim(2, 3), Ok(Some("Ben".into())));
        assert_eq!(table(&l), [(1, "Ann", Some(1)), (3, "Ben", Some(2))]);
        // The game begins, and free seats disappear.
        l.set_players(players(&["Ann", "Ben"]));
        assert_eq!(table(&l), [(1, "Ann", Some(1)), (2, "Ben", Some(2))]);
        // Somebody else says the same, and then that they do not play.
        l.claim(3, 2).unwrap();
        l.set_people(vec![person(1, "Ann"), person(2, "xX_dragon_Xx"), person(3, "Carl")]);
        assert_eq!(table(&l)[1].2, Some(3));
        assert_eq!(l.claim(3, 0), Ok(None));
        assert_eq!(table(&l)[1].2, None);
        assert_eq!(l.claim(1, 0), Ok(None));
        assert_eq!(table(&l)[0].2, None);
    }

    #[test]
    fn a_mouth_closes_when_its_speaker_moves() {
        let mut l = Listening::default();
        l.set_people(vec![person(1, "Ann"), person(2, "Ben"), person(3, "Carl")]);
        l.set_players(players(&["Ann", "Ben"]));
        let start = Instant::now();
        let mut time = 0;
        let mut hear = |l: &mut Listening, speakers: &[User]| {
            time += 20;
            let sounds: Vec<_> = speakers.iter().map(|user| (*user, vec![8000; 960])).collect();
            let told = l.hear(start + Duration::from_millis(time), &sounds);
            told.into_iter().map(|v| (v.seat, v.level > 0.0)).collect::<Vec<_>>()
        };
        assert_eq!(hear(&mut l, &[1, 3]), [(0, true)]);
        // Ann changes places with Ben.
        l.set_players(players(&["Ben", "Ann"]));
        assert_eq!(hear(&mut l, &[1]), [(0, false), (1, true)]);
        // Ann leaves the voice channel.
        l.set_people(vec![person(2, "Ben")]);
        assert_eq!(hear(&mut l, &[1]), [(1, false)]);
        // Ben speaks and leaves the table. The server would not know whom we mean.
        assert_eq!(hear(&mut l, &[2]), [(0, true)]);
        l.set_players(players(&["", "Ann"]));
        assert_eq!(hear(&mut l, &[2]), []);
    }
}
