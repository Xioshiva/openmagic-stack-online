//! Who in the voice channel is which player at the table.

use std::collections::{BTreeMap, BTreeSet};

/// Somebody's number in Discord.
pub type User = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub user: User,
    /// The name that others see first, then the ones behind it.
    pub names: Vec<String>,
}

/// What somebody said about themselves with `/seat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Claim {
    /// "I am the player of this name."
    Player(String),
    /// "I do not play", or "do not measure me".
    Nobody,
}

/// Finds the seat of each person. `players` has a name for every seat where a person plays.
///
/// What people said counts more than names, and a name that everybody sees more than one
/// behind it. Two people with the same name, or two such players, are not guessed at.
pub fn fit(people: &[Person], players: &[Option<String>], claims: &BTreeMap<User, Claim>) -> BTreeMap<User, usize> {
    let mut fits = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for person in people {
        if let Some(Claim::Player(name)) = claims.get(&person.user) {
            let seat = players.iter().position(|p| p.as_ref() == Some(name));
            if let Some(seat) = seat.filter(|s| taken.insert(*s)) {
                fits.insert(person.user, seat);
            }
        }
    }
    let most = people.iter().map(|p| p.names.len()).max().unwrap_or(0);
    for rank in 0..most {
        let mut same: BTreeMap<String, (Vec<User>, Vec<usize>)> = BTreeMap::new();
        for person in people {
            let free = !fits.contains_key(&person.user) && claims.get(&person.user) != Some(&Claim::Nobody);
            if let Some(name) = person.names.get(rank).filter(|_| free) {
                same.entry(simple(name)).or_default().0.push(person.user);
            }
        }
        for (seat, name) in players.iter().enumerate() {
            if let Some(name) = name.as_ref().filter(|_| !taken.contains(&seat)) {
                same.entry(simple(name)).or_default().1.push(seat);
            }
        }
        for (users, seats) in same.into_values() {
            if let ([user], [seat]) = (&users[..], &seats[..]) {
                fits.insert(*user, *seat);
                taken.insert(*seat);
            }
        }
    }
    fits
}

/// A name without case, spaces and signs. If nothing else is in it, the name as it is.
fn simple(name: &str) -> String {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    let simple: String = letters.flat_map(char::to_lowercase).collect();
    match simple.is_empty() {
        true => name.trim().to_string(),
        false => simple,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(user: User, names: &[&str]) -> Person {
        let names = names.iter().map(|n| n.to_string()).collect();
        Person { user, names }
    }
    /// An empty name stands for a free seat or a bot.
    fn players(names: &[&str]) -> Vec<Option<String>> {
        names.iter().map(|n| (!n.is_empty()).then(|| n.to_string())).collect()
    }
    fn by_name(people: &[Person], names: &[&str]) -> Vec<(User, usize)> {
        fit(people, &players(names), &BTreeMap::new()).into_iter().collect()
    }

    #[test]
    fn names_fit_without_case_spaces_and_signs() {
        let people = [
            person(1, &["~ Ann-Marie ~", "Annie", "ann.m"]),
            person(2, &["The Boss", "BEN 99", "x_ben_x"]),
            person(3, &["Zoë"]),
            person(4, &["🐱"]),
            person(5, &["Somebody", "else"]),
        ];
        let seats = ["ben99", "", "annmarie", "zoË", "🐱", "Fay"];
        assert_eq!(by_name(&people, &seats), [(1, 2), (2, 0), (3, 3), (4, 4)]);
    }

    #[test]
    fn the_visible_name_counts_most() {
        let people = [person(1, &["Cat", "Ann"]), person(2, &["Ann", "Cat"])];
        assert_eq!(by_name(&people, &["Ann", "Cat"]), [(1, 1), (2, 0)]);
        // Somebody whose place is taken does not get another one's.
        let people = [person(1, &["Cat", "Ann"]), person(2, &["Ann"])];
        assert_eq!(by_name(&people, &["Ann"]), [(2, 0)]);
    }

    #[test]
    fn doubles_are_not_guessed_at() {
        let two = [person(1, &["Ann", "x"]), person(2, &["ann", "y"])];
        assert_eq!(by_name(&two, &["Ann"]), []);
        assert_eq!(by_name(&two[..1], &["Ann", "Ann!"]), []);
        // Unless a name behind it makes it clear.
        let two = [person(1, &["Ann", "Ann", "ann"]), person(2, &["Ann", "Peter"])];
        assert_eq!(by_name(&two, &["Ann", "Peter"]), [(1, 0), (2, 1)]);
    }

    #[test]
    fn what_people_say_wins() {
        let people = [person(1, &["Ann"]), person(2, &["Ben"]), person(3, &["Cat"])];
        let seats = players(&["Ann", "Ben", "Cat"]);
        let mut claims = BTreeMap::from([(2, Claim::Player("Ann".into())), (3, Claim::Nobody)]);
        let fits = |claims: &_| fit(&people, &seats, claims).into_iter().collect::<Vec<_>>();
        assert_eq!(fits(&claims), [(2, 0)]);
        // A player who is not there any more does not count.
        claims.insert(2, Claim::Player("Dan".into()));
        assert_eq!(fits(&claims), [(1, 0), (2, 1)]);
    }

    #[test]
    fn nobody_sits_twice() {
        let names = ["Ann", "ann", "A n n", "Ben", "x"];
        let people: Vec<_> = (0..25)
            .map(|i| person(i as User, &[names[i % 5], names[i / 5]]))
            .collect();
        let seats = players(&["Ann", "Ben", "X", "x!", "ben 2"]);
        for n in 0..people.len() {
            let fits = fit(&people[n..], &seats, &BTreeMap::new());
            let unique: BTreeSet<_> = fits.values().collect();
            assert_eq!(unique.len(), fits.len());
        }
    }
}
