//! The formats of real cards, and deck lists from elsewhere.

mod common;
use common::*;
use online_protocol::*;
use rules_formats::{ready_decks, Deck, Format};
use std::time::{Duration, Instant};

fn set(t: &mut Table, conn: u64, list: &str) -> Result<(), Failure> {
    let list = list.to_string();
    t.ask_why(conn, Request::Deck { list, name: "x".into() })
}

/// What the server says about the deck, in the order in which a player reads it.
fn problems(t: &mut Table, conn: u64, list: &str) -> Vec<String> {
    set(t, conn, list)
        .unwrap_err()
        .problems
        .into_iter()
        .map(|p| p.message)
        .collect()
}

fn room(format: &str) -> Table {
    Table::of(real_cards(), 1, options(format, 2))
}

/// Two ready-made decks play a game in each format, and nobody has to correct a list.
#[test]
fn a_game_in_every_format() {
    let cards = real_cards();
    let all = ready_decks(rules_cards::MAGIC_DECKS);
    for format in cards.formats.iter().filter(|f| f.pool.is_some()) {
        let fits = |list: &str| format.check(&list.parse::<Deck>().unwrap(), &cards.db).is_empty();
        let decks: Vec<&str> = all.iter().map(|d| d.1).filter(|list| fits(list)).collect();
        let mut t = room(&format.id);
        t.join(2, "Ben").unwrap();
        for (conn, list) in [(1, decks[0]), (2, decks[1])] {
            set(&mut t, conn, list).unwrap();
            assert!(t[conn].notes.is_empty());
            t.ask(conn, Request::Ready { ready: true }).unwrap();
        }
        t.ask(1, Request::Start {}).unwrap();
        let life = &t[1].view()["players"][0]["life"];
        assert_eq!(*life, format.config().starting_life, "{}", format.name);
        for _ in 0..30 {
            t.click();
        }
        // The saved game finds its format again.
        assert!(t.saved.is_some());
    }
}

#[test]
fn banned_restricted_and_too_old() {
    let bolts = "4 Lightning Bolt\n56 Mountain";
    set(&mut room("modern"), 1, bolts).unwrap();
    let found = problems(&mut room("standard"), 1, bolts);
    assert_eq!(found, ["Lightning Bolt is not part of this format"]);

    let lotus = |n: u32| format!("{n} Black Lotus\n{} Swamp", 60 - n);
    assert_eq!(problems(&mut room("legacy"), 1, &lotus(1)), ["Black Lotus is banned"]);
    set(&mut room("vintage"), 1, &lotus(1)).unwrap();
    let found = problems(&mut room("vintage"), 1, &lotus(2));
    assert_eq!(found, ["2 copies of Black Lotus, which is restricted to 1"]);
}

/// A room that goes to another format asks for the decks again.
#[test]
fn another_format_for_the_same_decks() {
    let mut t = room("modern");
    set(&mut t, 1, "4 Lightning Bolt\n56 Mountain").unwrap();
    t.ask(1, Request::Ready { ready: true }).unwrap();
    let options: Changes = serde_json::from_str(r#"{"format": "standard"}"#).unwrap();
    t.ask(1, Request::Options { options }).unwrap();
    assert!(matches!(t[1].me(), SeatView::Player { ready: false, .. }));
    let refused = t.ask(1, Request::Ready { ready: true }).unwrap_err();
    assert_eq!(refused, ErrorCode::Deck);
}

#[test]
fn lists_from_elsewhere() {
    let mut t = room("commander");
    // Moxfield, with the commander only in the first line.
    let list = "1 Krenko, Mob Boss (DDN) 24 *F*\n1 abrade (HOU) 83 #Removal\n98 Mountain (ZEN) 242a\n";
    set(&mut t, 1, list).unwrap();
    assert!(t[1].notes[0].contains("Krenko, Mob Boss"), "{:?}", t[1].notes);
    // Archidekt says who it is, and what is not in the deck.
    let list = "1x Krenko, Mob Boss (ddn) 24 [Commander{top}]\n1x Counterspell (mh2) 267 [Maybeboard{noDeck}]\n99x Mountain (one) 275 [Land]";
    set(&mut t, 1, list).unwrap();
    assert_eq!(t[1].notes.len(), 1, "{:?}", t[1].notes);
    // The notes belong to one answer only.
    t.ask(1, Request::Ready { ready: true }).unwrap();
    assert!(t[1].notes.is_empty());

    // A line that nobody understands is not left out in silence.
    let list = "Commander\n1 Krenko, Mob Boss\n\nDeck\n98 Mountain\nFour score and seven";
    let found = problems(&mut t, 1, list);
    assert!(found[0].contains("99 cards"), "{found:?}");
    assert!(found[1].contains("Four score"), "{found:?}");
    let found = problems(&mut t, 1, "Hello!");
    assert!(found[0].contains("no cards"), "{found:?}");
}

/// Nothing is guessed about a list that is fine as it is: this is not a commander.
#[test]
fn a_good_list_stays_as_it_is() {
    let list = "1 Krenko, Mob Boss\n99 Mountain";
    let mut t = room("legacy");
    set(&mut t, 1, list).unwrap();
    assert!(t[1].notes.is_empty());
}

/// Whoever sends the worst lists that fit into a message does not stop the room.
#[test]
fn terrible_lists_take_no_time() {
    let fill = |line: &str| line.repeat(MAX_MESSAGE / line.len());
    let mut t = room("commander");
    let lists = [
        fill("(a) "),
        fill("1 A (b) (c) [d]\n"),
        fill("1 x [a] [b] [c] [d] [e] [f] [g] [h] [i] [j] [k] [l] [m] [n] [o] [p] [q] [r]\n"),
        format!("1 {}", "#a ".repeat(130)) + "\n" + &format!("1 x {}\n", "[a] ".repeat(95)).repeat(160),
        (0..8_000).map(|i| format!("1 x{i}\n")).collect(),
        (0..1_999).map(|i| format!("1 {i} a\n")).collect(),
        fill("\n"),
        fill("//"),
    ];
    for list in lists {
        let start = Instant::now();
        set(&mut t, 1, &list).unwrap_err();
        let took = start.elapsed();
        println!("{took:?} for {:?}", &list[..20]);
        assert!(took < Duration::from_secs(5), "{took:?} for {:?}", &list[..40]);
    }
}
