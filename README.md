# OpenMagic Stack: play online

A game server for the rules engine [OpenMagic Stack](https://github.com/Xioshiva/openmagic-stack): rooms for two to six
players, with bots in free seats, time limits if you want them, and games that go on after a lost connection or a restart.
Two players can also play a best of three, with sideboarding between the games.
You run it yourself. There are no accounts: whoever knows the code of a room can join it.

> Unofficial fan project, not affiliated with Wizards of the Coast. See [NOTICE.md](NOTICE.md).

**Status:** new. Whole games with two to six players work, also with connections that break and players who try to cheat. Nobody
has tried it on a public server yet.

## Try it

```sh
cargo run --release -p online-server                          # the server, for this computer only
cargo run --release -p online-client -- play --bots 3         # play in the terminal
cargo run --release -p online-client -- trial --people 4      # let four players try the server out
```

Ready packages for Windows and Linux, with the page and the Discord bot, are on the
[download page of the 3D table](https://github.com/Xioshiva/openmagic-stack-3d-table/releases/latest).

With the [browser interface](https://github.com/Xioshiva/openmagic-stack-web) next to it, `online-server --web FOLDER` hands out that page, and friends need nothing but
a browser. How to play with friends over the internet: [docs/RUNNING.md](docs/RUNNING.md).

## How it is built

| Part | What it does |
|---|---|
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | The messages: JSON over a WebSocket. Everything a client needs |
| [docs/VOICE.md](docs/VOICE.md) | How everybody gets to know who speaks, so that characters can move their mouths |
| [docs/SECURITY.md](docs/SECURITY.md) | What the server does against cheating and trouble, and what it does not do |
| `crates/protocol` | These messages in Rust |
| `crates/room` | One room: seats, decks, bots, clocks, what the server answers for a player, saving. No network, threads or clock, so a test can play through hours in a moment |
| `crates/server` | The program: connections, limits, and every room in a process of its own |
| `crates/client` | A client in Rust, a program to play in the terminal, and the trial: it plays games with lost connections and cheating attempts, and then compares what every player saw with the record of the game |
| `clients/js` | A client for browsers and Node |
| `clients/godot` | A client for Godot, with the voice signal for the mouths of characters |
| [discord/](discord/README.md) | A Discord bot for the host: it sits in your voice channel and tells the server who speaks. A package of its own |

The rules come from the engine, through its [sessions](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/SESSION.md). Nothing here knows a rule
of the game, and the engine knows nothing about this.

## A newer engine

`Cargo.toml` names the commit of the engine, six times. To move on, write the new commit there and run the tests. Games
that were saved before cannot go on then, because a saved game only fits the rules and cards it was played with.

## License

[GPL-3.0-or-later](LICENSE), with the [notice](NOTICE.md) about Wizards' content.
