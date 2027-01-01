//! Deck lists that people typed or brought from other programs.

use crate::Cards;
use online_protocol::{ErrorCode, Failure};
use rules_core::CardDb;
use rules_formats::Deck;
use std::collections::HashMap;

/// All parts of a deck together. Real decks have about a hundred cards, and the
/// largest legal ones a few hundred.
pub const MAX_CARDS_IN_DECK: u64 = 1_000;

/// Finds cards whose names are written a little differently: in small letters,
/// or only the first or both halves of a card with two names.
pub struct Names(HashMap<String, u32>);

impl Names {
    pub fn new(db: &CardDb) -> Self {
        let mut all = HashMap::new();
        // Whole names later, so that they win.
        for (i, (_, name)) in db.names().enumerate() {
            if let Some((first, _)) = name.split_once(" // ") {
                all.entry(first.to_lowercase()).or_insert(i as u32);
            }
        }
        for (i, (_, name)) in db.names().enumerate() {
            all.insert(name.to_lowercase(), i as u32);
        }
        Names(all)
    }

    fn find(&self, db: &CardDb, typed: &str) -> Option<String> {
        if db.find(typed).is_some() {
            return Some(typed.into());
        }
        let small = typed.to_lowercase().replace('\u{2019}', "'");
        let small = small.replace(" / ", " // ");
        let first = small.split(" // ").next().unwrap_or_default();
        let i = self.0.get(&small).or_else(|| self.0.get(first))?;
        db.names().nth(*i as usize).map(|(_, name)| name.to_string())
    }
}

/// Reads a list and corrects the names in it. Whether the format allows the
/// deck is another question.
pub fn read_deck(list: &str, cards: &Cards) -> Result<Deck, Failure> {
    let bad = |message: String| Failure::new(ErrorCode::Deck, message);
    let mut deck: Deck = list.parse().map_err(bad)?;
    let parts = [&deck.main, &deck.sideboard, &deck.attractions];
    let total: u64 =
        parts.iter().map(|p| Deck::count(p)).sum::<u64>() + (deck.commanders.len() + deck.stickers.len()) as u64;
    if total > MAX_CARDS_IN_DECK {
        return Err(bad(format!(
            "a deck has at most {MAX_CARDS_IN_DECK} cards, this one has {total}"
        )));
    }
    let counted = deck.main.iter_mut().chain(&mut deck.sideboard).map(|(name, _)| name);
    for name in counted.chain(&mut deck.commanders).chain(&mut deck.stickers) {
        if let Some(known) = cards.names.find(&cards.db, name) {
            *name = known;
        }
    }
    deck.main.retain(|(_, n)| *n > 0);
    deck.sideboard.retain(|(_, n)| *n > 0);
    Ok(deck)
}
