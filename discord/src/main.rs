//! A Discord bot that sits in a voice channel, measures how loud each player speaks, and tells
//! the game server, so that the characters at the table move their mouths.

mod discord;

use online_discord::server::address;
use std::process::ExitCode;
use std::sync::Arc;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::prelude::*;

const HELP: &str = "\
online-discord --server ADDRESS [OPTIONS]   a bot that tells a game who speaks in Discord

  --server ADDRESS    the game server, for example 127.0.0.1:7777 or wss://example.org
  --token-file FILE   the bot's token is in this file. Without it, the token comes from the
                      environment variable DISCORD_TOKEN
  --verbose           also print what the voice library complains about

The token is a secret: whoever has it can act as the bot. So it cannot be given on the command
line, where other programs could read it. README.md explains how to get one, and what to do
in Discord.";

#[derive(Debug, Default, PartialEq)]
struct Options {
    server: String,
    token_file: Option<String>,
    verbose: bool,
}

/// Nothing if the help is wanted.
fn read_options(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match &*arg {
            "--server" => options.server = value()?,
            "--token-file" => options.token_file = Some(value()?),
            "--verbose" => options.verbose = true,
            "--help" | "-h" => return Ok(None),
            // It may be the token, so it is not repeated here.
            _ => return Err("there is an option that I do not know".into()),
        }
    }
    match options.server.is_empty() {
        true => Err("--server is missing".into()),
        false => Ok(Some(options)),
    }
}

fn read_token(file: Option<&str>) -> Result<String, String> {
    let (token, place) = match file {
        Some(file) => {
            let text = std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            (text, format!("in {file}"))
        }
        None => {
            let token = std::env::var("DISCORD_TOKEN").map_err(|_| {
                "there is no token: set the environment variable DISCORD_TOKEN, or use --token-file".to_string()
            })?;
            (token, "in DISCORD_TOKEN".into())
        }
    };
    let token = token.trim();
    let fits = token.chars().all(|c| c.is_ascii_graphic()) && serenity::utils::token::validate(token).is_ok();
    match fits {
        true => Ok(token.into()),
        false => Err(format!(
            "what is {place} does not look like the token of a bot, which has three parts with dots between them"
        )),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let options = match read_options(std::env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Err(why) => return fail(&format!("{why}. See --help")),
    };
    let token = match read_token(options.token_file.as_deref()) {
        Ok(token) => token,
        Err(why) => return fail(&why),
    };
    if options.verbose {
        // Only songbird: the warnings of serenity can contain messages, and with them a room's key.
        let voice = Targets::new().with_target("songbird", LevelFilter::WARN);
        let lines = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
        tracing_subscriber::registry().with(lines.with_filter(voice)).init();
    }
    match run(&options.server, &token).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&discord::describe(&error)),
    }
}

fn fail(why: &str) -> ExitCode {
    eprintln!("online-discord: {why}");
    ExitCode::FAILURE
}

async fn run(server: &str, token: &str) -> serenity::Result<()> {
    let voice = discord::voice();
    let bot = discord::Bot::new(&address(server), voice.clone());
    let mut client = serenity::Client::builder(token, discord::INTENTS)
        .event_handler_arc(Arc::new(bot.clone()))
        .voice_manager_arc(voice)
        .await?;
    let (http, shards) = (client.http.clone(), client.shard_manager.clone());
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            bot.leave_all(&http).await;
            shards.shutdown_all().await;
        }
    });
    client.start().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(line: &str) -> Result<Option<Options>, String> {
        read_options(line.split_whitespace().map(String::from))
    }

    #[test]
    fn command_lines() {
        let all = options("--server x:1 --token-file t --verbose").unwrap().unwrap();
        assert_eq!(
            (&*all.server, all.token_file.as_deref(), all.verbose),
            ("x:1", Some("t"), true)
        );
        assert_eq!(options("--help"), Ok(None));
        assert!(options("").is_err());
        assert!(options("--server").is_err());
    }

    #[test]
    fn a_token_is_never_repeated() {
        for line in ["--server x --token s3cret", "--server x s3cret", "--s3cret"] {
            assert!(!options(line).unwrap_err().contains("s3cret"));
        }
        let file = std::env::temp_dir().join(format!("online-discord-{}", std::process::id()));
        let read = |text: &str| {
            std::fs::write(&file, text).unwrap();
            read_token(file.to_str())
        };
        assert_eq!(read("  aaa.bbb.ccc\r\n"), Ok("aaa.bbb.ccc".into()));
        for wrong in ["s3cret", "s3cret.b", "s3cret.b.c d", "s3cret.b.c\nx"] {
            assert!(!read(wrong).unwrap_err().contains("s3cret"));
        }
        std::fs::remove_file(&file).unwrap();
        assert!(read_token(file.to_str()).is_err());
    }
}
