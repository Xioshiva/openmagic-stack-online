//! Questions to the engine that change nothing: what a spell would use, and how a fight would end.

mod common;
use common::*;
use online_protocol::*;
use serde_json::{json, Value};

fn two(seed: u64) -> Table {
    let mut t = Table::new(seed, options("open", 2));
    t.join(2, "Ben").unwrap();
    t.deck(1, SMALL);
    t.deck(2, SMALL);
    t.ask(1, Request::Start {}).unwrap();
    t
}

/// Clicks on until somebody is asked for this, and returns who and for which option.
fn until(t: &mut Table, wanted: impl Fn(&Value, &Value) -> bool) -> (u64, usize) {
    for _ in 0..3000 {
        for conn in [1, 2] {
            let decision = t[conn].decision();
            let options = decision["options"].as_array();
            if let Some(i) = options.and_then(|all| all.iter().position(|o| wanted(decision, o))) {
                return (conn, i);
            }
        }
        assert!(t.click());
    }
    panic!("that never came");
}

/// Asks, and checks that only this player hears something and that nothing happens.
fn answer(t: &mut Table, conn: u64, request: Request) -> Result<Value, ErrorCode> {
    let heard = |t: &Table| [1, 2].map(|c| (t[c].other.len(), t[c].updates));
    let before = heard(t);
    let done = t.ask(conn, request);
    let after = heard(t);
    let mut expected = before;
    expected[conn as usize - 1].0 += done.is_ok() as usize;
    assert_eq!(after, expected);
    done.map(|()| t[conn].other.last().unwrap().clone())
}

#[test]
fn what_a_spell_would_use() {
    let mut t = two(4);
    let (conn, option) = until(&mut t, |_, o| o["choice"]["cast"].is_number());
    let revision = t[conn].revision();
    let of = |revision, option, game| Request::Payment { revision, option, game };
    let said = answer(&mut t, conn, of(revision, Some(option), Some(1))).unwrap();
    assert_eq!(said["type"], "payment");
    assert_eq!(said["revision"], revision);
    assert!(said["id"].is_number());
    let used = said["payment"]["objects"].as_array().unwrap();
    assert!(!used.is_empty());
    let view = t[conn].view();
    let mine = |id: &Value| view["battlefield"].as_array().unwrap().iter().any(|c| c["id"] == *id);
    assert!(used.iter().all(mine));

    // Somebody else has nothing to pay for, and neither has whoever asks about nothing.
    assert_eq!(
        answer(&mut t, 3 - conn, of(revision, Some(option), None)).unwrap()["payment"],
        Value::Null
    );
    assert_eq!(
        answer(&mut t, conn, of(revision, None, None)).unwrap()["payment"],
        Value::Null
    );
    assert_eq!(
        answer(&mut t, conn, of(revision, Some(usize::MAX), None)).unwrap()["payment"],
        Value::Null
    );
    assert_eq!(
        answer(&mut t, conn, of(revision + 1, Some(option), None)),
        Err(ErrorCode::Stale)
    );
    assert_eq!(
        answer(&mut t, conn, of(revision, Some(option), Some(2))),
        Err(ErrorCode::Stale)
    );
}

#[test]
fn how_a_fight_would_end() {
    let mut t = two(5);
    let of = |revision, plan: Value| Request::ForeseeFight {
        revision,
        plan: serde_json::from_value(plan).unwrap(),
        game: None,
    };
    let revision = t[1].revision();
    assert_eq!(
        answer(&mut t, 1, of(revision, json!([]))),
        Err(ErrorCode::Illegal),
        "nobody fights"
    );

    let (conn, option) = until(&mut t, |_, o| o["choice"]["attack"].is_object());
    let attack = t[conn].decision()["options"][option]["choice"]["attack"].clone();
    let plan = json!([{"creature": attack["attacker"], "against": attack["defender"]}]);
    let revision = t[conn].revision();
    let said = answer(&mut t, conn, of(revision, plan.clone())).unwrap();
    assert_eq!(said["type"], "fight_foreseen");
    assert_eq!(said["revision"], revision);
    assert!(said["id"].is_number());
    let hit = &said["players"][0];
    assert_eq!(hit["player"], t[3 - conn].seat);
    assert!(hit["damage"].as_u64().unwrap() > 0);

    let other = 3 - conn;
    assert_eq!(
        answer(&mut t, other, of(revision, plan.clone())),
        Err(ErrorCode::NotYourDecision)
    );
    assert_eq!(
        answer(&mut t, conn, of(revision + 1, plan.clone())),
        Err(ErrorCode::Stale)
    );
    let twice = json!([plan[0], plan[0]]);
    assert_eq!(answer(&mut t, conn, of(revision, twice)), Err(ErrorCode::Illegal));
    let many = Value::Array(vec![plan[0].clone(); MAX_PLAN + 1]);
    assert_eq!(answer(&mut t, conn, of(revision, many)), Err(ErrorCode::BadRequest));
}

#[test]
fn nobody_asks_after_the_game() {
    let mut t = two(6);
    t.ask(2, Request::Concede {}).unwrap();
    let revision = t[1].revision();
    let (option, game) = (None, None);
    assert_eq!(
        t.ask(1, Request::Payment { revision, option, game }),
        Err(ErrorCode::GameOver)
    );
    let plan = vec![];
    assert_eq!(
        t.ask(1, Request::ForeseeFight { revision, plan, game }),
        Err(ErrorCode::GameOver)
    );
}
