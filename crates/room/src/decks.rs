//! Deck lists that people typed or brought from other programs.

use crate::Cards;
use online_protocol::{ErrorCode, Failure};
use rules_formats::{import, Deck, DeckRules, Format, Problem};

/// All parts of a deck together. Real decks have about a hundred cards, and the
/// largest legal ones a few hundred.
pub const MAX_CARDS_IN_DECK: u64 = 1_000;
/// Lists of other programs have headings, empty lines and cards that are not in the deck.
const MAX_LINES: usize = 2 * MAX_CARDS_IN_DECK as usize;
/// Letters in one line. Names have up to 150, and there are remarks after them.
const MAX_LINE: usize = 1_000;

/// Everything that `format` has against a deck.
pub fn check(deck: &Deck, format: &DeckRules, cards: &Cards) -> Result<(), Failure> {
    match format.check(deck, &cards.db) {
        problems if problems.is_empty() => Ok(()),
        problems => Err(refused(problems)),
    }
}

/// Reads a list, as the engine writes them or as Moxfield and others do. What comes
/// with the deck is for its player to read: what had to be guessed or was left out.
pub fn read_deck(list: &str, format: &DeckRules, cards: &Cards) -> Result<(Deck, Vec<String>), Failure> {
    if list.lines().count() > MAX_LINES || list.lines().any(|l| l.len() > MAX_LINE) {
        return Err(Failure::new(ErrorCode::Deck, "this is too long for a deck list"));
    }
    let small = |deck: &Deck| match deck.size() {
        0..=MAX_CARDS_IN_DECK => Ok(()),
        n => Err(Failure::new(
            ErrorCode::Deck,
            format!("a deck has at most {MAX_CARDS_IN_DECK} cards, this one has {n}"),
        )),
    };
    // A list that says everything means what it says. Guessing could only change it.
    if let Ok(mut deck) = list.parse::<Deck>() {
        small(&deck)?;
        deck.main.retain(|(_, n)| *n > 0);
        deck.sideboard.retain(|(_, n)| *n > 0);
        deck.attractions.retain(|(_, n)| *n > 0);
        if check(&deck, format, cards).is_ok() {
            return Ok((deck, vec![]));
        }
    }
    let found = import(list, &cards.db);
    small(&found.deck)?;
    let about = |message: String| Problem { card: None, message };
    if found.deck.size() == 0 {
        let none = about("there are no cards in this list".into());
        return Err(refused(
            [none].into_iter().chain(found.notes.into_iter().map(about)).collect(),
        ));
    }
    let mut problems = format.check(&found.deck, &cards.db);
    if problems.is_empty() {
        return Ok((found.deck, found.notes));
    }
    problems.extend(found.notes.into_iter().map(about));
    Err(refused(problems))
}

fn refused(problems: Vec<Problem>) -> Failure {
    let more = match problems.len() {
        0 | 1 => String::new(),
        n => format!(" (and {} more)", n - 1),
    };
    let first = problems.first().map_or("", |p| &p.message);
    Failure {
        problems: problems.iter().take(50).cloned().collect(),
        ..Failure::new(ErrorCode::Deck, format!("{first}{more}"))
    }
}
