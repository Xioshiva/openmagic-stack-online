//! What the server answers for a player.

mod common;
use common::*;
use online_protocol::*;
use rules_core::Step;
use serde_json::{json, Value};

const FOREST: &str = "Deck\n30 Forest\n30 Sudden Growth";

fn prefs(v: Value) -> Request {
    let mut v = v;
    v["type"] = "prefs".into();
    Numbered::read(&v.to_string()).unwrap().request
}

fn start(seed: u64, list: &str) -> Table {
    let mut t = Table::new(seed, options("open", 2));
    t.join(2, "Bob").unwrap();
    t.deck(1, list);
    t.deck(2, list);
    t.ask(1, Request::Start {}).unwrap();
    while pick(&mut t, 1, |c| c == "keep") || pick(&mut t, 2, |c| c == "keep") {}
    t
}

fn asked(t: &Table) -> u64 {
    if t[1].count() > 0 {
        1
    } else {
        2
    }
}

fn kind(choice: &Value) -> String {
    match choice {
        Value::String(s) => s.clone(),
        Value::Object(o) => o.keys().next().unwrap().clone(),
        _ => String::new(),
    }
}

fn choices(t: &Table, conn: u64) -> Vec<String> {
    let options = t[conn].decision()["options"].as_array();
    options.into_iter().flatten().map(|o| kind(&o["choice"])).collect()
}

/// Takes the first option that fits, and returns whether there was one.
fn pick(t: &mut Table, conn: u64, fits: impl Fn(&str) -> bool) -> bool {
    let Some(option) = choices(t, conn).iter().position(|c| fits(c)) else {
        return false;
    };
    choose(t, conn, option);
    true
}

fn choose(t: &mut Table, conn: u64, option: usize) {
    let revision = t[conn].revision();
    t.ask(
        conn,
        Request::Choose {
            revision,
            option,
            game: None,
        },
    )
    .unwrap();
}

fn step(t: &Table) -> (u64, String) {
    let v = t[1].view();
    (v["turn"].as_u64().unwrap(), v["step"].as_str().unwrap().into())
}

#[test]
fn nothing_is_answered_without_prefs() {
    let mut t = start(1, FOREST);
    let mut steps = std::collections::BTreeSet::new();
    for _ in 0..60 {
        let who = asked(&t);
        steps.insert(step(&t));
        assert!(
            pick(&mut t, who, |c| c == "pass" || c == "done" || c == "object"),
            "{:?}",
            choices(&t, who)
        );
    }
    assert!(steps.iter().any(|(_, s)| s == "upkeep"));
    assert!(steps.iter().any(|(_, s)| s == "end_combat" || s == "begin_combat"));
}

#[test]
fn useful_stops_only() {
    let mut t = start(2, FOREST);
    for conn in [1, 2] {
        t.ask(conn, prefs(json!({"stops": "useful", "auto_pay": true})))
            .unwrap();
    }
    // The question on the table stays.
    assert!(t[1].count() + t[2].count() > 0);
    let who = asked(&t);
    pick(&mut t, who, |c| c == "pass");
    for _ in 0..60 {
        let who = asked(&t);
        let mine = t[who].view()["active"] == t[who].seat;
        let here = step(&t).1;
        if choices(&t, who).contains(&"pass".to_string()) {
            let good: &[&str] = match mine {
                true => &["precombat_main", "declare_blockers", "postcombat_main"],
                false => &["declare_attackers", "declare_blockers", "end"],
            };
            assert!(good.contains(&&*here), "asked in {here}, mine: {mine}");
        }
        if !pick(&mut t, who, |c| c == "play_land") {
            assert!(pick(&mut t, who, |c| c == "pass" || c == "object" || c == "done"));
        }
    }
}

#[test]
fn marked_steps_and_full_control() {
    let mut t = start(3, FOREST);
    for conn in [1, 2] {
        t.ask(conn, prefs(json!({"stops": "useful", "stop_at": {"mine": ["upkeep"]}})))
            .unwrap();
    }
    let mut upkeeps = 0;
    for _ in 0..80 {
        let who = asked(&t);
        if step(&t).1 == "upkeep" && step(&t).0 > 1 {
            assert_eq!(t[who].view()["active"], t[who].seat);
            upkeeps += 1;
        }
        assert!(
            pick(&mut t, who, |c| c == "play_land")
                || pick(&mut t, who, |c| c == "pass" || c == "object" || c == "done")
        );
    }
    assert!(upkeeps > 1);
}

/// With nothing but lands, nothing is left to do after the first one of a turn.
#[test]
fn the_own_turn_waits_for_its_end() {
    for end_turn in [false, true] {
        let mut t = start(5, "Deck\n60 Forest");
        for conn in [1, 2] {
            t.ask(conn, prefs(json!({"stops": "useful", "end_turn": end_turn})))
                .unwrap();
        }
        let mut waited = 0;
        for _ in 0..40 {
            let who = asked(&t);
            if step(&t).1 == "postcombat_main" {
                assert_eq!(t[who].view()["active"], t[who].seat);
                waited += 1;
            }
            assert!(pick(&mut t, who, |c| c == "play_land") || pick(&mut t, who, |c| c == "pass"));
        }
        assert_eq!(waited > 10, end_turn, "{waited}");
        assert!(end_turn || waited == 0, "{waited}");
    }
}

#[test]
fn skipping_to_the_end_of_the_turn() {
    let mut t = start(4, FOREST);
    while step(&t).1 != "precombat_main" || t[asked(&t)].view()["active"] != t[asked(&t)].seat {
        let who = asked(&t);
        assert!(pick(&mut t, who, |c| c == "pass"));
    }
    let (me, turn) = (asked(&t), step(&t).0);
    let other = 3 - me;
    t.ask(other, prefs(json!({"stops": "useful"}))).unwrap();
    t.ask(
        me,
        prefs(json!({"stops": "always", "skip": {"turn": turn, "step": "end"}})),
    )
    .unwrap();
    assert_eq!(asked(&t), me, "the question on the table is not answered");
    pick(&mut t, me, |c| c == "pass");
    while asked(&t) == other {
        pick(&mut t, other, |c| c == "pass");
    }
    assert_eq!(step(&t), (turn, "end".into()));
    // Arrived: from here on, everything is asked again.
    pick(&mut t, me, |c| c == "pass");
    for _ in 0..10 {
        if asked(&t) == me {
            break;
        }
        assert!(pick(&mut t, other, |c| c == "pass" || c == "object"));
    }
    assert_eq!(asked(&t), me);
    assert_eq!(step(&t).1, "upkeep");
}

#[test]
fn mana_is_not_lost_without_a_word() {
    let mut t = start(5, FOREST);
    // Play until somebody has a Forest and an instant in their own upkeep.
    for _ in 0..400 {
        let who = asked(&t);
        let has = choices(&t, who);
        let mine = t[who].view()["active"] == t[who].seat;
        if step(&t).1 == "upkeep" && mine && has.contains(&"tap_for_mana".to_string()) {
            t.ask(who, prefs(json!({"stops": "useful"}))).unwrap();
            pick(&mut t, who, |c| c == "tap_for_mana");
            assert_eq!((asked(&t), &*step(&t).1), (who, "upkeep"), "the mana would be gone");
            pick(&mut t, who, |c| c == "pass");
            assert!(t[who].count() == 0 || step(&t).1 != "upkeep");
            return;
        }
        let _ = Step::Upkeep;
        assert!(
            pick(&mut t, who, |c| c == "play_land")
                || pick(&mut t, who, |c| c == "pass" || c == "object" || c == "done")
        );
    }
    panic!("nobody had a land");
}

/// A room in which both play this list, with every real card.
fn with_real_cards(seed: u64, list: &str) -> Table {
    many_with_real_cards(seed, 2, list)
}

fn many_with_real_cards(seed: u64, people: u64, list: &str) -> Table {
    let mut t = Table::of(real_cards(), seed, options("open", people as usize));
    t.deck(1, list);
    for conn in 2..=people {
        t.join(conn, &format!("Player{conn}")).unwrap();
        t.deck(conn, list);
    }
    t.ask(1, Request::Start {}).unwrap();
    while (1..=people).any(|conn| pick(&mut t, conn, |c| c == "keep")) {}
    t
}

/// Nothing is to be decided then, but the player has to see the cards before the game goes on.
#[test]
fn cards_that_are_shown_wait_for_the_player() {
    let mut t = with_real_cards(6, "30 Island\n30 Peek");
    for conn in [1, 2] {
        t.ask(conn, prefs(json!({"stops": "useful", "auto_pay": true})))
            .unwrap();
    }
    for _ in 0..60 {
        let who = asked(&t);
        if !t[who].decision()["kind"]["look"].is_null() {
            assert_eq!(choices(&t, who), ["done"]);
            assert!(!t[who].view()["looking_at"].as_array().unwrap().is_empty());
            return;
        }
        // The cards of the other one, because everybody knows their own.
        let other = json!({"target": {"player": 1 - t[who].seat}});
        let options = t[who].decision()["options"].as_array().unwrap();
        if let Some(option) = options.iter().position(|o| o["choice"] == other) {
            choose(&mut t, who, option);
        } else {
            assert!(
                pick(&mut t, who, |c| c == "play_land")
                    || pick(&mut t, who, |c| c == "cast")
                    || pick(&mut t, who, |_| true)
            );
        }
    }
    panic!("nobody was shown anything");
}

#[test]
fn what_is_always_said_to_a_trigger() {
    for yes in [true, false] {
        let mut t = with_real_cards(7, "30 Plains\n30 Soul's Attendant");
        let always = json!([{"card": "Soul's Attendant", "yes": yes}]);
        for conn in [1, 2] {
            t.ask(
                conn,
                prefs(json!({"stops": "useful", "auto_pay": true, "triggers": always})),
            )
            .unwrap();
        }
        while step(&t).0 < 5 {
            let who = asked(&t);
            assert!(!choices(&t, who).contains(&"yes".to_string()));
            assert!(
                pick(&mut t, who, |c| c == "play_land")
                    || pick(&mut t, who, |c| c == "cast")
                    || pick(&mut t, who, |c| c == "pass" || c == "done" || c == "object"),
                "{:?}",
                choices(&t, who)
            );
        }
        let life = t[1].view()["players"][0]["life"].as_i64().unwrap();
        assert_eq!(life > 20, yes, "{life}");
    }
}

#[test]
fn not_too_many_answers() {
    let mut t = start(8, FOREST);
    let many = |n: usize| prefs(json!({"triggers": vec![json!({"card": "Soul Warden", "yes": true}); n]}));
    t.ask(1, many(200)).unwrap();
    assert_eq!(t.ask(1, many(201)).unwrap_err(), ErrorCode::BadRequest);
}

#[test]
fn prefs_play_whole_games() {
    for (seed, p) in [
        json!({"stops": "useful", "auto_pay": true}),
        json!({"stops": "possible", "auto_pay": "always"}),
        json!({"full_control": true}),
        json!({"stops": "useful", "auto_pay": true, "order_triggers": true}),
        json!({"stops": "useful", "skip": {"turn": 9, "step": "end", "whatever_happens": true}}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut t = Table::new(seed as u64, options("commander", 3));
        t.join(2, "Bob").unwrap();
        for conn in [1, 2] {
            t.deck(conn, deck(conn as usize));
            t.ask(conn, prefs(p.clone())).unwrap();
        }
        t.bot(2, "rules", deck(3));
        t.ask(1, Request::Start {}).unwrap();
        t.play_to_the_end();
    }
}

const WITHIN: &str = "36 Plains\n24 Shahrazad";

fn whose(t: &Table, people: u64) -> u64 {
    let asked = |conn: &u64| t[*conn].count() > 0;
    (1..=people).find(asked).expect("somebody has to decide")
}

/// Plays until a game within the game has begun.
fn into_the_inner_game(t: &mut Table, people: u64) {
    for _ in 0..200 {
        if !t[1].view()["within"].is_null() {
            while (1..=people).any(|conn| pick(t, conn, |c| c == "keep")) {}
            return;
        }
        let who = whose(t, people);
        assert!(
            pick(t, who, |c| c == "play_land") || pick(t, who, |c| c == "cast") || pick(t, who, |_| true),
            "{:?}",
            choices(t, who)
        );
    }
    panic!("there was no game within the game");
}

/// It has turns and steps of its own, and these say who is asked.
#[test]
fn a_game_within_the_game_has_its_own_turns() {
    let mut t = with_real_cards(8, WITHIN);
    for conn in [1, 2] {
        t.ask(conn, prefs(json!({"stops": "useful", "auto_pay": true})))
            .unwrap();
    }
    into_the_inner_game(&mut t, 2);
    let mut asked_in = [0, 0];
    while asked_in.iter().any(|n| *n < 3) {
        let who = whose(&t, 2);
        let (view, options) = (t[who].view().clone(), choices(&t, who));
        assert_eq!(view["within"], 1);
        if options.contains(&"pass".to_string()) {
            assert_eq!(view["active"], t[who].seat, "not in a turn of somebody else");
            assert!(view["step"].as_str().unwrap().contains("main"), "{}", view["step"]);
            asked_in[who as usize - 1] += 1;
        }
        // Not another game within this one.
        assert!(pick(&mut t, who, |c| c == "play_land") || pick(&mut t, who, |c| c != "cast"));
    }
}

/// Conceding only gives up the inner game, but who leaves does not come back for the outer one.
#[test]
fn who_leaves_during_a_game_within_the_game_leaves_both() {
    let mut t = with_real_cards(8, WITHIN);
    into_the_inner_game(&mut t, 2);
    t.ask(2, Request::Concede {}).unwrap();
    assert!(t[1].view()["within"].is_null(), "the outer game goes on");
    assert!(t[1].view()["result"].is_null());
    into_the_inner_game(&mut t, 2);
    t.ask(2, Request::Leave {}).unwrap();
    assert_eq!(t[1].phase(), Phase::Over);

    let mut t = many_with_real_cards(8, 3, WITHIN);
    into_the_inner_game(&mut t, 3);
    t.ask(3, Request::Leave {}).unwrap();
    assert_eq!(t[1].view()["within"], 1, "the two others play on");
    t.ask(2, Request::Concede {}).unwrap();
    let view = t[1].view();
    assert!(view["within"].is_null());
    let lost: Vec<_> = view["players"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["lost"] == true)
        .collect();
    assert_eq!(lost, [false, false, true]);
    assert_eq!(t[1].phase(), Phase::Playing);
}
