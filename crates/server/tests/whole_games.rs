//! Whole games over real connections, with lost connections and cheating.

use online_client::trial::{run, Report, Trial};
use online_client::{Client, Error, Event};
use online_protocol::*;
use online_server::{serve, Config, Rooms, Server};
use std::path::PathBuf;
use std::time::Duration;

/// A server on a port of its own, which stops when the test is over.
struct Running {
    runtime: tokio::runtime::Runtime,
    server: Option<Server>,
    address: String,
}

fn start(change: impl FnOnce(&mut Config)) -> Running {
    let mut config = Config {
        listen: ([127, 0, 0, 1], 0).into(),
        requests: 5_000,
        tries: 100_000,
        per_address: 100,
        rooms: Rooms::Processes {
            program: PathBuf::from(env!("CARGO_BIN_EXE_online-server")),
            memory_mb: 1024,
        },
        ..Config::default()
    };
    change(&mut config);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let server = runtime.block_on(serve(config)).unwrap();
    let address = server.address.to_string();
    Running {
        runtime,
        server: Some(server),
        address,
    }
}

impl Running {
    fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            self.runtime.block_on(server.stop());
        }
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

fn decks() -> Vec<String> {
    let all = rules_cards::DECKS.iter();
    all.filter(|(_, list)| list.contains("Commander"))
        .map(|(_, list)| list.to_string())
        .collect()
}

fn trial(s: &Running, people: usize, bots: usize, seed: u64) -> Report {
    let change = |_: &mut Trial| {};
    trial_of(s, people, bots, seed, change)
}

fn trial_of(s: &Running, people: usize, bots: usize, seed: u64, change: impl FnOnce(&mut Trial)) -> Report {
    let mut trial = Trial {
        url: s.address.clone(),
        key: None,
        games: 1,
        people,
        bots,
        format: "commander".into(),
        best_of: 1,
        decks: decks(),
        moves: 120,
        losses: 10,
        cheats: 40,
        seed,
    };
    change(&mut trial);
    let report = run(&trial, &rules_cards::full_db()).unwrap();
    assert!(
        report.losses > 0 && report.cheats > 0 && report.compared > 0,
        "{report:?}"
    );
    report
}

#[test]
fn two_people() {
    trial(&start(|_| {}), 2, 0, 1);
}

#[test]
fn three_people_and_a_bot() {
    trial(&start(|_| {}), 3, 1, 2);
}

#[test]
fn four_people_and_two_bots_in_threads() {
    trial(&start(|c| c.rooms = Rooms::Threads), 4, 2, 3);
}

#[test]
fn six_people() {
    trial(&start(|_| {}), 6, 0, 4);
}

/// With the decks that the engine has for this format, which have sideboards.
fn a_match() -> impl FnOnce(&mut Trial) {
    let db = rules_cards::full_db();
    let formats = rules_formats::formats(rules_cards::MAGIC_FORMATS, rules_cards::MAGIC_POOLS).unwrap();
    let modern = formats.iter().find(|f| f.id == "modern").unwrap();
    let decks = modern.ready_decks(rules_cards::MAGIC_DECKS, &db);
    let decks: Vec<String> = decks.into_iter().map(|(_, list)| list.to_string()).collect();
    move |t| {
        (t.format, t.best_of, t.decks) = ("modern".into(), 3, decks);
        t.moves = usize::MAX;
        // A match can be short, and something has to happen in it.
        t.losses = 40;
    }
}

#[test]
fn a_match_of_two_people() {
    let report = trial_of(&start(|_| {}), 2, 0, 5, a_match());
    assert!(report.games >= 2 && report.changes > 0, "{report:?}");
}

#[test]
fn a_match_against_a_bot() {
    let report = trial_of(&start(|_| {}), 1, 1, 6, a_match());
    assert!(report.games >= 2, "{report:?}");
}

const SMALL: &str = "Deck\n24 Mountain\n16 Cindermaw Berserker\n20 Rushing Raider";

fn ready(c: &mut Client) {
    let (list, name) = (SMALL.to_string(), String::new());
    c.ask(Request::Deck { list, name }).unwrap();
    c.ask(Request::Ready { ready: true }).unwrap();
}

fn small() -> Options {
    Options {
        format: "open".into(),
        seats: 2,
        ..Options::default()
    }
}

fn code(e: Result<(), Error>) -> ErrorCode {
    match e {
        Err(Error::Refused(f)) => f.code,
        other => panic!("{other:?}"),
    }
}

/// Waits for an update with at least this revision.
fn revision(c: &mut Client, least: usize) -> usize {
    loop {
        match c.next(Duration::from_secs(20)).unwrap().expect("something happens") {
            Event::Update(u) if u.revision >= least => return u.revision,
            _ => {}
        }
    }
}

#[test]
fn rooms_survive_a_restart() {
    let folder = std::env::temp_dir().join(format!("online-test-{}", std::process::id()));
    let data = Some(folder.clone());
    let mut first = start(|c| c.data = data.clone());
    let mut ann = Client::connect(&first.address, None).unwrap();
    let room = ann.create("Ann", small()).unwrap();
    let mut ben = Client::connect(&first.address, None).unwrap();
    ben.join(&room, "Ben").unwrap();
    ready(&mut ann);
    ready(&mut ben);
    ann.ask(Request::Start {}).unwrap();
    revision(&mut ann, 0);
    for option in [0, 0, 0] {
        // One of them has to keep the hand, and so on.
        for c in [&mut ann, &mut ben] {
            let _ = c.ask(Request::Look { seen: 0, game: None });
            let revision = revision(c, 0);
            let _ = c.ask(Request::Choose {
                revision,
                option,
                game: None,
            });
        }
    }
    ann.ask(Request::Look { seen: 0, game: None }).unwrap();
    let before = revision(&mut ann, 1);
    first.stop();
    let goodbye = loop {
        match ann.next(Duration::from_secs(5)) {
            Err(e) => break e,
            Ok(e) => assert!(e.is_some()),
        }
    };
    assert!(matches!(goodbye, Error::Bye(Goodbye::Closing, _)), "{goodbye}");
    assert!(ann.come_back().is_err());

    let second = start(|c| c.data = data);
    let seated = ann.seated.clone().unwrap();
    let mut ann = Client::connect(&second.address, None).unwrap();
    assert_eq!(
        code(ann.join(&room, "Stranger")),
        ErrorCode::NoRoom,
        "only its players open it again"
    );
    let resume = |token: &str| Request::Resume {
        room: room.to_lowercase(),
        token: token.into(),
        seen: 0,
        game: None,
    };
    assert_eq!(code(ann.ask(resume("0"))), ErrorCode::Token);
    ann.ask(resume(&seated.token)).unwrap();
    assert!(revision(&mut ann, 0) >= before);
    drop(second);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn keys_and_limits() {
    let s = start(|c| {
        c.key = Some("let me in please".into());
        c.max_rooms = 1;
        c.tries = 1;
        c.requests = 5;
    });
    let connect = |key: Option<&str>| Client::connect(&s.address, key.map(str::to_string));
    let refused = |e: Result<String, Error>| code(e.map(|_| ()));
    assert_eq!(refused(connect(None).unwrap().create("Ann", small())), ErrorCode::Key);
    assert_eq!(code(connect(Some("open sesame")).map(|_| ())), ErrorCode::Key);
    let mut ann = connect(Some("let me in please")).unwrap();
    assert!(ann.welcome.key_needed);
    let room = ann.create("Ann", small()).unwrap();
    assert_eq!(
        refused(connect(Some("let me in please")).unwrap().create("Ben", small())),
        ErrorCode::Full
    );
    // Nobody can try all codes.
    let mut eve = connect(None).unwrap();
    let wrong = (0..30)
        .map(|_| code(eve.join("AAAAAA", "Eve")))
        .filter(|c| *c == ErrorCode::NoRoom)
        .count();
    assert!(wrong < 20, "{wrong}");
    // Nor send without an end.
    for _ in 0..40 {
        ann.tell(Request::Say { text: "spam".into() }).unwrap();
    }
    let _ = ann.ask(Request::Ping {});
    let mut refused = 0;
    while let Ok(Some(event)) = ann.next(Duration::from_millis(100)) {
        refused += usize::from(matches!(event, Event::Trouble(f) if f.code == ErrorCode::TooFast));
    }
    assert!(refused > 5, "{refused}");
    assert_eq!(room.len(), CODE_LENGTH);
}
