# Security

The server treats every message as if it came from somebody who wants to cheat, or to stop it. This file says what it promises, what it
does not, and where the code for it is.

## Cheating

| Somebody tries to | What keeps them from it | Where |
|---|---|---|
| see cards they may not see | Every update is made by the engine for one seat and only holds what that player may know. Texts and events too | engine's `crates/session` |
| learn what comes next | The seed comes from the operating system. Neither it nor the record leaves the server while a game is on | `crates/room/src/room.rs`, `send_record` |
| play for somebody else | The seat belongs to the connection. No message says "I am player 2" | `handle` |
| make a move that is not allowed | A move is an index into the engine's list of legal ones, and only counts for the newest revision | `must_be_current` |
| take somebody's seat | Each seat has a token of 128 random bits that only its player gets. The server keeps its hash | `resume` |
| bring another deck | Decks are checked when they come and again at the start, and cannot change during a game | `start` |
| see a hand after the game | Everybody decides about their own cards. Only those of bots are for all, and only once the game is over | `look_back` |
| learn something from what a fight or a payment would do | What the player cannot see is guessed anew before the fight is tried. Only whoever has to decide can ask about paying or have a plan | `foresee_fight` in the engine |
| win by leaving or by waiting | Leaving concedes. The clock passes for whoever takes too long. After three times, or when the host says so after two minutes, a bot decides | `go_on`, `set_stand_in` |

## Trouble

| Somebody tries to | What keeps them from it | Where |
|---|---|---|
| send too much | 64 KB for a message, 50 requests a second, big ones count more. Messages are only read as fast as the room takes them | `connection.rs` |
| bury the others under chat or emotes | A few at once, then one every few seconds. An emote is only a word of small letters, and clients can mute a player | `Budget` |
| read nothing | A slow client gets fewer updates, not a longer queue. After 30 seconds without reading it is out | `flush`, `write` |
| open many connections or rooms | Limits for all and for one address, or one IPv6 network | `limits.rs` |
| guess codes, tokens or the key | 20 wrong tries at once from one address, then 15 in a minute | `limits.rs` |
| use up memory or time with a strange game | Every room is a process of its own with a limit for its memory. One that does not answer for 90 seconds is ended, and the last saved state stays | `worker.rs`, `hub.rs` |
| make the engine fail | The game goes back to the moment before, and the others play on | `crates/room/src/game.rs` |
| use a visitor's browser against a server | Web pages from elsewhere may not connect | `http.rs` |
| put code or odd letters into names and chat | Control characters, invisible ones and piles of accents are taken out. Showing them as text and not as HTML is up to the client | `crates/protocol/src/code.rs` |
| read files of the server | `--web` hands out that one folder, nothing that begins with a dot, and no link that leads out of the folder | `http.rs` |
| read saved games as another user of the computer | On Linux and macOS the data folder and all in it belong to the server's user alone. Tokens and keys are only in it as hashes | `store.rs` |

## What it does not do

- **It trusts whoever runs it.** They can read all cards in its memory and in the data folder.
- **It does not encrypt.** Use a proxy or a private network for that, see [RUNNING.md](RUNNING.md).
- **It cannot see players who tell each other their cards**, or who let a program play for them.
- **The dealing is not made for money.** The engine shuffles with a simple random generator that starts from 64 random bits. Somebody with a lot of
  time and knowledge could find them out from the cards that they have seen.
- **Somebody with many addresses** can still fill a public server. Use `--key-file`, or a provider that deals with such attacks.
- **Rooms can be held open for nothing.** Every connection can make a room and sit in it, so one address can hold 20 of the 30 rooms.
  With `--key-file` only people who know the key can.
- **`--behind-proxy` believes the proxy.** If the server can also be reached past the proxy, the limits per address are worth nothing.

If you find a hole, please report it privately with "Report a vulnerability" on the repository's Security page, if it is there, and otherwise open an
issue that says only that you have found something.
