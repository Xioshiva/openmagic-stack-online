//! Coming, going, coming back, and who decides for whom.

mod common;
use common::*;
use online_protocol::*;
use online_room::*;

const MINUTE: u64 = 60_000;

fn two(seed: u64, options: Options) -> Table {
    let mut t = Table::new(seed, options);
    t.join(2, "Bob").unwrap();
    t.deck(1, SMALL);
    t.deck(2, SMALL);
    t
}

fn playing(seed: u64, options: Options) -> Table {
    let mut t = two(seed, options);
    t.ask(1, Request::Start {}).unwrap();
    t
}

fn player(t: &Table, seat: usize) -> (bool, Option<String>, bool) {
    match &t
        .clients
        .values()
        .find(|c| c.bye.is_none())
        .unwrap()
        .room
        .as_ref()
        .unwrap()
        .seats[seat]
    {
        SeatView::Player {
            connected,
            stand_in,
            left,
            ..
        } => (*connected, stand_in.clone(), *left),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_lobby() {
    let mut t = Table::new(1, options("open", 3));
    t.join(2, "  ann ").unwrap();
    t.join(3, "ANN").unwrap();
    let names: Vec<String> = t[1]
        .room
        .as_ref()
        .unwrap()
        .seats
        .iter()
        .map(|s| match s {
            SeatView::Player { name, .. } => name.clone(),
            _ => panic!(),
        })
        .collect();
    assert_eq!(names, ["Ann", "ann 2", "ANN 3"]);
    assert_eq!(t.join(4, "Late"), Err(ErrorCode::NoSeat));
    assert_eq!(t.join(4, "\u{202e}\n"), Err(ErrorCode::NoSeat));

    // Only the host sets things up.
    for request in [
        Request::Start {},
        Request::Options {
            options: options("open", 4).into(),
        },
        Request::Free { seat: 2 },
        Request::Bot {
            seat: 2,
            bot: "rules".into(),
            list: SMALL.into(),
            name: None,
            figure: None,
            deck: String::new(),
        },
    ] {
        assert_eq!(t.ask(2, request), Err(ErrorCode::NotHost));
    }
    assert_eq!(
        t.ask(
            1,
            Request::Options {
                options: options("open", 2).into()
            }
        ),
        Err(ErrorCode::BadRequest)
    );
    assert_eq!(
        t.ask(
            1,
            Request::Options {
                options: options("nothing", 3).into()
            }
        ),
        Err(ErrorCode::BadRequest)
    );
    assert_eq!(t.ask(1, Request::Free { seat: 0 }), Err(ErrorCode::BadRequest));
    assert_eq!(t.ask(1, Request::Free { seat: 9 }), Err(ErrorCode::NoSeat));
    t.ask(1, Request::Free { seat: 1 }).unwrap();
    assert_eq!(t[2].bye, Some(Goodbye::Removed));
    t.bot(1, "rules", SMALL);
    assert_eq!(
        t.ask(
            1,
            Request::Bot {
                seat: 1,
                bot: "genius".into(),
                list: SMALL.into(),
                name: None,
                figure: None,
                deck: String::new(),
            }
        ),
        Err(ErrorCode::BadRequest)
    );
    assert_eq!(
        t.ask(
            1,
            Request::Bot {
                seat: 2,
                bot: "rules".into(),
                list: SMALL.into(),
                name: None,
                figure: None,
                deck: String::new(),
            }
        ),
        Err(ErrorCode::NoSeat)
    );

    // Nothing starts before everybody is ready.
    t.deck(1, SMALL);
    assert_eq!(t.ask(1, Request::Start {}), Err(ErrorCode::NotReady));
    assert_eq!(t.ask(3, Request::Ready { ready: true }), Err(ErrorCode::NotReady));
    t.deck(3, SMALL);
    // Other rules: everybody has to look again.
    t.ask(
        1,
        Request::Options {
            options: options("commander", 3).into(),
        },
    )
    .unwrap();
    assert_eq!(t.ask(1, Request::Ready { ready: true }), Err(ErrorCode::Deck));
    assert_eq!(t.ask(1, Request::Start {}), Err(ErrorCode::NotReady));
    t.ask(
        1,
        Request::Options {
            options: options("open", 3).into(),
        },
    )
    .unwrap();
    t.ask(1, Request::Ready { ready: true }).unwrap();
    t.ask(3, Request::Ready { ready: true }).unwrap();
    t.ask(1, Request::Start {}).unwrap();
    assert_eq!(t.join(5, "Later"), Err(ErrorCode::NoSeat));
    t.play_to_the_end();
}

#[test]
fn decks() {
    let mut t = Table::new(2, options("sixty_card", 2));
    let mut set = |list: &str| {
        t.ask(
            1,
            Request::Deck {
                list: list.into(),
                name: "x".into(),
            },
        )
    };
    assert_eq!(set("Deck\n60 mountain"), Ok(()));
    assert_eq!(set("Deck\n60 No Such Card"), Err(ErrorCode::Deck));
    assert_eq!(set("Deck\n59 Mountain"), Err(ErrorCode::Deck));
    assert_eq!(set("Deck\n4000000000 Mountain"), Err(ErrorCode::Deck));
    assert_eq!(
        set("Deck\n60 Mountain\n\nSideboard\n4000000000 Mountain"),
        Err(ErrorCode::Deck)
    );
    assert_eq!(
        set("Deck\n18446744073709551615 Mountain\n2 Mountain"),
        Err(ErrorCode::Deck)
    );
    assert_eq!(set(""), Err(ErrorCode::Deck));
    assert_eq!(set("\0\u{ffff}"), Err(ErrorCode::Deck));
    assert!(
        matches!(t[1].me(), SeatView::Player { deck: Some(d), .. } if d.cards == 60),
        "the last good deck stays"
    );
}

#[test]
fn a_lost_connection_misses_nothing() {
    let mut t = playing(3, options("open", 2));
    for round in 0..40 {
        for _ in 0..5 {
            t.click();
        }
        if t.phase() == Phase::Over {
            break;
        }
        let old = t.clients.iter().rfind(|(_, c)| c.seat == 1).map(|(c, _)| *c).unwrap();
        let new = 10 + round;
        if round % 2 == 0 {
            t.gone(old);
            assert!(!player(&t, 1).0);
            t.clients.get_mut(&old).unwrap().bye = Some(Goodbye::TooSlow);
            if t[1].count() > 0 {
                t.click();
            }
            t.resume(old, new).unwrap();
        } else {
            // Here the old connection is still there.
            t.resume(old, new).unwrap();
            assert_eq!(t[old].bye, Some(Goodbye::TakenOver));
        }
        assert!(player(&t, 1).0);
        assert_eq!(t[new].seat, 1);
        assert_eq!(t[new].log.len() as u64, t[new].seen);
    }
    t.play_to_the_end();
    let log = |seat| t.clients.values().rfind(|c| c.seat == seat).unwrap().log.len();
    assert_eq!(log(0), log(1));
}

#[test]
fn tokens_fit_one_seat() {
    let mut t = playing(4, options("open", 2));
    for token in ["", "0", &"0".repeat(32), &"x".repeat(60_000)] {
        let entry = Entry::Resume {
            token: token.into(),
            seen: 0,
            game: None,
        };
        assert_eq!(t.enter(9, entry), Err(ErrorCode::Token));
    }
    // A number that is too high shows the log from its end.
    let token = t[2].token.clone();
    t.clients.remove(&9);
    t.room.handle(
        t.now,
        Input::Enter {
            conn: 2,
            id: None,
            entry: Entry::Resume {
                token,
                seen: usize::MAX,
                game: None,
            },
        },
    );
}

#[test]
fn leaving_a_game_gives_up() {
    let mut t = playing(5, options("open", 2));
    let token = t[2].token.clone();
    t.ask(2, Request::Leave {}).unwrap();
    assert_eq!(t[2].bye, Some(Goodbye::Left));
    assert_eq!(t.phase(), Phase::Over);
    assert_eq!(
        t.enter(
            3,
            Entry::Resume {
                token,
                seen: 0,
                game: None
            }
        ),
        Err(ErrorCode::Token)
    );
    // Their seat is free for the next game.
    t.join(4, "Cleo").unwrap();
    t.ask(1, Request::Leave {}).unwrap();
    t.ask(4, Request::Leave {}).unwrap();
    assert_eq!(t.ended, Some(true), "nobody can come back, so nothing is kept");
}

#[test]
fn a_game_of_many_goes_on_when_the_host_leaves() {
    let mut t = Table::new(6, options("open", 4));
    for conn in 2..=4 {
        t.join(conn, "Somebody").unwrap();
    }
    for conn in 1..=4 {
        t.deck(conn, SMALL);
    }
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..20 {
        t.click();
    }
    t.ask(1, Request::Leave {}).unwrap();
    assert_eq!(t.phase(), Phase::Playing);
    assert_eq!(t[2].room.as_ref().unwrap().host, 1);
    assert!(player(&t, 0).2);
    assert_eq!(
        t.ask(
            2,
            Request::StandIn {
                seat: 0,
                bot: Some("rules".into())
            }
        ),
        Err(ErrorCode::NoSeat)
    );
    t.play_to_the_end();
    assert_eq!(t[2].room.as_ref().unwrap().seats[0], SeatView::Free);
}

#[test]
fn a_bot_can_help_out() {
    let mut t = playing(7, options("open", 2));
    let stand_in = |seat, on: bool| Request::StandIn {
        seat,
        bot: on.then(|| "rules".into()),
    };
    // For oneself, at any time.
    t.ask(2, stand_in(1, true)).unwrap();
    assert!(player(&t, 1).1.is_some());
    for _ in 0..10 {
        assert_eq!(t[2].count(), 0);
        t.click();
    }
    t.ask(2, stand_in(1, false)).unwrap();
    assert_eq!(t.ask(2, stand_in(0, true)), Err(ErrorCode::NotHost));

    let mut t = playing(8, options("open", 2));
    while t[2].count() == 0 {
        t.click();
    }
    // For others, the host has to wait, unless they are gone.
    assert_eq!(t.ask(1, stand_in(1, true)), Err(ErrorCode::BadRequest));
    t.wait(3 * MINUTE);
    t.ask(1, stand_in(1, true)).unwrap();
    let revision = t[1].revision();
    let choose = Request::Choose {
        revision,
        option: 0,
        game: None,
    };
    assert_eq!(t.ask(2, choose), Err(ErrorCode::NotYourDecision));
    t.ask(1, stand_in(1, false)).unwrap();
    t.gone(2);
    t[2].bye = Some(Goodbye::TooSlow);
    t.ask(1, stand_in(1, true)).unwrap();
    t.resume(2, 3).unwrap();
    assert_eq!(player(&t, 1).1, None, "whoever comes back decides again");
    t.play_to_the_end();
}

#[test]
fn the_clock() {
    let clock = Clock {
        free_s: 10,
        reserve_s: 60,
    };
    let mut t = playing(
        9,
        Options {
            clock: Some(clock),
            ..options("open", 2)
        },
    );
    // The first questions are about the hands.
    while t[1].game["decision"]["kind"] != "priority" {
        assert!(t.click());
    }
    let asked = 1;
    let seat = t[asked].seat;
    let clock = |t: &Table| -> ClockView { serde_json::from_value(t[asked].game["clock"].clone()).unwrap() };
    assert_eq!(
        clock(&t),
        ClockView {
            seat: Some(seat),
            free_ms: 10_000,
            reserve_ms: vec![60_000; 2],
            sideboard_ms: None,
        }
    );
    t.wait(15_000);
    (t[asked].seen, t[asked].log) = (0, vec![]);
    t.ask(asked, Request::Look { seen: 0, game: None }).unwrap();
    let (before, revision) = (clock(&t), t[asked].revision());
    assert_eq!((before.free_ms, before.reserve_ms[seat]), (0, 55_000));
    // Nobody answers for somebody who still has time.
    t.wait(54_000);
    assert_eq!(t[asked].revision(), revision);
    t.wait(2_000);
    assert!(t[asked].revision() > revision, "out of time");
    assert_eq!(player(&t, seat).1, None);
    // Without an answer three times in a row, a bot takes over.
    for _ in 0..200 {
        if t.phase() == Phase::Over || player(&t, seat).1.is_some() {
            return;
        }
        let other = 3 - asked;
        if t[other].count() > 0 {
            let (revision, option) = (t[other].revision(), 0);
            t.ask(
                other,
                Request::Choose {
                    revision,
                    option,
                    game: None,
                },
            )
            .unwrap();
        } else {
            t.wait(5_000);
        }
    }
    panic!("no bot took over");
}

/// Whoever runs out of time does nothing, instead of what a bot would do for them.
#[test]
fn out_of_time_means_to_pass() {
    let clock = Some(Clock {
        free_s: 10,
        reserve_s: 0,
    });
    let mut t = playing(
        21,
        Options {
            clock,
            ..options("open", 2)
        },
    );
    let mut passed = vec![];
    while t.phase() == Phase::Playing && passed.len() < 40 {
        let d = t[1].decision().clone();
        let quiet = match d["kind"].as_str() {
            Some("priority") => "pass",
            Some("declare_attackers" | "declare_blockers") => "done",
            _ if d["kind"]["mulligan"].is_object() => "keep",
            _ => {
                assert!(t.click());
                continue;
            }
        };
        let options = d["options"].as_array().unwrap();
        let option = options.iter().position(|o| o["choice"] == quiet).unwrap();
        passed.push((t[1].revision(), option));
        t.wait(10_000);
        // So that no bot takes over.
        t.ask(1, Request::StandIn { seat: 0, bot: None }).unwrap();
    }
    assert!(passed.len() > 10, "{passed:?}");
    t.ask(1, Request::Concede {}).unwrap();
    t.ask(1, Request::Record {}).unwrap();
    let record = t[1].other.last().unwrap()["record"].clone();
    let record: rules_session::Record = serde_json::from_value(record).unwrap();
    for (revision, option) in passed {
        let done = &record.actions[revision];
        assert!(matches!(done, rules_session::Action::Choose(o) if *o as usize == option));
    }
}

#[test]
fn an_empty_room_waits_and_is_kept() {
    let clock = Clock {
        free_s: 10,
        reserve_s: 60,
    };
    let mut t = playing(
        10,
        Options {
            clock: Some(clock),
            ..options("open", 2)
        },
    );
    for _ in 0..30 {
        t.click();
    }
    let revision = t[1].revision();
    t.gone(1);
    t.gone(2);
    t.wait(4 * MINUTE);
    assert_eq!(t.ended, None);
    t.resume(1, 3).unwrap();
    assert_eq!(t[3].revision(), revision, "no time passes without anybody");
    t.gone(3);
    t.wait(6 * MINUTE);
    assert_eq!(t.ended, Some(false));
    let mut new = t.restart(11);
    let token = t[1].token.clone();
    new.enter(
        1,
        Entry::Resume {
            token,
            seen: 0,
            game: None,
        },
    )
    .unwrap();
    assert_eq!(new[1].revision(), revision);
    assert!(new[1].game["clock"]["reserve_ms"].as_array().unwrap().len() == 2);
}

#[test]
fn hosts_and_guests_who_stay_away() {
    let mut t = Table::new(12, options("open", 3));
    t.join(2, "Bob").unwrap();
    t.gone(1);
    t.wait(MINUTE - 1);
    assert_eq!(t[2].room.as_ref().unwrap().host, 0);
    t.wait(1);
    assert_eq!(t[2].room.as_ref().unwrap().host, 1);
    t.wait(10 * MINUTE);
    assert_eq!(t[2].room.as_ref().unwrap().seats[0], SeatView::Free);
}

#[test]
fn a_slow_client_gets_less_instead_of_a_queue() {
    let mut t = playing(13, options("open", 2));
    t[2].slow = true;
    let before = t[2].updates;
    for _ in 0..50 {
        if t[1].count() > 0 {
            t.click();
        } else if t[2].count() > 0 {
            break;
        }
    }
    // It was asked something that it could not read yet.
    assert!(t[2].updates <= before + 1);
    t[2].slow = false;
    t.room.handle(t.now, Input::Sent { conn: 2 });
    t.pump();
    assert_eq!(t[1].seen, t[2].seen);
    t.play_to_the_end();
}

#[test]
fn talking() {
    let mut t = two(14, options("open", 3));
    t.ask(
        1,
        Request::Say {
            text: "hello\u{202e}\u{0}  there".into(),
        },
    )
    .unwrap();
    assert_eq!(t[2].other.last().unwrap()["text"], "hello there");
    assert_eq!(t[2].other.last().unwrap()["number"], 1);
    assert_eq!(
        t.ask(1, Request::Say { text: " \n ".into() }),
        Err(ErrorCode::BadRequest)
    );
    // Whoever comes later reads what was said.
    t.join(3, "Cleo").unwrap();
    assert_eq!(t[3].other.len(), 1);

    let voice = |level| Request::Voice { level, seat: None };
    t.ask(2, voice(0.5)).unwrap();
    let heard = t[1].other.last().unwrap();
    assert_eq!(
        (heard["type"].as_str(), heard["seat"].as_u64(), heard["level"].as_f64()),
        (Some("voice"), Some(1), Some(0.5))
    );
    assert!(
        t[2].other.iter().all(|m| m["type"] != "voice"),
        "nobody hears themselves"
    );
    t.wait(2_000);
    assert_eq!(t[1].other.last().unwrap()["level"], 0.0, "silent after a while");
    t.ask(2, voice(f32::INFINITY)).unwrap();
    t.ask(2, voice(-3.0)).unwrap();
    t.ask(2, voice(7.0)).unwrap();
    assert_eq!(t[1].other.last().unwrap()["level"], 1.0);

    let signal = |to| Request::Signal {
        to,
        data: serde_json::json!({"sdp": "x"}),
    };
    t.ask(1, signal(2)).unwrap();
    assert_eq!(t[3].other.last().unwrap()["from"], 0);
    assert_eq!(t.ask(1, signal(0)), Err(ErrorCode::NoSeat));
    assert_eq!(t.ask(1, signal(77)), Err(ErrorCode::NoSeat));
    // Nobody can bury the others under messages.
    let line = |t: &mut Table| t.ask(1, Request::Say { text: "again".into() });
    let said = (0..20).filter(|_| line(&mut t).is_ok()).count();
    assert_eq!(said, 6);
    assert_eq!(line(&mut t), Err(ErrorCode::TooFast));
    t.wait(10_000);
    line(&mut t).unwrap();
    let big = |t: &mut Table| {
        let data = serde_json::Value::String("x".repeat(15_000));
        t.ask(1, Request::Signal { to: 2, data })
    };
    let passed = (0..20).filter(|_| big(&mut t).is_ok()).count();
    assert_eq!(passed, 4);
    let long = serde_json::Value::String("x".repeat(20_000));
    assert_eq!(
        t.ask(1, Request::Signal { to: 2, data: long }),
        Err(ErrorCode::BadRequest)
    );
}

#[test]
fn emotes() {
    let mut t = two(16, options("open", 3));
    let show = |t: &mut Table, conn, emote: &str| t.ask(conn, Request::Emote { emote: emote.into() });
    show(&mut t, 2, "good_game").unwrap();
    for conn in [1, 2] {
        let got = t[conn].other.last().unwrap();
        assert_eq!(
            *got,
            serde_json::json!({"type": "emoted", "seat": 1, "emote": "good_game"})
        );
    }
    for wrong in ["", "Nice", "a b", "<b>", &"x".repeat(25)] {
        assert_eq!(show(&mut t, 1, wrong), Err(ErrorCode::BadRequest), "{wrong}");
    }
    // Nobody can be a nuisance with them, and each has their own limit.
    let shown = (0..20).filter(|_| show(&mut t, 1, "nice").is_ok()).count();
    assert_eq!(shown, 3);
    assert_eq!(show(&mut t, 1, "nice"), Err(ErrorCode::TooFast));
    show(&mut t, 2, "oops").unwrap();
    t.wait(4_000);
    show(&mut t, 1, "nice").unwrap();
    assert_eq!(show(&mut t, 1, "nice"), Err(ErrorCode::TooFast));
    // A feeling is for the moment.
    t.join(3, "Cleo").unwrap();
    assert!(t[3].other.is_empty());
}

#[test]
fn definitions_of_cards() {
    let mut t = two(15, options("open", 2));
    t.ask(
        1,
        Request::Cards {
            cards: vec![0, 1, u32::MAX, 1 << 30],
        },
    )
    .unwrap();
    let cards = &t[1].other.last().unwrap()["cards"];
    assert!(cards["0"]["name"].is_string());
    assert!(cards.get("4294967295").is_none());
    assert_eq!(
        t.ask(
            1,
            Request::Cards {
                cards: vec![0; MAX_CARDS + 1]
            }
        ),
        Err(ErrorCode::BadRequest)
    );
}

/// A program that hears everybody in another voice chat, such as a Discord bot.
#[test]
fn a_program_can_tell_who_speaks() {
    let mut t = two(16, options("open", 3));
    let attach = |key: &str| Entry::Attach { key: key.into() };
    assert_eq!(t.ask(2, Request::VoiceKey {}), Err(ErrorCode::NotHost));
    assert_eq!(t.enter(7, attach("")), Err(ErrorCode::Token));
    t.ask(1, Request::VoiceKey {}).unwrap();
    let key = t[1].other.last().unwrap()["key"].as_str().unwrap().to_string();
    assert_eq!(t.enter(7, attach(&key[1..])), Err(ErrorCode::Token));
    t.enter(8, attach(&key)).unwrap();
    assert_eq!(t[8].room.as_ref().unwrap().you, None);

    let voice = |seat, level| Request::Voice { level, seat };
    t.ask(8, voice(Some(1), 0.7)).unwrap();
    for conn in [1, 2] {
        let heard = t[conn].other.last().unwrap();
        assert_eq!(
            (heard["seat"].as_u64(), heard["type"].as_str()),
            (Some(1), Some("voice"))
        );
    }
    assert_eq!(t.ask(8, voice(Some(2), 0.7)), Err(ErrorCode::NoSeat));
    assert_eq!(t.ask(8, voice(None, 0.7)), Err(ErrorCode::BadRequest));
    assert_eq!(t.ask(1, voice(Some(1), 0.7)), Err(ErrorCode::BadRequest));

    // It sees who sits where, and nothing of the game.
    t[8].keep = true;
    t.ask(1, Request::Start {}).unwrap();
    for _ in 0..20 {
        t.click();
    }
    assert_eq!(t[8].room.as_ref().unwrap().phase, Phase::Playing);
    assert_eq!(t[8].updates, 0);
    for request in [
        Request::Look { seen: 0, game: None },
        Request::Concede {},
        Request::Say { text: "x".into() },
        Request::VoiceKey {},
    ] {
        assert_eq!(t.ask(8, request), Err(ErrorCode::BadRequest));
    }
    assert!(!t[8].heard.contains("hand"));

    // A new key turns the old one out.
    t.ask(1, Request::VoiceKey {}).unwrap();
    assert_eq!(t[8].bye, Some(Goodbye::Removed));
    assert_eq!(t.enter(9, attach(&key)), Err(ErrorCode::Token));
    // It does not keep a room open.
    let key = t[1].other.last().unwrap()["key"].as_str().unwrap().to_string();
    t.enter(10, attach(&key)).unwrap();
    t.gone(1);
    t.gone(2);
    t.wait(6 * MINUTE);
    assert_eq!((t.ended, t[10].bye), (Some(false), Some(Goodbye::Closing)));
}

#[test]
fn characters() {
    let mut t = Table::new(17, options("open", 2));
    let figure = |t: &Table, seat: usize| match &t[1].room.as_ref().unwrap().seats[seat] {
        SeatView::Player { figure, .. } | SeatView::Bot { figure, .. } => figure.clone(),
        SeatView::Free => None,
    };
    assert_eq!(figure(&t, 0).as_deref(), Some("otter"));
    t.ask(
        1,
        Request::Figure {
            figure: Some("x".repeat(99)),
        },
    )
    .unwrap();
    assert_eq!(figure(&t, 0), Some("x".repeat(MAX_FIGURE)));
    t.ask(1, Request::Figure { figure: None }).unwrap();
    assert_eq!(figure(&t, 0), None);
    let bot = |figure: Option<&str>| Request::Bot {
        seat: 1,
        bot: "rules".into(),
        list: SMALL.into(),
        name: None,
        figure: figure.map(str::to_string),
        deck: String::new(),
    };
    t.ask(1, bot(Some("fox"))).unwrap();
    t.ask(1, bot(None)).unwrap();
    assert_eq!(figure(&t, 1).as_deref(), Some("fox"), "a new deck keeps the rest");
}

#[test]
fn names_and_decks_of_bots() {
    let mut t = Table::new(17, options("open", 3));
    let seat = |t: &Table, seat: usize| match &t[1].room.as_ref().unwrap().seats[seat] {
        SeatView::Player { name, .. } => (name.clone(), String::new()),
        SeatView::Bot { name, deck, .. } => (name.clone(), deck.as_ref().unwrap().name.clone()),
        SeatView::Free => Default::default(),
    };
    let name = |name: &str| Request::Name { name: name.into() };
    let old = seat(&t, 0).0;
    t.join(2, "Ben").unwrap();
    t.ask(2, name(&old.to_uppercase())).unwrap();
    assert_eq!(
        seat(&t, 1).0,
        format!("{} 2", old.to_uppercase()),
        "somebody has that name already"
    );
    t.ask(2, name("Mia")).unwrap();
    t.ask(2, name("  mia ")).unwrap();
    assert_eq!(seat(&t, 1).0, "mia", "their own name is not taken");
    assert_eq!(t.ask(2, name("  ")), Err(ErrorCode::BadRequest));
    assert_eq!(seat(&t, 1).0, "mia");

    let bot = |deck: &str| Request::Bot {
        seat: 2,
        bot: "rules".into(),
        list: SMALL.into(),
        name: None,
        figure: None,
        deck: deck.into(),
    };
    t.ask(1, bot("Blue: spells and drakes")).unwrap();
    assert_eq!(seat(&t, 2), ("Bot".into(), "Blue: spells and drakes".into()));
    t.ask(1, bot("")).unwrap();
    assert_eq!(seat(&t, 2).1, "", "another deck does not keep the name of the old one");
}
