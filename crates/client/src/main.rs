use online_client::trial::{self, Trial};
use online_client::{Client, Error};
use online_protocol::Options;

mod play;

const HELP: &str = "\
online-cli play  [OPTIONS]   play in the terminal; without --join, in a new room
online-cli bot   [OPTIONS]   let a bot play on this computer, as if it were a person
online-cli trial [OPTIONS]   try a server out with many whole games

  --server ADDRESS    (127.0.0.1:7777)
  --key KEY           for servers where making a room needs one
  --name NAME         what the others call you
  --join CODE         the room
  --deck NAME|FILE    commander-fliers, commander-life, commander-rot, commander-spells,
                      one of the engine's ready-made decks such as \"Blue: merfolk\",
                      or a text file, also one from Moxfield and the like
  --format FORMAT     of a new room: commander, standard, modern, pauper, brawl, open and
                      others, see docs/FORMATS.md of the engine (commander)
  --seats NUMBER      of a new room (2)
  --bots NUMBER       computer players in a new room, or in each game of a trial (0)
  --brain BOT         for `bot`: rules or random (rules)

For trial:
  --games NUMBER      (1), and --people NUMBER in each of them (2)
  --moves NUMBER      after so many own decisions, a bot goes on for a player (all)
  --losses NUMBER     after so many of 1000 updates, the connection breaks (5)
  --cheats NUMBER     after so many of 1000 updates, somebody tries to cheat (20)
  --seed NUMBER       other games
";

pub struct Words {
    pub server: String,
    pub key: Option<String>,
    pub name: String,
    pub join: Option<String>,
    pub deck: String,
    pub format: String,
    pub seats: usize,
    pub bots: usize,
    pub brain: String,
    trial: Trial,
}

fn words(args: impl Iterator<Item = String>) -> Result<Words, String> {
    let mut w = Words {
        server: "127.0.0.1:7777".into(),
        key: None,
        name: "Player".into(),
        join: None,
        deck: "commander-life".into(),
        format: "commander".into(),
        seats: 2,
        bots: 0,
        brain: "rules".into(),
        trial: Trial {
            url: String::new(),
            key: None,
            games: 1,
            people: 2,
            bots: 0,
            format: String::new(),
            decks: vec![],
            moves: usize::MAX,
            losses: 5,
            cheats: 20,
            seed: 1,
        },
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        let value = args.next().ok_or(format!("{arg} needs a value"))?;
        let number = || value.parse::<usize>().map_err(|_| format!("{arg} needs a number"));
        match arg.as_str() {
            "--server" => w.server = value,
            "--key" => w.key = Some(value),
            "--name" => w.name = value,
            "--join" => w.join = Some(value),
            "--deck" => w.deck = value,
            "--format" => w.format = value,
            "--seats" => w.seats = number()?,
            "--bots" => w.bots = number()?,
            "--brain" => w.brain = value,
            "--games" => w.trial.games = number()?,
            "--people" => w.trial.people = number()?,
            "--moves" => w.trial.moves = number()?,
            "--losses" => w.trial.losses = number()?,
            "--cheats" => w.trial.cheats = number()?,
            "--seed" => w.trial.seed = number()? as u64,
            _ => return Err(format!("unknown option {arg}, see online-cli help")),
        }
    }
    Ok(w)
}

/// A bundled deck by its name, or a file.
pub fn deck(name: &str) -> Result<String, String> {
    if let Some((_, list)) = rules_cards::DECKS.iter().find(|(n, _)| *n == name) {
        return Ok(list.to_string());
    }
    let ready = rules_formats::ready_decks(rules_cards::MAGIC_DECKS);
    if let Some((_, list)) = ready.iter().find(|(n, _)| *n == name) {
        return Ok(list.to_string());
    }
    std::fs::read_to_string(name).map_err(|e| format!("there is no deck and no file {name}: {e}"))
}

/// Connects and takes a seat.
pub fn sit_down(w: &Words) -> Result<Client, Error> {
    let mut c = Client::connect(&w.server, w.key.clone())?;
    match &w.join {
        Some(room) => c.join(room, &w.name)?,
        None => {
            let options = Options {
                format: w.format.clone(),
                seats: w.seats.max(w.bots + 1),
                ..Options::default()
            };
            c.create(&w.name, options)?;
        }
    }
    Ok(c)
}

fn run_trial(w: Words) -> Result<(), String> {
    let commander: Vec<String> = rules_cards::DECKS
        .iter()
        .filter(|(_, list)| list.contains("Commander"))
        .map(|(_, list)| list.to_string())
        .collect();
    let trial = Trial {
        url: w.server,
        key: w.key,
        bots: w.bots,
        format: w.format,
        decks: commander,
        ..w.trial
    };
    let start = std::time::Instant::now();
    let report = trial::run(&trial, &rules_cards::full_db())?;
    println!("{report:#?}\n{:.1?}", start.elapsed());
    Ok(())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let what = args.next().unwrap_or_default();
    let done = match &*what {
        "play" => words(args).and_then(play::person),
        "bot" => words(args).and_then(play::bot),
        "trial" => words(args).and_then(run_trial),
        _ => {
            print!("{HELP}");
            return;
        }
    };
    if let Err(e) = done {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
