# Playing online from Godot

`online/` is what a program in Godot 4.8 needs to play on the server of this repository: the connection, a game with the
same outside as `TableGame` of the [3D table](https://github.com/Xioshiva/openmagic-stack-3d-table), and the signal that
moves the mouths of its characters. The rest of this folder is a small project to test that without the table. The messages
are described in [PROTOCOL.md](../../docs/PROTOCOL.md).

Copy the folder `online/` as it is, with the `.uid` files. This whole repository as a submodule inside another Godot project
does not work, because Godot does not look into folders with a `project.godot` of their own.

| Script | What it does |
|---|---|
| `online_client.gd` | `OnlineClient`, a node: the connection, the room, the seat, and coming back after the line broke |
| `online_game.gd` | `OnlineGame`, a `TableGame` that the server plays |
| `online_cards.gd` | The server's definitions of its cards, in place of `CardBook` |
| `online_seat.gd` | Keeps the way back to the seat in a file while a game goes on |
| `online_message.gd` | Reads messages. Whole numbers are whole again, and missing fields get a value. A class `MessageReader`, if the program has one as the 3D table does, reads long ones faster |
| `microphone.gd`, `voice_meter.gd` | How loud the player speaks |
| `mouth.gd`, `voices.gd` | What a mouth does with that, and one for every seat |

`OnlineGame` needs `game/` of the table, as new as `game/emotes.gd` there. Everything else stands for itself.

## Use

```gdscript
var client := OnlineClient.new()
add_child(client)
var answer := await client.open("localhost")        # or "cards.example.org", "wss://...", and the key of the server
if answer.type == "error":
	print(answer.message)
await client.create("Ann", {"format": "open", "seats": 2}, "otter")   # or join("KXP7QD", "Ben", "fox")
print(client.room.room)                             # the code for the others, once `room_changed` came
await client.ask({"type": "deck", "list": "24 Forest\n36 Grizzly Bears"})
await client.ask({"type": "ready", "ready": true})
await client.ask({"type": "start"})                 # the host
```

- `ask` sends any request of the protocol and returns the answer: `type` is `done`, `error` (with `code` and `message`) or what
  was asked for. `tell` sends without an answer.
- Signals: `room_changed`, `updated`, `said`, `emoted`, `voiced`, `signalled`, `failed` (an error that answers nothing), `status_changed` and
  `ended` (it does not come back by itself).
- If the connection breaks, `status` is `RETURNING` and the client tries again, with longer and longer waits, up to `tries`
  times. Events are neither lost nor doubled. After `taken_over`, `removed` and `left` it stays away.
- Lines of the chat have a `number`, so none comes twice after a lost connection. Whoever writes too fast gets the error
  `too_fast`, and the line was not said.
- `mute(seat)` leaves out what somebody writes and feels, also when they come back, until this player leaves the room. Nobody
  hears of it.
- `can("emote")`, `can("after")`, `can("payment")` and `can("foresee_fight")` tell whether the server is new enough for that.

### The way back to the seat

The token of a seat is as good as a password: whoever has it plays from there. The client knows it for as long as the program runs
and the seat is the player's. For when the program ends before the game does, `OnlineSeat.follow(client)`, called once, keeps it in
**`user://online_seat.json`** and nowhere else. On Linux and macOS only the user can read this file. It is written when a game
begins or the player comes into a running one, and deleted when that game is over, the seat is given up or taken away, or the
server does not know the token. No message, warning or error of these scripts holds the token.

```gdscript
var kept := OnlineSeat.kept()                       # {} if there is nothing to go back to
if kept:
	await client.come_back(kept)
```

`OnlineSeat.keep(client, game.to_keep())` adds what the server does not know and the game should have again: the times of the
journal, the cards that it saw and no event names, and the answers to triggers. `kept` has it beside the seat.

When `updated` comes for the first time in a game:

```gdscript
await OnlineGame.prepare(client)                    # learns the cards
var game := OnlineGame.new(client, OnlineSeat.kept())
game.settings = settings                            # as for TableGame
await game.run()
```

From here on it is used like a `TableGame`. What the server answers for the player follows from the same settings (`stops`,
`stop_at`, `end_turn`, `auto_pay`, `skip`, full control), from the next question on. The server knows nothing of answers to triggers that ask again
and again (`always`), nor that triggers go on the stack by themselves (`order_triggers`). It asks, and `OnlineGame` answers that
before the player sees the question. What is on the table already stays there when a setting changes. In addition there are `clock()`, `time_limit()`, `note_about(seat)`
("not connected", "a bot plays for them") and `let_bot_play(seat, bot)`. `emote(what)` and the signal `emoted` pass through the server, and after
the game `turn_up()` and `show_hand()` do, too. `problem` also says when the connection is lost.

## Voice

```gdscript
var microphone := Microphone.new()
microphone.client = client
add_child(microphone)
var voices := Voices.new()
voices.people = characters                          # by seat. Each has a property `spoken`
voices.follow(client, microphone)
add_child(voices)
```

- The microphone is off until `turn_on()`. If that returns false, `problem` says why. The project needs the setting
  `audio/driver/enable_input`. No audio bus is needed, so nobody can hear the player, here or elsewhere: only a number from 0 to 1
  leaves the program, about eight times a second, and a 0 at the end.
- `spoken` is a `Vector3`: how much of aa, oh and ee the mouth shows, from 0 to 1. For a mouth with one bone,
  `spoken.x + 0.7 * spoken.y + 0.5 * spoken.z` is how far it is open.
- macOS and phones need a permission for the microphone in the export settings.

## What comes from strangers

The client checks what it uses itself: an odd message is left out. What the engine says about the cards in `view` and `events` is
passed on as it is, because only the table knows what it needs of it.

Names, chat, the name of a deck and the messages of a server can hold anything, such as `[img]`. A `Label` shows that as it is. In a
`RichTextLabel` with BBCode, replace `[` by `[lb]` first. `Signs.text` of the table does not do that.

After a crash of the server, a game can be some seconds older than what the player saw. Then `update.went_back` is true, and log and
journal are told anew.

## Tests

```sh
./get_table.sh                                      # once: copies the table's game/ here. Or ./get_table.sh FOLDER
godot --headless --path . --import                  # once
godot --headless --path . --script res://test.gd -- PATH_TO_SERVER [FOLDER WITH COMMANDER DECKS] [NAMES OF TESTS]
```

They take about 20 seconds and use ports from 7800 to 7899. The microphone itself is not tested, only what is done with its sound.

## What the 3D table has to change

The table of openmagic-stack-3d-table has all of this. Its folder `online/` is a copy of the one here: change it here, and copy it.
`test/online.gd` there plays over a server with the whole table, without a picture. This list is for other tables.

**project.godot**: `driver/enable_input=true` under `[audio]`, for the microphone.

**main.gd**, the one place that makes a game:

```gdscript
	if wish.has("online"):
		_faces.definition = online.cards.definition
		game = OnlineGame.new(online, wish.online)      # OnlineSeat.kept()
	else:
		game = TableGame.new(engine, wish.setup, wish.get("times"), wish.get("seen"))
```

| Place | It assumes | Change |
|---|---|---|
| `_ready` | | One `OnlineClient` and one `Microphone` for as long as the program runs. `updated` calls the new `_join_game`, which begins when the start screen is open and `room.phase` is `playing` |
| `faces_of` | `CardBook` of the own engine knows all card numbers | The server counts its own cards, so `_faces.definition` is `online.cards.definition` in its games, and is set back in the early return of `faces_of` |
| `faces_of`, `play` | the player chose the pack | `welcome.card_set`: with `all` the real cards and their pictures, otherwise the starter set |
| `wish.sitting` | the start screen knows who sits where | The new `_sitting_online`: every seat has the `figure` of its player, the `id` from `look.characters()`. It gives the same result at every table with the same look. `play` gives a character that is there twice other colours, as before. Portraits and colours follow from it |
| `_save_by_itself`, `save_record` | `engine.record()` is this game | The server saves. Otherwise `Saves` would write the last game of the own engine under a wrong name. The new `_keep_seat` keeps the way back, once a turn, with what `to_keep` says |
| `play_again` | `engine.start` with the old setup | Back to the room, where everybody says again that they are ready |
| `leave` | the game ends | `online.close()`. The seat stays, and the start screen has the way back |
| `_put_away` | | The microphone goes off, so it is off at the beginning of every game |
| `play` | | The new `_add_others`: `Voices`, the `OnlineBar`, and the microphone if the player chose in the options that it is on in every game |

**view/start_screen.gd and .tscn**: a button "With others" beside "Saved" (the row was full, so that is shorter now). It opens the new
`view/online_panel.gd` at the side: address, key, code, making a room, the seats, bots, ready, begin and chat. Name, character, deck and
format come from what was chosen at the left. The server checks the deck, so the own engine need not know its cards.

**looks/table_character.gd**: what a character needs is one line, `var spoken := Vector3.ZERO`. The simple characters have no mouth and nod a
little. **looks/skeleton_character.gd**: one line in `_animate_mouth` for bones, one in `_animate_face` for blend shapes:

```gdscript
	open = maxf(open, spoken.x + 0.7 * spoken.y + 0.5 * spoken.z)

	values.merge({"aa": maxf(values.aa, spoken.x), "oh": maxf(values.oh, spoken.y), "ee": maxf(values.ee, spoken.z)}, true)
```

**view/hud.gd, view/name_plate.gd**: who is speaking has their name shown (`show_speaking`), `note_about` adds "not connected" and the like, and
names keep away from everything in the corner, not only from its two buttons. The new `view/online_bar.gd` stands in that corner: chat,
microphone, the time that is left, and a bot for whoever went away. **view/option_list.gd** has the setting for the microphone, under Audio.

**view/journal_page.gd**: reads again from the beginning if the journal became shorter, after a crash of the server. The journal escapes
names already, and it is the only place with BBCode.

Nothing to change in `game/`: `OnlineGame` answers the journal's questions for cards as the engine would. Table and server both have room
for two to six. **export_presets.cfg** has only Windows and Linux, which need no permission for a microphone.
