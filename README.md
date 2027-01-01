# OpenMagic Stack: play online

A game server for the rules engine [OpenMagic Stack](https://github.com/Xioshiva/openmagic-stack): rooms for two to six
players, with bots in free seats, time limits if you want them, and games that go on after a lost connection or a restart.
You run it yourself. There are no accounts: whoever knows the code of a room can join it.

> Unofficial fan project, not affiliated with Wizards of the Coast. See [NOTICE.md](NOTICE.md).

**Status:** new. The server works; clients are on their way.

```sh
cargo run --release -p online-server
```

## How it is built

| Part | What it does |
|---|---|
| [docs/PROTOCOL.md](docs/PROTOCOL.md) | The messages: JSON over a WebSocket. Everything a client needs |
| `crates/protocol` | These messages in Rust |
| `crates/room` | One room: seats, decks, bots, clocks, what the server answers for a player, saving. No network, threads or clock, so a test can play through hours in a moment |
| `crates/server` | The program: connections, limits, and every room in a process of its own |

The rules come from the engine, through its [sessions](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/SESSION.md). Nothing here knows a rule
of the game, and the engine knows nothing about this.

## A newer engine

`Cargo.toml` names the commit of the engine, six times. To move on, write the new commit there and run the tests. Games
that were saved before cannot go on then, because a saved game only fits the rules and cards it was played with.

## License

[GPL-3.0-or-later](LICENSE), with the [notice](NOTICE.md) about Wizards' content.
