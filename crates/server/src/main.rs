use online_server::{limit_memory, run_room, serve, CardSet, Config, Rooms};

const HELP: &str = "\
online-server [OPTIONS]      run a game server

  --listen ADDRESS:PORT   where to listen; 127.0.0.1:7777, which only this computer can
                          reach. 0.0.0.0:7777 is for everybody who can reach the computer
  --data FOLDER           where rooms are kept, so that games survive a restart (online-data)
  --no-data               keep nothing
  --web FOLDER            hand out this web page, for example the browser interface
  --key-file FILE         only people who know the key in this file can make rooms
  --cards all|starter     the real cards too, or only the engine's own (all)
  --max-rooms NUMBER      (30)
  --max-connections NUMBER  (300), and --per-address NUMBER from one address (20)
  --requests NUMBER         from one connection in a second (50)
  --tries NUMBER            new rooms and wrong codes from one address in a minute (15),
                            after 20 at once
  --room-memory MEGABYTES   what one room may use (1024)
  --behind-proxy          take addresses from X-Forwarded-For. Only behind a proxy!
  --origin URL            only web pages from there may connect; can be given more than once
  --stop-with-stdin       save all rooms and stop when the standard input ends. For programs
                          that start the server: it then also stops if they crash

docs/RUNNING.md explains how to play with friends over the internet.
";

/// What to serve, and whether the end of the standard input stops it.
fn options() -> Result<Option<(Config, bool)>, String> {
    let mut with_stdin = false;
    let mut c = Config {
        data: Some("online-data".into()),
        ..Config::default()
    };
    let mut memory_mb = 1024;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        let number = |v: String| v.parse::<usize>().map_err(|_| format!("{arg} needs a number"));
        match arg.as_str() {
            "--listen" => c.listen = value()?.parse().map_err(|_| "--listen needs an address and a port")?,
            "--data" => c.data = Some(value()?.into()),
            "--no-data" => c.data = None,
            "--web" => c.web = Some(value()?.into()),
            "--key-file" => {
                let file = value()?;
                let key = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
                let key = key.trim();
                if key.len() < 8 {
                    return Err(format!("the key in {file} needs at least 8 letters"));
                }
                c.key = Some(key.into());
            }
            "--cards" => c.cards = CardSet::by_name(&value()?).ok_or("--cards is all or starter")?,
            "--max-rooms" => c.max_rooms = number(value()?)?,
            "--max-connections" => c.max_connections = number(value()?)?,
            "--per-address" => c.per_address = number(value()?)?,
            "--requests" => c.requests = number(value()?)?.clamp(5, 100_000) as u32,
            "--tries" => c.tries = number(value()?)?.clamp(1, 1_000_000) as u32,
            "--room-memory" => memory_mb = number(value()?)? as u64,
            "--behind-proxy" => c.behind_proxy = true,
            "--origin" => c.origins.push(value()?.trim_end_matches('/').into()),
            "--stop-with-stdin" => with_stdin = true,
            "--help" | "-h" => return Ok(None),
            _ => return Err(format!("unknown option {arg}, see --help")),
        }
    }
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    c.rooms = Rooms::Processes { program, memory_mb };
    Ok(Some((c, with_stdin)))
}

/// This program also runs the rooms, see `worker.rs`.
fn room() -> Option<Result<(), String>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [word, cards, memory] = &args[..] else { return None };
    if word != "room" {
        return None;
    }
    let (Some(cards), Ok(memory)) = (CardSet::by_name(cards), memory.parse()) else {
        return Some(Err("the server starts rooms by itself".into()));
    };
    if let Err(e) = limit_memory(memory) {
        online_server::note!("a room runs without a limit for its memory: {e}");
    }
    Some(run_room(cards))
}

fn main() {
    let done = room().unwrap_or_else(|| {
        let Some((config, with_stdin)) = options()? else {
            print!("{HELP}");
            return Ok(());
        };
        let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
        runtime.block_on(run(config, with_stdin))
    });
    if let Err(e) = done {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

async fn run(config: Config, with_stdin: bool) -> Result<(), String> {
    let (open, keyed) = (!config.listen.ip().is_loopback(), config.key.is_some());
    let server = serve(config).await?;
    println!("Listening on {}", server.address);
    if open && !keyed {
        println!("Everybody who can reach this computer can make rooms. --key-file changes that.");
    }
    let heard = tokio::select! {
        heard = wait_for_the_end() => heard,
        () = end_of_stdin(), if with_stdin => false,
    };
    if heard {
        println!("Stopping, and saving all rooms");
    }
    server.stop().await;
    Ok(())
}

/// The thread is not one of the runtime's, which would wait for it at the end.
async fn end_of_stdin() {
    let (ended, end) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        let _ = ended.send(());
    });
    let _ = end.await;
}

/// Returns whether anybody can still read what the server writes.
async fn wait_for_the_end() -> bool {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return true;
        }
    }
    // Somebody closes the window. Windows then waits five seconds. `println!` would panic if that window is gone.
    #[cfg(windows)]
    if let Ok(mut close) = tokio::signal::windows::ctrl_close() {
        return tokio::select! {
            _ = close.recv() => false,
            _ = tokio::signal::ctrl_c() => true,
        };
    }
    let _ = tokio::signal::ctrl_c().await;
    true
}
