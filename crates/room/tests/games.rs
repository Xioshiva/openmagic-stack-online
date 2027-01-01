//! Whole games, and what each player gets to see of them.

mod common;
use common::*;
use online_protocol::*;
use online_room::*;
use serde_json::Value;
use std::collections::BTreeSet;

fn commander(players: usize, seats: usize, seed: u64) -> Table {
    let mut t = Table::new(seed, options("commander", seats));
    for conn in 2..=players as u64 {
        t.join(conn, &format!("Player {conn}")).unwrap();
    }
    for conn in 1..=players as u64 {
        t.deck(conn, deck(conn as usize));
    }
    for seat in players..seats {
        t.bot(seat, ["rules", "random"][seat % 2], deck(seat));
    }
    t
}

/// Random clicks against bots and others.
fn play(players: usize, seats: usize, seed: u64) {
    let mut t = commander(players, seats, seed);
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..600 {
        if t.phase() == Phase::Playing {
            t.click();
        }
    }
    // Nobody wins by clicking at random, so after a while bots help out.
    for conn in 1..=players as u64 {
        let seat = conn as usize - 1;
        let help = Request::StandIn {
            seat,
            bot: Some("rules".into()),
        };
        assert!(matches!(t.ask(conn, help), Ok(()) | Err(ErrorCode::GameOver)));
    }
    t.play_to_the_end();
    for conn in 1..=players as u64 {
        let c = &t[conn];
        assert!(c.view()["result"].is_object());
        assert_eq!(c.log.len() as u64, c.seen);
        assert!(matches!(c.me(), SeatView::Player { ready: false, .. }));
    }
}

// One test each, so that they run side by side.
#[test]
fn a_whole_game_of_one_and_a_bot() {
    play(1, 2, 1);
}
#[test]
fn a_whole_game_of_two() {
    play(2, 2, 2);
}
#[test]
fn a_whole_game_of_two_and_a_bot() {
    play(2, 3, 3);
}
#[test]
fn a_whole_game_of_one_and_three_bots() {
    play(1, 4, 4);
}
#[test]
fn a_whole_game_of_four() {
    play(4, 4, 5);
}
#[test]
fn a_whole_game_of_three_and_two_bots() {
    play(3, 5, 6);
}
#[test]
fn a_whole_game_of_six() {
    play(6, 6, 7);
}

/// Names of cards in one of the player's own zones.
fn names(cards: &Value) -> BTreeSet<String> {
    let name = |c: &Value| c["now"]["name"].as_str().map(str::to_string);
    cards.as_array().into_iter().flatten().filter_map(name).collect()
}

/// Each deck has cards that no other deck has. As long as they were only in its
/// owner's hand, nobody else may get a message with their name.
#[test]
fn nobody_hears_of_cards_in_other_hands() {
    for seed in 0..3 {
        let mut t = commander(4, 4, 20 + seed);
        let lists: Vec<BTreeSet<String>> = (1..=4)
            .map(|n| deck(n).parse::<rules_formats::Deck>().unwrap())
            .map(|d| d.main.into_iter().map(|(name, _)| name).collect())
            .collect();
        for conn in 1..=4 {
            t[conn].keep = true;
        }
        t.ask(1, Request::Start {}).unwrap();
        let mut public = vec![BTreeSet::new(); 4];
        let mut secrets = 0;
        for _ in 0..1500 {
            if t.phase() == Phase::Over || !t.click() {
                break;
            }
            for me in 0..4 {
                let c = &t[me as u64 + 1];
                let v = c.view();
                let mut seen = names(&v["battlefield"]);
                seen.extend(names(&v["exile"]));
                for p in v["players"].as_array().unwrap() {
                    seen.extend(names(&p["graveyard"]));
                    seen.extend(names(&p["command"]));
                }
                for s in v["stack"].as_array().unwrap() {
                    seen.extend(s["name"].as_str().map(str::to_string));
                }
                for line in &c.log {
                    // Somebody had to show or discard it.
                    seen.extend(names(&line["event"]["cards"]));
                }
                public.iter_mut().for_each(|p| p.extend(seen.clone()));
            }
            for me in 0..4 {
                let own = names(&t[me as u64 + 1].view()["hand"]);
                for name in own.difference(&public[me]) {
                    if lists.iter().filter(|l| l.contains(name)).count() > 1 {
                        continue;
                    }
                    secrets += 1;
                    for other in (0..4).filter(|o| *o != me) {
                        let heard = &t[other as u64 + 1].heard;
                        if let Some(at) = heard.find(name) {
                            let from = heard[..at].char_indices().rev().nth(600).map_or(0, |(i, _)| i);
                            panic!(
                                "{name} of player {me} came to {other}: {}",
                                &heard[from..at + name.len()]
                            );
                        }
                    }
                }
            }
            for conn in 1..=4 {
                t[conn].heard.clear();
            }
        }
        assert!(secrets > 1000, "{secrets}");
    }
}

#[test]
fn tokens_and_the_record_stay_with_the_server() {
    let mut t = commander(2, 2, 40);
    t[1].keep = true;
    t[2].keep = true;
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..50 {
        t.click();
    }
    let token = t[1].token.clone();
    assert!(!t[2].heard.contains(&token));
    assert!(!t.saved.as_ref().unwrap().contains(&token), "only its hash is saved");
    assert!(!t[1].heard.contains("seed") && !t[2].heard.contains("seed"));
    assert_eq!(t.ask(1, Request::Record {}), Err(ErrorCode::BadRequest));
    t.ask(2, Request::Concede {}).unwrap();
    assert_eq!(t.phase(), Phase::Over);
    t.ask(1, Request::Record {}).unwrap();
    let record = &t[1].other.last().unwrap()["record"];
    assert!(record["setup"]["seed"].is_string());
    // Whoever comes later gets nothing of that game.
    t.ask(2, Request::Leave {}).unwrap();
    t.join(3, "Late").unwrap();
    assert_eq!(t[3].updates, 0);
    assert_eq!(t.ask(3, Request::Record {}), Err(ErrorCode::BadRequest));
}

#[test]
fn wrong_answers_change_nothing() {
    let mut t = commander(3, 3, 50);
    assert_eq!(t.ask(1, Request::Concede {}), Err(ErrorCode::BadRequest));
    let early = Request::Choose {
        revision: 0,
        option: 0,
        game: None,
    };
    assert_eq!(t.ask(1, early), Err(ErrorCode::BadRequest));
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..200 {
        t.click();
        let asked = (1..=3).find(|c| t[*c].count() > 0).unwrap();
        let other = asked % 3 + 1;
        let (revision, count) = (t[asked].revision(), t[asked].count());
        let updates = t[other].updates;
        let choose = |revision, option, game| Request::Choose { revision, option, game };
        assert_eq!(t.ask(other, choose(revision, 0, None)), Err(ErrorCode::NotYourDecision));
        assert_eq!(t.ask(asked, choose(revision, count, None)), Err(ErrorCode::Illegal));
        assert_eq!(
            t.ask(asked, choose(revision, usize::MAX, None)),
            Err(ErrorCode::Illegal)
        );
        assert_eq!(t.ask(asked, choose(revision + 1, 0, None)), Err(ErrorCode::Stale));
        assert_eq!(t.ask(asked, choose(revision, 0, Some(7))), Err(ErrorCode::Stale));
        let back = Request::TakeBack { revision, game: None };
        assert!(t.ask(other, back).is_err());
        assert_eq!(
            t.ask(
                asked,
                Request::Deck {
                    list: SMALL.into(),
                    name: String::new()
                }
            ),
            Err(ErrorCode::BadRequest)
        );
        assert_eq!(t.ask(1, Request::Start {}), Err(ErrorCode::BadRequest));
        assert_eq!(t[asked].revision(), revision);
        assert_eq!(t[other].updates, updates);
    }
}

#[test]
fn a_game_goes_on_after_the_server_was_stopped() {
    let mut t = commander(3, 4, 60);
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..300 {
        t.click();
    }
    let before: Vec<Value> = (1..=3).map(|c| t[c].view()).collect();
    t.room.handle(t.now, Input::Stop);
    t.pump();
    assert_eq!((t.ended, t[2].bye), (Some(false), Some(Goodbye::Closing)));
    t.now += 3_600_000;
    let mut new = t.restart(61);
    for conn in 1..=3 {
        let token = t[conn].token.clone();
        let seen = t[conn].seen;
        new.clients.insert(
            conn,
            Client {
                seen,
                log: t[conn].log.clone(),
                ..Client::default()
            },
        );
        new.enter(
            conn,
            Entry::Resume {
                token,
                seen: seen as usize,
                game: None,
            },
        )
        .unwrap();
        assert_eq!(new[conn].seat as u64, conn - 1);
        assert_eq!(new[conn].view(), before[conn as usize - 1]);
    }
    new.play_to_the_end();
}

#[test]
fn several_games_in_one_room() {
    let mut t = Table::new(70, options("open", 3));
    t.join(2, "Bob").unwrap();
    for game in 1..=3 {
        t.deck(1, SMALL);
        t.deck(2, SMALL);
        t.ask(1, Request::Start {}).unwrap();
        assert_eq!(t[2].game["game"], game);
        // The free seat went away for the game, and comes back after it.
        assert_eq!(t[1].room.as_ref().unwrap().seats.len(), 2);
        t.play_to_the_end();
        assert_eq!(t[1].room.as_ref().unwrap().seats.len(), 3);
    }
}

#[test]
fn players_can_take_back_taps() {
    let mut t = commander(2, 2, 80);
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..3000 {
        let asked = (1..=2).find(|c| t[*c].count() > 0).unwrap();
        if t[asked].game["can_take_back"] == true {
            let revision = t[asked].revision();
            t.ask(
                asked,
                Request::TakeBack {
                    revision,
                    game: Some(1),
                },
            )
            .unwrap();
            assert!(t[asked].revision() > revision || t[asked].revision() < revision);
            return;
        }
        t.click();
    }
    panic!("nobody ever tapped anything");
}
