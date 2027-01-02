//! Matches of several games, and what happens between the games.

mod common;
use common::*;
use online_protocol::*;
use online_room::*;
use serde_json::{json, Value};

/// As in the other tests, with something to exchange.
const DECK: &str =
    "Deck\n24 Mountain\n16 Cindermaw Berserker\n10 Kiln Gambler\n10 Rushing Raider\n\nSideboard\n4 Timber Bear\n3 Forest";
const MINUTE: u64 = 60_000;

fn best_of(best_of: u32) -> Options {
    Options {
        best_of,
        ..options("open", 2)
    }
}

/// Ann and Ben begin a match.
fn of_two(seed: u64, options: Options) -> Table {
    let mut t = Table::new(seed, options);
    t.join(2, "Ben").unwrap();
    t.deck(1, DECK);
    t.deck(2, DECK);
    t.ask(1, Request::Start {}).unwrap();
    t
}

/// Ann against a bot.
fn against_a_bot(seed: u64, options: Options) -> Table {
    let mut t = Table::new(seed, options);
    t.deck(1, DECK);
    t.bot(1, "rules", DECK);
    t.ask(1, Request::Start {}).unwrap();
    t
}

fn standing(t: &Table, conn: Conn) -> &Value {
    &t[conn].game["match"]
}
fn next(t: &Table, conn: Conn) -> &Value {
    &standing(t, conn)["next"]
}

/// Main deck and sideboard with Timber Bears for Rushing Raiders.
fn with_bears(bears: u32) -> Request {
    let list = |v: Value| Some(serde_json::from_value(v).unwrap());
    Request::Sideboard {
        main: list(json!([
            ["Mountain", 24],
            ["Cindermaw Berserker", 16],
            ["Kiln Gambler", 10],
            ["Rushing Raider", 10 - bears],
            ["Timber Bear", bears]
        ])),
        sideboard: list(json!([
            ["Timber Bear", 4 - bears],
            ["Forest", 3],
            ["Rushing Raider", bears]
        ])),
    }
}

fn whole_match(mut t: Table, games: u32) {
    let mut decided = vec![];
    while t.phase() == Phase::Playing {
        if next(&t, 1).is_object() && decided.len() < standing(&t, 1)["game"].as_u64().unwrap() as usize {
            decided.push(t[1].game["revision"].clone());
            assert_eq!(t[1].count(), 0);
            assert!(t[1].view()["result"].is_object(), "the last game is still there to see");
        }
        if !t.click() {
            let next = t.room.next().expect("somebody has to move");
            t.wait(next.saturating_sub(t.now));
        }
    }
    let m = standing(&t, 1);
    let won = m["result"]["won"].as_u64().unwrap() as usize;
    assert_eq!(m["wins"][won], games / 2 + 1);
    assert_eq!(m["results"].as_array().unwrap().len(), decided.len() + 1);
    assert_eq!(t[1].game["game"], 1, "a match counts once in its room");
    assert!(next(&t, 1).is_null());
    t.ask(1, Request::Record {}).unwrap();
    let record = &t[1].other.last().unwrap()["record"];
    assert_eq!(record["setup"]["best_of"], games);
    let record = serde_json::from_value(record.clone()).unwrap();
    let open = |_: &str| Some(std::sync::Arc::new(rules_formats::DeckRules::open()) as _);
    let again = rules_session::Match::from_record(cards().db, &record, open).unwrap();
    assert_eq!(again.results().len(), decided.len() + 1);
}

#[test]
fn a_match_of_two_people() {
    whole_match(of_two(1, best_of(3)), 3);
}
#[test]
fn a_long_match() {
    whole_match(of_two(2, best_of(7)), 7);
}
#[test]
fn a_match_against_a_bot() {
    whole_match(against_a_bot(3, best_of(3)), 3);
}

#[test]
fn a_single_game_has_no_match() {
    let mut t = of_two(4, best_of(1));
    assert!(standing(&t, 1).is_null());
    assert_eq!(t.ask(1, KEEP), Err(ErrorCode::Illegal));
    t.ask(1, Request::ConcedeMatch {}).unwrap();
    assert_eq!(t.phase(), Phase::Over);
    assert_eq!(t.ask(1, KEEP), Err(ErrorCode::GameOver));
    assert_eq!(t[2].view()["result"], json!({"won": 1}));
}

#[test]
fn the_host_chooses_the_length() {
    let mut t = Table::new(5, options("commander", 4));
    let set = |t: &mut Table, v: Value| {
        let options = serde_json::from_value(v).unwrap();
        t.ask(1, Request::Options { options })?;
        let o = t[1].room.as_ref().unwrap().options.clone();
        Ok::<_, ErrorCode>((&*o.format == "commander", o.seats, o.best_of))
    };
    // Commander has no sideboards.
    assert_eq!(set(&mut t, json!({"best_of": 3})), Ok((true, 4, 1)));
    assert_eq!(set(&mut t, json!({"format": "open", "best_of": 3})), Ok((false, 2, 3)));
    assert_eq!(set(&mut t, json!({"pace_ms": 1})), Ok((false, 2, 3)));
    assert_eq!(set(&mut t, json!({"seats": 4})), Ok((false, 4, 1)));
    for wrong in [0, 2, 9] {
        assert_eq!(set(&mut t, json!({"best_of": wrong})), Err(ErrorCode::BadRequest));
    }
    t.join(2, "Ben").unwrap();
    t.join(3, "Cleo").unwrap();
    let options = serde_json::from_value(json!({"best_of": 3})).unwrap();
    let why = t.ask_why(1, Request::Options { options }).unwrap_err();
    assert!(
        why.message.contains("3 seats") && why.message.contains("two players"),
        "{why}"
    );
    t.ask(3, Request::Leave {}).unwrap();
    t.deck(2, DECK);
    assert_eq!(set(&mut t, json!({"best_of": 5})), Ok((false, 2, 5)));
    assert!(
        matches!(t[2].me(), SeatView::Player { ready: false, .. }),
        "they agreed to something else"
    );
    assert_eq!(set(&mut t, json!({"format": "commander"})), Ok((true, 2, 1)));
    let big = Table::new(5, Options { seats: 6, ..best_of(3) });
    assert_eq!(big[1].room.as_ref().unwrap().options.seats, 2);
}

#[test]
fn decks_change_between_two_games() {
    let mut t = of_two(6, best_of(3));
    assert_eq!(t.ask(1, with_bears(2)), Err(ErrorCode::Illegal), "not during a game");
    t.ask(1, Request::Concede {}).unwrap();
    assert_eq!(t.phase(), Phase::Playing);
    let m = standing(&t, 2);
    assert_eq!(
        (&m["wins"], &m["next"]["ready"]),
        (&json!([0, 1]), &json!([false, false]))
    );
    assert_eq!(t.ask(1, Request::Concede {}), Err(ErrorCode::GameOver));
    assert_eq!(t.ask(1, Request::Record {}), Err(ErrorCode::BadRequest));
    let choose = Request::Choose {
        revision: t[1].revision(),
        option: 0,
        game: None,
    };
    assert_eq!(t.ask(1, choose), Err(ErrorCode::GameOver));

    // Not with other cards, or too few.
    let list = |v: Value| Some(serde_json::from_value(v).unwrap());
    let cards_from_nowhere = Request::Sideboard {
        main: list(json!([["Mountain", 60]])),
        sideboard: list(json!([])),
    };
    let why = t.ask_why(1, cards_from_nowhere).unwrap_err();
    assert!(
        why.code == ErrorCode::Illegal && why.message.contains("Mountain"),
        "{why}"
    );
    let half = Request::Sideboard {
        main: list(json!([["Mountain", 60]])),
        sideboard: None,
    };
    assert_eq!(t.ask(1, half), Err(ErrorCode::BadRequest));

    // The other one only learns that it is done.
    t[2].keep = true;
    t[2].heard.clear();
    t.ask(1, with_bears(3)).unwrap();
    assert_eq!(next(&t, 1)["ready"], json!([true, false]));
    assert_eq!(next(&t, 2)["ready"], json!([true, false]));
    assert_eq!(
        next(&t, 2)["deck"]["sideboard"],
        json!([["Timber Bear", 4], ["Forest", 3]])
    );
    assert!(!t[2].heard.contains(r#"["Timber Bear",3]"#));
    let own = &next(&t, 1)["deck"]["main"];
    assert!(own.as_array().unwrap().contains(&json!(["Timber Bear", 3])));
    // Another idea, and then it goes on.
    t.ask(1, with_bears(4)).unwrap();
    t.ask(2, KEEP).unwrap();
    assert_eq!((&standing(&t, 1)["game"], next(&t, 1)), (&json!(2), &Value::Null));
    assert_eq!(t[1].decision()["kind"], "first_turn", "who lost chooses who begins");
    t.ask(2, Request::Concede {}).unwrap();
    let own = &next(&t, 1)["deck"]["main"];
    assert!(own.as_array().unwrap().contains(&json!(["Timber Bear", 4])));
    assert!(t[1].seen == t[2].seen);
}

#[test]
fn giving_up_the_match() {
    let mut t = of_two(7, best_of(5));
    t.ask(2, Request::ConcedeMatch {}).unwrap();
    assert_eq!(t.phase(), Phase::Over);
    assert_eq!(standing(&t, 1)["result"], json!({"won": 0}));
    assert_eq!(t.ask(1, Request::ConcedeMatch {}), Err(ErrorCode::GameOver));

    // Also between two games, and by leaving the room.
    for request in [Request::ConcedeMatch {}, Request::Leave {}] {
        let mut t = of_two(8, best_of(3));
        t.ask(1, Request::Concede {}).unwrap();
        t.ask(2, request).unwrap();
        assert_eq!(t.phase(), Phase::Over);
        assert_eq!(standing(&t, 1)["result"], json!({"won": 0}));
    }
    let mut t = of_two(9, best_of(3));
    t.ask(1, Request::Leave {}).unwrap();
    assert_eq!(standing(&t, 2)["result"], json!({"won": 1}));
}

#[test]
fn nobody_is_hurried_without_a_clock() {
    let mut t = of_two(10, best_of(3));
    t.ask(1, Request::Concede {}).unwrap();
    t.ask(1, KEEP).unwrap();
    t.wait(60 * MINUTE);
    assert_eq!(next(&t, 1)["ready"], json!([true, false]));
    // The host can let a bot go on for somebody who does not come to an end.
    let help = |bot: Option<&str>| Request::StandIn {
        seat: 1,
        bot: bot.map(str::to_string),
    };
    t.ask(1, help(Some("rules"))).unwrap();
    assert_eq!(standing(&t, 1)["game"], 2);
    t.ask(2, help(None)).unwrap();
    t.ask(2, Request::Concede {}).unwrap();
    assert_eq!(next(&t, 1)["ready"], json!([false, false]));
    assert_eq!(
        t.ask(1, help(Some("rules"))),
        Err(ErrorCode::BadRequest),
        "they have just begun"
    );
}

#[test]
fn who_is_away_for_too_long_keeps_the_deck() {
    let mut t = of_two(11, best_of(3));
    t.ask(1, Request::Concede {}).unwrap();
    t.ask(1, KEEP).unwrap();
    t.wait(10 * MINUTE);
    t.gone(2);
    t.wait(3 * MINUTE - 1);
    assert_eq!(standing(&t, 1)["game"], 1);
    // Coming back is enough to have time again.
    t.resume(2, 3).unwrap();
    t.wait(10 * MINUTE);
    assert_eq!(standing(&t, 1)["game"], 1);
    t.gone(3);
    t.wait(3 * MINUTE);
    assert_eq!(standing(&t, 1)["game"], 2);
    t.resume(3, 4).unwrap();
    assert_eq!(t[4].seen, t[1].seen);
    t.clients.retain(|conn, _| [1, 4].contains(conn));
    t.play_to_the_end();
}

#[test]
fn a_clock_also_runs_between_games() {
    let clock = Some(Clock {
        free_s: 10,
        reserve_s: 100,
    });
    let mut t = of_two(12, Options { clock, ..best_of(3) });
    let asked = t[1].count() == 0;
    t.wait(50_000);
    let (slow, other) = if asked { (2, 1) } else { (1, 2) };
    t.ask(slow, Request::Concede {}).unwrap();
    let clock = |t: &Table| t[1].game["clock"].clone();
    let left = clock(&t)["reserve_ms"].clone();
    assert_eq!(left[slow as usize - 1], 60_000);
    assert_eq!(
        (&clock(&t)["seat"], &clock(&t)["sideboard_ms"]),
        (&Value::Null, &json!(3 * MINUTE))
    );
    t.ask(slow, KEEP).unwrap();
    t.wait(MINUTE);
    (t[1].seen, t[1].log) = (0, vec![]);
    t.ask(1, Request::Look { seen: 0, game: None }).unwrap();
    assert_eq!(clock(&t)["sideboard_ms"], 2 * MINUTE);
    t.wait(2 * MINUTE - 1);
    assert_eq!(standing(&t, other)["game"], 1);
    t.wait(1);
    assert_eq!(standing(&t, other)["game"], 2);
    assert!(clock(&t).get("sideboard_ms").is_none());
    assert_eq!(clock(&t)["reserve_ms"], json!([100_000, 100_000]), "new for each game");
}

#[test]
fn a_match_goes_on_after_the_server_was_stopped() {
    let mut t = of_two(13, best_of(3));
    for _ in 0..30 {
        t.click();
    }
    t.ask(1, Request::Concede {}).unwrap();
    t.ask(1, with_bears(2)).unwrap();
    for between in [true, false] {
        if !between {
            t.ask(2, KEEP).unwrap();
            for _ in 0..40 {
                t.click();
            }
        }
        let before = [1, 2].map(|c| (t[c].view(), t[c].game["match"].clone(), t[c].revision()));
        t.room.handle(t.now, Input::Stop);
        t.pump();
        t.now += 60 * MINUTE;
        let mut new = t.restart(14);
        for conn in [1, 2] {
            let (token, seen) = (t[conn].token.clone(), t[conn].seen);
            let client = Client {
                seen,
                log: t[conn].log.clone(),
                ..Client::default()
            };
            new.clients.insert(conn, client);
            let seen = seen as usize;
            let game = Some(1);
            new.enter(conn, Entry::Resume { token, seen, game }).unwrap();
        }
        let after = [1, 2].map(|c| (new[c].view(), new[c].game["match"].clone(), new[c].revision()));
        assert!(before == after, "{between}");
        t = new;
    }
    t.play_to_the_end();
}

/// Nobody here, nothing happens.
#[test]
fn an_empty_room_does_not_go_on() {
    let mut t = against_a_bot(15, best_of(3));
    t.ask(1, Request::Concede {}).unwrap();
    assert_eq!(next(&t, 1)["ready"], json!([false, true]), "the bot is ready at once");
    t.gone(1);
    t.wait(4 * MINUTE);
    t.resume(1, 2).unwrap();
    assert_eq!(next(&t, 2)["ready"], json!([false, true]));
    t.ask(2, with_bears(1)).unwrap();
    assert_eq!(standing(&t, 2)["game"], 2);
}

/// With a bot for everybody the next game begins at once, but not before those who are
/// slow have heard of the end of the last one.
#[test]
fn everybody_sees_the_end_of_a_game() {
    let mut t = of_two(16, best_of(7));
    let stand_in = |seat| Request::StandIn {
        seat,
        bot: Some("rules".into()),
    };
    t[2].slow = true;
    t.ask(1, stand_in(0)).unwrap();
    t.ask(2, stand_in(1)).unwrap();
    for _ in 0..100_000 {
        if t.phase() == Phase::Over {
            break;
        }
        // The client checks that no events are missing.
        t.wait(0);
        t.room.handle(t.now, Input::Sent { conn: 2 });
        t.pump();
    }
    assert_eq!(t.phase(), Phase::Over);
    assert!(standing(&t, 2)["results"].as_array().unwrap().len() >= 4);
}

/// "Until turn 9" was about the game before.
#[test]
fn skipping_ends_with_the_game() {
    let mut t = of_two(17, best_of(3));
    for conn in [1, 2] {
        let skip = json!({"stops": "always", "skip": {"turn": 9, "whatever_happens": true}});
        t.ask(conn, Request::Prefs(serde_json::from_value(skip).unwrap()))
            .unwrap();
    }
    t.ask(1, Request::Concede {}).unwrap();
    t.ask(1, KEEP).unwrap();
    t.ask(2, KEEP).unwrap();
    for _ in 0..40 {
        t.click();
        let asked = [1, 2].into_iter().find(|c| t[*c].count() > 0).unwrap();
        if t[asked].decision()["kind"] == "priority" {
            return assert_eq!(t[asked].view()["turn"], 1);
        }
    }
    panic!("nobody got priority");
}
