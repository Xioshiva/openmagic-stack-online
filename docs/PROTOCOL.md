# Protocol

How a program talks to the server. It is JSON over a WebSocket, the same for the browser page, the 3D table,
an AI agent, or something of your own. Messages about the game itself are those of the engine's
[SESSION.md](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/SESSION.md); this file is about everything around them.

Connect to `ws://SERVER:7777/play` (`wss://` behind a proxy with a certificate). Every message is one JSON object with a `type`.

- A field that the server does not know is an error, so that typing mistakes show up. A client should ignore
  fields and messages that it does not know, because later versions add some.
- Any request may have an `id`, a number of your choice. The server then answers it with either `{"type": "done", "id": 7}` or
  `{"type": "error", "id": 7, "code": ..., "message": ...}`. An error without an `id` belongs to a request without one.
- A message to the server has at most 64 KB.

## A game from start to end

```
client                                                     server
{"type": "hello", "protocol": 1, "client": "my table"}
                                                           {"type": "welcome", "protocol": 1, ...}
{"type": "create", "name": "Ann"}
                                                           {"type": "seated", "room": "KXP7QD", "seat": 0, "token": "..."}
                                                           {"type": "room", "phase": "lobby", "seats": [...], ...}
{"type": "deck", "list": "24 Forest\n36 Timber Bear"}
{"type": "ready", "ready": true}
                                                           {"type": "room", ...}        after every change
{"type": "start"}                                          only the host can do this
                                                           {"type": "room", "phase": "playing", ...}
                                                           {"type": "update", "game": 1, "revision": 0, ...}
{"type": "choose", "revision": 0, "option": 0}
                                                           {"type": "update", "game": 1, "revision": 1, ...}
```

Others come in with `{"type": "join", "room": "KXP7QD", "name": "Ben"}`.

## Requests

Before you have a seat:

| Request | Meaning |
|---|---|
| `hello` | The first message. `protocol` is 1. `client` is the name of your program, for the server's log. With `"gzip": true` you get long messages compressed, see below. `key` is the server's key, if it needs one for making rooms |
| `create` | Make a room and sit in its first seat as the host. `name` is yours, `options` see below. `figure` if you like, see `figure` |
| `join` | Take a free seat: `room`, `name`, and `figure` if you like. Only before the game starts |
| `resume` | Come back to your seat after a lost connection or a restart of the server: `room`, `token`, `seen`, how many events of the game you already have (0 if left out), and `game`, which game that was. If another game is on meanwhile, you get all events of that one. If the seat is still connected elsewhere, that connection ends |
| `attach` | For a program without a seat that tells who speaks: `room`, `key`, see [VOICE.md](VOICE.md) |

In a room, before a game and after one:

| Request | Meaning |
|---|---|
| `deck` | Your deck: `list` is a text as in the engine's [FORMATS.md](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/FORMATS.md), also one that Moxfield, Archidekt, MTGTop8 and others wrote. `done` has `notes` if something was guessed or left out, such as the commander or a maybeboard: show them to the player. The error says what is wrong with the deck. `name` is for the others to read |
| `ready` | `"ready": true` or `false`. You need a deck for it |
| `figure` | Which character stands for you: `figure` is a text of at most 40 letters, such as `"otter"`, or `null`. The server does not look into it; it is for clients that show players as characters, so that everybody sees the same one |
| `name` | Another `name` for you, like the one at `join`: if somebody here has it already, you get a number with it. Only if `welcome.can` has `name` |
| `options` | Host: change `options`. Send only what should change; the rest stays. With another format, clock or `best_of`, everybody has to say again that they are ready |
| `bot` | Host: put a bot into a free seat or change one: `seat`, `bot` (a name from `welcome.bots`), `list`, and if you like `name`, `figure` and `deck`, what its deck is called for everybody to read (if `welcome.can` has `bot_deck`) |
| `free` | Host: empty a `seat`, whoever sits there |
| `start` | Host: begin. All players have to be ready and at least two seats taken. Free seats disappear, so look at `you` in the next `room` |

During a game:

| Request | Meaning |
|---|---|
| `choose` | `revision` of the update that you are answering, and `option`, an index of its `decision.options`. `game` may say which game it is for |
| `take_back` | `revision` |
| `concede` | Give up this game. In a game within the game (`view.within`, Shahrazad) you only give up that one |
| `concede_match` | Give up the whole match, also between two games. In a single game the same as `concede`, but with the outer game as well |
| `sideboard` | Between two games of a match: with which deck you play the next one, see [Matches](#matches) |
| `look` | Send me the game again, with the events after the first `seen` (and `game`, as in `resume`) |
| `prefs` | What the server may answer for you, see below |
| `payment` | What would be tapped for this `option`, see [Looking ahead](#looking-ahead) |
| `foresee_fight` | How would this fight end, see [Looking ahead](#looking-ahead) |
| `next_card`, `show_hand` | After a game, see [After a game](#after-a-game) |
| `stand_in` | A bot decides for `seat` from now on: `bot` is its name, or `null` to stop that. Everybody can do it for their own seat. The host can do it for players who are not connected, or who have kept everybody waiting for two minutes, also between two games. Whoever comes back with `resume` decides for themselves again |

At any time in a room:

| Request | Meaning |
|---|---|
| `say` | `text` for everybody, at most 300 characters |
| `emote` | Show everybody a feeling: `emote` is a word of 1 to 24 small letters or `_`, see [Emotes](#emotes) |
| `voice` | How loud you are speaking right now: `level` from 0 to 1, see [VOICE.md](VOICE.md) |
| `voice_key` | Host: give me a new key for `attach`. The old one is worth nothing from then on |
| `signal` | Pass `data` on to the client in seat `to`, for example to set up a voice connection between the two. The server does not look into it |
| `record` | The last game or match, for replays. Only after it, because it holds all hidden cards |
| `cards` | Definitions of `cards`, a list of up to 200 card numbers from views and events |
| `ping` | Nothing, to test the connection. Give it an `id` |
| `leave` | Give up your seat for good. During a game you concede with it, also the outer one in a game within the game, and the match. The connection ends |

## Messages from the server

| Message | Meaning |
|---|---|
| `welcome` | `protocol`, `server` (its version), `formats` (as the engine's `formats()`: with the real cards also Standard, Modern, Brawl and so on, each with its banned cards), `bots`, `cards` (how many it knows), `card_set` (`all` with the real cards, `starter` with only the engine's own), `key_needed` (for making rooms), `can` (what it understands that older servers do not: `emote`, `after` for `next_card` and `show_hand`, `payment`, `foresee_fight`, `name`, `bot_deck`; missing if it can do nothing of that) |
| `seated` | You have a seat: `room`, `seat`, `token`. Keep the token and show it to nobody. With it, `resume` gets you back |
| `room` | The room as it is now, see below. Comes after every change |
| `update` | The game as you see it. Comes after every change, and is the whole state, not a difference |
| `done`, `error` | The answer to a request. `done` has its `id`, and after `deck` and `bot` perhaps `notes`, a list of sentences for the player |
| `said` | `seat`, `name`, `text`, and `number`, which counts the lines of the room. After `seated` the last 30 lines come again, so leave out those whose number you have |
| `emoted` | `seat` shows a feeling: `emote`. Everybody gets it, also whoever sent it, and nobody gets it later |
| `voice` | `seat` speaks this loud now: `level` from 0 to 1. About yourself only if a program with `attach` said it |
| `voice_key` | `key`: the answer to `voice_key` |
| `payment`, `fight_foreseen` | The answers to `payment` and `foresee_fight`, with the `id` of the request |
| `signal` | `from`, `data`: what the client in that seat sent you |
| `cards` | `cards`: definitions by number, as text. Numbers that do not exist are missing |
| `record` | `record`: see SESSION.md |
| `bye` | The server ends the connection: `code` and `message`. `taken_over`: your seat is connected elsewhere. `removed`: the host freed your seat. `left`: you left. `closing`: the server stops, come back later with `resume`. `too_slow`, `too_many`, `broken`. The code is also the reason in the WebSocket's close frame, because some libraries drop the last message when they read that. After `taken_over`, `removed` and `left`, do not come back by yourself |

### room

```json
{
  "type": "room",
  "room": "KXP7QD",
  "phase": "playing",
  "game": 1,
  "host": 0,
  "you": 1,
  "options": {"format": "commander", "seats": 4, "best_of": 1, "pace_ms": 400, "clock": {"free_s": 30, "reserve_s": 600}, "locked": false},
  "seats": [
    {"kind": "player", "name": "Ann", "figure": "otter", "connected": true, "ready": true, "deck": {"name": "Cats", "cards": 100}, "stand_in": null, "left": false},
    {"kind": "player", "name": "Ben", "connected": false, "ready": true, "deck": {"name": "", "cards": 100}, "stand_in": "rules", "left": false},
    {"kind": "bot", "name": "Bot", "bot": "rules", "deck": {"name": "", "cards": 100}},
    {"kind": "free"}
  ]
}
```

- `phase` is `lobby`, `playing` or `over`. After a game you can go on in the same room: once all players are ready again, the host starts the next one, and
  `game` counts up. With a new `game`, `revision` and `seen` begin at 0. A match of several games counts once, and the
  phase is `playing` until it is over.
- `you` is your seat, or `null` for a program that came with `attach`. `figure` is missing if there is none.
- In a game the seat is the player number of the engine.
- `deck` is `null` until there is one. `left` is `true` for somebody who gave up their seat during this game.
- A host who is away for a minute is followed by somebody who is there. Before and after a game, a player who is away for ten
  minutes loses the seat.

### options

| Field | Meaning | If left out |
|---|---|---|
| `format` | Id of a format from `welcome.formats` | `commander` |
| `seats` | 2 to 6, as far as the format allows it | 4 |
| `best_of` | 1 for single games, or 3 for best of three, see [Matches](#matches). A match is for two, so `seats` becomes 2 with it. It goes back to 1 if you ask for more seats without naming `best_of`, and in formats without sideboards, such as Commander | 1 |
| `pace_ms` | How long a bot waits after something visible happened, 0 to 3000 | 400 |
| `clock` | `null` for no time limit. Otherwise a player has `free_s` seconds (5 to 3600) whenever the game comes to them, and after that `reserve_s` (0 to 36000) for the whole game, anew in each game of a match. When both are used up, the server answers that question: it passes, attacks and blocks with nothing more, or keeps the hand. Where the rules want something else, such as a target, a bot decides. Nobody ever loses a game by that alone. After the third time in a row the bot stays, until the player asks for the seat back with `stand_in` | `null` |
| `locked` | Nobody new can join | `false` |

### update

The engine's update with two more fields:

- `game`: which game of this room it is.
- `clock`, if there is a time limit: `{"seat": 1, "free_ms": 12000, "reserve_ms": [600000, 480000]}`. `seat` is who uses time
  right now, or `null`, and `reserve_ms` is for every seat. Count down on your own until the next update. Between two
  games of a match there is also `sideboard_ms`, the time that is left for choosing a deck.

You never have to ask for updates. If you are slow, you get fewer of them: the server sends the next one only when the
last one has left, with all `events` since then. `seen` minus the number of `events` is how many events came before; if that is more than
you have, the server left out the oldest ones.

Two things to be ready for:

- When a game ends, `room` with the phase `over` can come before the last `update`. Go by the update's `game`.
- A server that keeps rooms on its disk writes a running game every 15 seconds. After a crash the game can be that much
  older than what you saw. You notice it after `resume`: `seen` is lower than what you have. Then forget the events
  after it and tell the player.

## Matches

With the option `best_of` 3, two players play until one of them has won two games. The messages are those of the
engine, see "Matches" in its [SESSION.md](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/SESSION.md). In short:

- Every update has `match`: `{"best_of": 3, "game": 2, "wins": [1, 0], "results": [{"won": 0}], "result": null, "next": null}`. **The match is
  over when `match.result` is set, not when `view.result` is.**
- At the beginning of each game somebody is asked who begins: a decision of the kind `first_turn`.
- After each game but the last, `decision` is `null` for both, `view` still shows the end of the game, and `match.next` is there. Its `deck` is
  yours as it is now, `original` the one you came with, and `ready` says who has chosen. Nobody learns what the other one changed.
- Then both send `{"type": "sideboard"}` to keep their deck, or `{"type": "sideboard", "main": [["Forest", 56], ...], "sideboard": [["Timber Bear", 2], ...]}` to
  change it. A deck that is not allowed comes back as `illegal`, with a reason for the player. Until the other one is ready you can send it again.
  Once both are, the next game begins.
- `revision` and `seen` go on counting over the whole match, but `events` are only those of the current game. So when `match.game` changes, begin a new
  log. `seen` minus the number of `events` is then how many events the games before had, and nothing is missing. The same goes for somebody
  who comes back without having seen anything. Who was away while a bot decided for them gets nothing more about a game that ended meanwhile.

The server does this for those who do not:

- Bots keep their decks, and so does everybody for whom a bot decides.
- A player who is not connected keeps the deck after three minutes. If there is a `clock`, the three minutes are for everybody.
- Each game of a match has its own `reserve_s`. A `skip` from `prefs` ends with its game.

## Emotes

Short feelings that go around the table without typing. The server passes on any word, so a client ignores those that it does
not know. These are the ones that our own clients show:

| `emote` | Meaning |
|---|---|
| `hello` | Hello! |
| `nice` | Nice! |
| `thinking` | Thinking |
| `oops` | Oops |
| `wow` | Wow! |
| `thanks` | Thank you |
| `sorry` | Sorry |
| `good_game` | Good game |

Show them next to the player, as a picture or as your own words for them. Let your player mute others: that is up to the client, and nobody has to know about it.

## Looking ahead

Two questions that change nothing. Only you get the answer, with the `id` of your request, and then `done`. Both take the
`revision` that you are looking at, and perhaps `game`. They can come as often as the player points somewhere, so ask only when
what you would ask about changed.

- `{"type": "payment", "id": 8, "revision": 12, "option": 3}` asks what automatic payment would use for this option, or, without
  `option`, for what you are casting right now: `{"type": "payment", "id": 8, "revision": 12, "payment": {"objects": [41, 42], "cost": "{1}{R}",
  "life": 0}}`. `payment` is `null` if there is nothing to pay, or nobody can tell. It is about the question that you are asked,
  so everybody else gets `null`.
- `{"type": "foresee_fight", "id": 9, "revision": 12, "plan": [{"creature": 31, "against": {"player": 1}}]}` asks how the fight ends if
  everybody passes from now on. The `plan` is for whoever is asked for attackers or blockers, and holds up to 1,000 of them. It is left out for the fight
  as it stands. The answer is `{"type": "fight_foreseen", "id": 9, "revision": 12, "gone": [44], "may_go": [], "at_risk": [31], "players": [{"player": 1,
  "damage": 3, "life": 17, "poison": 0, "lost": false}], "unsure": false}`, or the error `illegal`. What you cannot see is guessed, so
  the answer tells nothing about it.

What the fields mean is in the engine's [SESSION.md](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/SESSION.md), under "What
will be tapped" and "How a fight would end".

## After a game

Once `view.result` is set, also between two games of a match, every update has `after`, with an entry for each seat. `{"type": "next_card"}` turns up the next card
that you would have drawn, as often as there are cards. Only you see them, until you send `{"type": "show_hand"}`: from then on everybody
sees your hand and the cards that you turn up. Both change nothing about the game. The details are in the engine's
[SESSION.md](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/SESSION.md), under "After the game".

With `seat` you can ask the same of a bot, and anybody who played can do that. Nobody can do it for another player.
It lasts until the next game begins.

## What the server may answer for you

The rules offer a choice at nearly every step, to every player. If your program answers the boring ones itself, each
of them goes to you and back, and a turn with six players takes many seconds. So tell the server what is boring:

```json
{"type": "prefs", "stops": "useful", "stop_at": {"mine": ["upkeep"], "theirs": ["end"]}, "end_turn": true,
 "full_control": false, "auto_pay": true, "skip": {"turn": 7, "step": "end"}, "triggers": [{"card": "Dawn Herald", "yes": true}]}
```

| Field | Meaning | If left out |
|---|---|---|
| `stops` | When you are asked with priority. `always`. `possible`: whenever you could do something other than tapping for mana. `useful`: then too, but only in your main phases and after blocks, in the others' turns when they attack, after blocks and at their end, and when somebody else's spell or ability is on top of the stack. Both also ask when mana would be lost at the end of the step that you could still use, or that you have just tapped for | `always` |
| `stop_at` | Steps where you are always asked on an empty stack, in your own turns and in those of others | none |
| `end_turn` | My own turn only goes past its second main phase when I say so, even if nothing is left to do. A `skip` goes past it | `false` |
| `full_control` | Ask me everything, except how to pay mana | `false` |
| `auto_pay` | Pay mana costs for me: `true` unless it costs life, `"always"` even then | `false` |
| `skip` | Go on to this `step` of this `turn`, or to the next turn without `step`: pass and attack with nothing until then. You are still asked when somebody does something that you could answer, when mana would be lost, and at a step from `stop_at`. If you pass then, it goes on; if you do something else, it ends. With `"whatever_happens": true` only blocks and other decisions are still asked | `null` |
| `order_triggers` | Put my triggers that wait together on the stack in the order in which they are offered | `false` |
| `triggers` | What I always say to a trigger that asks whether to do or pay something, by the name of its `card`, for at most 200. With `question` only to this question, word for word, for cards with several triggers | none |

The message replaces all earlier ones. It counts **from the next question on**: the server never answers a question that you have already
been asked. So to skip, send `prefs` first and then `choose` with `pass`. Without `prefs`, the server asks you everything.

A question of the kind `look` has only the option `done`, and the server still asks it: an effect shows you the cards in
`view.looking_at`. Show them, and send `done` when the player has seen them.

These are the engine's own `prefs`, so games on one computer can use the same ones, see its
[SESSION.md](https://github.com/Xioshiva/openmagic-stack/blob/main/docs/SESSION.md).

## Compressed messages

With `"gzip": true` in `hello`, messages of more than 1 KB come as binary frames: the same JSON text, compressed with gzip. They
become about eight times smaller. Browsers read them with `DecompressionStream('gzip')`, Godot with
`PackedByteArray.decompress_dynamic`. What you send is always text.

## Errors

| Code | Meaning |
|---|---|
| `bad_request` | Not a valid message, or not possible in this phase |
| `protocol` | The server speaks another version of this protocol |
| `key` | Making rooms needs the server's key |
| `no_room` | There is no such room |
| `no_seat` | The room is full, locked, or its game has started |
| `token` | The token does not fit this room |
| `not_host` | Only the host can do this |
| `deck` | The deck is not allowed. `problems` lists why: `[{"card", "message"}]` |
| `not_ready` | Somebody is not ready or has no deck |
| `too_fast` | You sent too much, or tried too many codes, tokens or keys. The request was not handled |
| `full` | The server has as many rooms or connections as it takes |
| `broken` | The rules engine failed at this. The game stands as before, try something else |
| `not_your_decision`, `stale`, `illegal`, `game_over` | As in SESSION.md. After `stale`, answer the newest update |

## Limits

50 requests a second and up to 150 at once, where `cards`, `record`, `signal`, `next_card` and `show_hand` count as 5, `payment` and `foresee_fight` as 2, and `deck`, `bot` and `sideboard` as 10. Chat is six lines at once and one more every two seconds, and emotes are three at once and one more every four seconds; `signal` passes on 64 KB at once and 4 KB more every second. From one address, 20 new rooms or wrong codes, tokens and keys at once, and 15 more every minute. A client that reads nothing for 30
seconds or never answers a WebSocket ping is disconnected. Its seat stays, and `resume` gets it back. A room
without anybody in it is closed after five minutes. If the server keeps rooms on its disk, `resume` opens it again, for 30 days.
