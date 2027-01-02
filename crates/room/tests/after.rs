//! After a game: the next cards, and hands for everybody to see.

mod common;
use common::*;
use online_protocol::*;
use serde_json::{json, Value};

fn next_card(seat: Option<usize>) -> Request {
    Request::NextCard { seat }
}
fn show_hand(seat: Option<usize>) -> Request {
    Request::ShowHand { seat }
}

/// Ann, Ben and a bot.
fn of_three(seed: u64) -> Table {
    let mut t = Table::new(seed, options("open", 3));
    t.join(2, "Ben").unwrap();
    t.deck(1, SMALL);
    t.deck(2, SMALL);
    t.bot(2, "rules", SMALL);
    t.ask(1, Request::Start {}).unwrap();
    t
}

fn after(t: &Table, conn: u64, seat: usize) -> &Value {
    &t[conn].game["after"][seat]
}

#[test]
fn everybody_decides_about_their_own_cards() {
    let mut t = of_three(1);
    for _ in 0..20 {
        t.click();
    }
    for seat in [None, Some(0), Some(2)] {
        assert_eq!(
            t.ask(1, next_card(seat)),
            Err(ErrorCode::Illegal),
            "not during the game"
        );
        assert_eq!(t.ask(1, show_hand(seat)), Err(ErrorCode::Illegal));
    }
    assert!(t[1].game["after"].is_null());
    t.play_to_the_end();

    let left = after(&t, 1, 0)["left"].as_u64().unwrap();
    assert!(after(&t, 1, 0)["hand"].is_array() && after(&t, 2, 0)["hand"].is_null());
    t.ask(1, next_card(None)).unwrap();
    t.ask(1, next_card(Some(0))).unwrap();
    assert_eq!(after(&t, 1, 0)["next"].as_array().unwrap().len(), 2);
    assert_eq!(after(&t, 2, 0), &json!({"left": left - 2, "shown": false}));
    t.ask(1, show_hand(None)).unwrap();
    for field in ["hand", "next"] {
        assert!(after(&t, 2, 0)[field].is_array());
        assert_eq!(after(&t, 2, 0)[field], after(&t, 1, 0)[field]);
    }

    for request in [next_card(Some(1)), show_hand(Some(1)), show_hand(Some(7))] {
        assert_eq!(
            t.ask(1, request),
            Err(ErrorCode::BadRequest),
            "these are not their cards"
        );
    }
    // A bot has nothing against it, whoever asks.
    t.ask(2, show_hand(Some(2))).unwrap();
    t.ask(1, next_card(Some(2))).unwrap();
    assert_eq!(after(&t, 1, 2)["next"].as_array().unwrap().len(), 1);
    assert!(after(&t, 2, 2)["hand"].is_array());
}

#[test]
fn nobody_shows_the_cards_of_somebody_who_left() {
    let mut t = of_three(2);
    t.ask(2, Request::Leave {}).unwrap();
    t.play_to_the_end();
    // Somebody else has the seat now.
    t.join(3, "Cleo").unwrap();
    assert_eq!(t[3].seat, 1);
    for request in [next_card(None), show_hand(None), show_hand(Some(2))] {
        assert_eq!(t.ask(3, request), Err(ErrorCode::BadRequest));
    }
    t.ask(3, Request::Leave {}).unwrap();
    t.bot(1, "rules", SMALL);
    assert_eq!(t.ask(1, show_hand(Some(1))), Err(ErrorCode::BadRequest));
    assert!(after(&t, 1, 1)["hand"].is_null());
}

#[test]
fn also_between_two_games_of_a_match() {
    let mut t = Table::new(
        3,
        Options {
            best_of: 3,
            ..options("open", 2)
        },
    );
    t.join(2, "Ben").unwrap();
    t.deck(1, SMALL);
    t.deck(2, SMALL);
    assert_eq!(t.ask(1, show_hand(None)), Err(ErrorCode::BadRequest));
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..10 {
        t.click();
    }
    t.ask(2, Request::Concede {}).unwrap();
    t.ask(2, next_card(None)).unwrap();
    t.ask(2, show_hand(None)).unwrap();
    assert_eq!(after(&t, 1, 1)["next"].as_array().unwrap().len(), 1);
    assert_eq!(after(&t, 2, 0)["shown"], false);
    t.ask(1, KEEP).unwrap();
    t.ask(2, KEEP).unwrap();
    assert!(t[1].game["after"].is_null(), "nothing of it is in the next game");
    assert_eq!(t.ask(1, next_card(None)), Err(ErrorCode::Illegal));
}
