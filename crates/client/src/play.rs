//! Playing in the terminal, by hand or by a bot on this computer.

use crate::{deck, sit_down, Words};
use online_client::{Client, Error, Event, GameUpdate};
use online_protocol::{Phase, Prefs, Request, RoomView, SeatView, Stops};
use std::io::BufRead;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

const HELP: &str = "  a number   takes this option; Enter alone takes the first one
  start      begins the game, once everybody is ready (only whoever made the room)
  table      shows what is on the table
  say TEXT   tells everybody
  emote WORD shows a feeling, such as nice, oops or thinking
  bot, back  lets a bot decide for you, and ends that
  keep       between two games of a match: plays on with the same deck
  side DECK  the same with another main deck and sideboard, by name or from a file
  concede, concede match, leave";

/// Comes back after a lost connection. `None` if there is nothing more to do.
fn next(c: &mut Client, wait: Duration) -> Result<Option<Event>, String> {
    match c.next(wait) {
        Err(Error::Lost(why)) => {
            eprintln!("The connection is lost ({why}). Coming back...");
            for pause in [0, 1, 2, 4, 8, 15, 30, 30] {
                std::thread::sleep(Duration::from_secs(pause));
                match c.come_back() {
                    Ok(()) => return Ok(None),
                    Err(Error::Lost(_)) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            Err("the server can not be reached any more".into())
        }
        other => other.map_err(|e| e.to_string()),
    }
}

fn prepare(w: &Words) -> Result<Client, String> {
    let words = |e: Error| e.to_string();
    let mut c = sit_down(w).map_err(words)?;
    let list = deck(&w.deck)?;
    for seat in 1..=w.bots.min(if w.join.is_none() { 5 } else { 0 }) {
        let all: Vec<_> = rules_cards::DECKS
            .iter()
            .filter(|d| d.0.starts_with("commander"))
            .collect();
        let list = match &*w.format {
            "commander" => all[seat % all.len()].1.to_string(),
            _ => list.clone(),
        };
        let bot = "rules".into();
        c.ask(Request::Bot {
            seat,
            bot,
            list,
            name: None,
            figure: None,
            deck: String::new(),
        })
        .map_err(words)?;
    }
    let name = w.deck.clone();
    c.ask(Request::Deck { list, name }).map_err(words)?;
    for note in &c.notes {
        println!("{note}.");
    }
    c.ask(Request::Ready { ready: true }).map_err(words)?;
    let room = &c.seated.as_ref().ok_or("no seat")?.room;
    println!(
        "Room {room}. Others join with: online-cli play --server {} --join {room}",
        w.server
    );
    Ok(c)
}

/// A bot of this computer plays until the game is over.
pub fn bot(w: Words) -> Result<(), String> {
    let mut c = prepare(&w)?;
    let db = rules_cards::full_db();
    let mut seed = [0; 8];
    getrandom::fill(&mut seed).map_err(|e| e.to_string())?;
    let mut brain = rules_bots::by_name(&w.brain, &db, u64::from_le_bytes(seed)).ok_or("--brain is rules or random")?;
    loop {
        let Some(Event::Update(u)) = next(&mut c, Duration::from_secs(3600))? else {
            continue;
        };
        u.events
            .iter()
            .filter_map(|e| e.text.as_ref())
            .for_each(|t| println!("{t}"));
        if u.is_over() {
            return Ok(());
        }
        if u.is_sideboarding() {
            if let Err(Error::Refused(e)) = c.ask(KEEP) {
                eprintln!("{e}");
            }
            continue;
        }
        let Some(d) = u.for_bots() else { continue };
        let mut view = u.view;
        view.decision = Some(d.clone());
        let option = brain.choose(&view, &d);
        let (revision, game) = (u.revision, Some(u.game));
        if let Err(Error::Refused(e)) = c.ask(Request::Choose { revision, option, game }) {
            eprintln!("{e}");
        }
    }
}

/// The same deck again in the next game.
const KEEP: Request = Request::Sideboard {
    main: None,
    sideboard: None,
};

fn sideboard(name: &str) -> Result<Request, String> {
    let deck: rules_formats::Deck = deck(name)?.parse()?;
    Ok(Request::Sideboard {
        main: Some(deck.main),
        sideboard: Some(deck.sideboard),
    })
}

fn keyboard() -> Receiver<String> {
    let (typed, lines) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if typed.send(line).is_err() {
                return;
            }
        }
    });
    lines
}

pub fn person(w: Words) -> Result<(), String> {
    let mut c = prepare(&w)?;
    println!("{HELP}");
    let prefs = Prefs {
        stops: Stops::Useful,
        auto_pay: online_protocol::AutoPay::If(true),
        ..Prefs::default()
    };
    c.ask(Request::Prefs(prefs)).map_err(|e| e.to_string())?;
    let lines = keyboard();
    let mut game: Option<GameUpdate> = None;
    let mut room = String::new();
    loop {
        match next(&mut c, Duration::from_millis(100))? {
            Some(Event::Update(u)) => {
                u.events
                    .iter()
                    .filter_map(|e| e.text.as_ref())
                    .for_each(|t| println!("  {}", named(t, &u)));
                let new = game
                    .as_ref()
                    .is_none_or(|g| (g.game, g.revision) != (u.game, u.revision));
                if let Some(d) = u.decision.as_ref().filter(|_| new) {
                    println!("\n{}", named(&d.question, &u));
                    d.options
                        .iter()
                        .for_each(|o| println!("  {:>3}  {}", o.index, named(&o.text, &u)));
                }
                if let Some(m) = u.of_match.as_ref().filter(|m| new && m.next.is_some()) {
                    println!("\nThe games stand at {:?}, best of {}.", m.wins, m.best_of);
                    if u.is_sideboarding() {
                        println!("`keep` your deck for the next one, or change it with `side DECK`.");
                    }
                }
                game = Some(*u);
            }
            Some(Event::Room(r)) => {
                let now = seats(&r);
                if now != room {
                    println!("{now}");
                    room = now;
                }
            }
            Some(Event::Said { name, text }) => println!("{name}: {text}"),
            Some(Event::Emoted { seat, emote }) => {
                let name = game.as_ref().and_then(|g| g.names.get(seat));
                println!("{} shows: {emote}", name.map_or("Somebody", |n| n));
            }
            Some(Event::Trouble(e)) => println!("{e}"),
            _ => {}
        }
        for line in lines.try_iter().collect::<Vec<_>>() {
            let seat = c.seated.as_ref().map_or(0, |s| s.seat);
            let stand_in = |on: bool| Request::StandIn {
                seat,
                bot: on.then(|| "rules".into()),
            };
            let request = match line.trim() {
                "start" => Request::Start {},
                "concede" => Request::Concede {},
                "concede match" => Request::ConcedeMatch {},
                "keep" => KEEP,
                text if text.starts_with("side ") => match sideboard(text[5..].trim()) {
                    Ok(request) => request,
                    Err(e) => {
                        println!("{e}");
                        continue;
                    }
                },
                "leave" => {
                    let _ = c.ask(Request::Leave {});
                    return Ok(());
                }
                "bot" => stand_in(true),
                "back" => stand_in(false),
                "table" => {
                    game.iter().for_each(table);
                    continue;
                }
                text if text.starts_with("say ") => Request::Say { text: text[4..].into() },
                text if text.starts_with("emote ") => Request::Emote {
                    emote: text[6..].trim().into(),
                },
                number => match (number.parse(), &game) {
                    (Ok(option), Some(g)) => Request::Choose {
                        revision: g.revision,
                        option,
                        game: Some(g.game),
                    },
                    (_, Some(g)) if number.is_empty() => Request::Choose {
                        revision: g.revision,
                        option: 0,
                        game: Some(g.game),
                    },
                    _ => {
                        println!("{HELP}");
                        continue;
                    }
                },
            };
            match c.ask(request) {
                Err(Error::Refused(e)) => println!("{e}"),
                Err(Error::Bye(_, message)) => return Err(message),
                _ => {}
            }
        }
    }
}

/// Names instead of "Player 1".
fn named(text: &str, u: &GameUpdate) -> String {
    let numbered = u.names.iter().enumerate().rev();
    numbered.fold(text.to_string(), |t, (i, name)| {
        t.replace(&format!("Player {}", i + 1), name)
    })
}

fn seats(r: &RoomView) -> String {
    let mut out = match r.phase {
        Phase::Lobby => format!("-- Room {} --", r.room),
        Phase::Playing => "-- The game is on --".into(),
        Phase::Over => "-- The game is over; `start` begins another one --".into(),
    };
    for (i, s) in r.seats.iter().enumerate() {
        let text = match s {
            SeatView::Free => "free".into(),
            SeatView::Bot { name, .. } => format!("{name} (bot)"),
            SeatView::Player {
                name,
                connected,
                ready,
                left,
                ..
            } => {
                let signs = [
                    (i == r.host, "host"),
                    (*ready, "ready"),
                    (!connected, "not connected"),
                    (*left, "has left"),
                ];
                let signs: Vec<&str> = signs.iter().filter(|s| s.0).map(|s| s.1).collect();
                format!("{name} ({})", signs.join(", "))
            }
        };
        out += &format!("\n  {}. {text}", i + 1);
    }
    out
}

fn table(u: &GameUpdate) {
    let v = &u.view;
    println!("Turn {} of {}, {:?}", v.turn, u.names[v.active.0 as usize], v.step);
    for p in &v.players {
        let name = &u.names[p.id.0 as usize];
        println!(
            "{name}: {} life, {} in hand, {} in library",
            p.life, p.hand_size, p.library_size
        );
        let own = v.battlefield.iter().filter(|c| c.now.controller == p.id);
        let cards: Vec<String> = own
            .map(|c| format!("{}{}", c.now.name, if c.tapped { " (tapped)" } else { "" }))
            .collect();
        println!("    {}", cards.join(", "));
        if p.id == u.seat && true {
            let hand: Vec<&str> = v.hand.iter().map(|c| &*c.now.name).collect();
            println!("    in your hand: {}", hand.join(", "));
        }
    }
}
