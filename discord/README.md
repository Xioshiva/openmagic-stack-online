# A Discord bot for the mouths at the table

You play with friends on an OpenMagic Stack server and talk in a voice channel on Discord. This program sits in that channel as a bot, measures
how loud each player speaks, and tells the game server. Then the characters at the 3D table move their mouths, and nobody has to
switch on a microphone in the game.

It only sends numbers. It does not record, does not understand what you say, and writes nothing to the disk.

> **This has hardly run against Discord itself.** It has signed in there and answered `/listen`, but nobody has told us yet whether it heard the players. It has
> been tried with a real game server and with an imitation of Discord, made from Discord's documentation, and there all of it works. What exactly was
> checked is [at the end](#what-has-been-checked). If something is different in reality, please write an issue.

One person does all of this, usually the host of the game. The others only have to talk.

## 1. Make the bot on Discord's pages

It costs nothing and takes a few minutes. You need a Discord account, and the permission "Manage Server" in the Discord server where you play.

The names of pages and buttons below come from Discord's documentation of December 2026, so a few may look different.

1. Open <https://discord.com/developers/applications>, sign in, and click **New Application**. The name you choose is the bot's name, for
   example "Table ears".
2. On the page **General Information**, write into the description what the bot does. Discord wants people to be able to read that. You can
   copy this:

   > Listens in a voice channel while you play a card game, and tells the game server how loud each player speaks, so that the characters move
   > their mouths. Records nothing and keeps nothing. /listen starts it, /stop ends it, /seat number:0 leaves you out.

3. On the page **Installation**, under **Installation Contexts**, tick **Guild Install** only. Discord saves the page only if one of the two is
   ticked. Under **Install Link**, choose **None**, and save. You will use an address of your own.
4. On the page **Bot**, switch **Public Bot** off, and save. Then nobody but you can add the bot to a Discord server. This works only after
   step 3. Leave **Requires OAuth2 Code Grant** off, or the invitation does nothing.
5. On the same page there are three switches under "Privileged Gateway Intents": Presence, Server Members, Message Content.
   **Leave all three off.** The bot needs none of them.
6. On the same page, under **Token**, click **Reset Token**, and copy the token. Discord shows it only this once.

**The token is a password.** Whoever has it can act as your bot. Never put it into a chat, a picture of your screen, or a public folder. If
somebody has seen it, click **Reset Token** again: the old one is worth nothing from then on.

Put the token into a text file, for example `token.txt`, with nothing else in it.

## 2. Get the program

Whoever hosts with our package already has it, and a file that starts it with your `token.txt`: `Start Discord bot.cmd` on Windows,
`start-discord-bot.sh` on Linux. The package's `DISCORD.txt` is a short version of this page. [package/package.py](../package/package.py) makes the
package.

To build it yourself, you need three things:

| | Windows | Linux (Debian, Ubuntu) |
|---|---|---|
| **Rust** 1.89 or newer | [rustup.rs](https://rustup.rs) | [rustup.rs](https://rustup.rs) |
| **A C compiler** | "Desktop development with C++" in the Visual Studio Build Tools. The setup of Rust offers to install it | `sudo apt install build-essential` |
| **CMake** 3.16 or newer | `winget install Kitware.CMake`, then open a new window | `sudo apt install cmake` |

The last two are only for Opus, the format of sound in Discord. Its source comes along and is compiled with the rest, so there is no Opus to
install. (On Linux, an installed one is used if `pkg-config` finds it. Everywhere, the environment variable `OPUS_LIB_DIR` can name a folder
with an Opus that is already built, in its subfolder `lib`; then CMake is not needed.)

In this folder:

```sh
cargo build --release
```

The first time takes several minutes. The program is then `target/release/online-discord`, on Windows `target\release\online-discord.exe`. It is one
file, and runs without the three things above.

## 3. Start it

```sh
target/release/online-discord --server 127.0.0.1:7777 --token-file token.txt
```

On Windows, write `target\release\online-discord.exe` instead. `--server` is the address of the game server, the same that your players use: `192.168.1.20:7777`, or `wss://cards.example.org` if it is
encrypted. Simplest is to run the bot on the same computer as the server. It needs no open port.

Instead of the file, the token can be in the environment variable `DISCORD_TOKEN`. It cannot be on the command line, because other programs
on the computer could read it there.

The bot says that it has signed in, and prints an address for the invitation. Let it run while you play. Ctrl+C ends it.

## 4. Invite it

Open the address that the program has printed in a browser, choose your Discord server, and confirm. Once is enough. The address looks like this, with the
**Application ID** from the page General Information:

```
https://discord.com/oauth2/authorize?client_id=APPLICATION_ID&scope=bot+applications.commands&permissions=1051648&integration_type=0
```

The number stands for three permissions, and the bot does not need any other:

| Permission | Why |
|---|---|
| View Channels | To see the voice channel |
| Connect | To join it |
| Send Messages | To say in the chat of the voice channel that it listens. If it cannot, it does not listen |

If the voice channel is only for some roles, let the bot's role in, too.

Besides that, Discord asks each bot which news it wants ("intents"). This one asks for `GUILDS`, to know the channels, and
`GUILD_VOICE_STATES`, to know who is in the voice channel. Neither is one of the three switches from step 1, and it cannot read your messages.

## 5. Play

1. Everybody joins the game and the voice channel. **Ask whether the bot is all right for everybody.**
2. The host gets a **voice key** for the bot in the room of the game. In the 3D table that is "Show who talks on Discord", which leaves the room and the key
   where a bot on the same computer finds them; for a bot elsewhere, a second click copies them. (An older table has "Copy the key for Discord" instead.) In the
   browser it is "Key for Discord" and then "Copy", during a game behind "Voice".
3. The host is in the voice channel and types `/listen`: alone after "Show who talks on Discord", and otherwise with all that was copied in `key`. Only the host sees the
   answer. The bot joins the channel and says in its chat that it listens.
4. `/who` shows which seat belongs to whom. The bot compares the names at the table with the nickname, the display name and the user name in
   Discord; capital letters, spaces and signs do not matter. If two would fit, it does not guess.
5. Whoever is missing there types `/seat` with the number of their seat in that list.

| Command | What it does | Who |
|---|---|---|
| `/listen key:` | Joins your voice channel and listens for the room that is in what you paste. With the key alone, give the code of the room as `room:` | Whoever has the key |
| `/listen` | The same without a key, if a program on the bot's computer leaves the text with the room and the key in the file `openmagic-stack/room-for-discord.txt` of your data folder (`%APPDATA%` on Windows, `~/.local/share` on Linux). A line `Server:` with the address can come before it | The owner of the bot |
| `/who` | Shows who belongs to which seat, and whether any sound has come yet | Everybody |
| `/seat number:` | "This seat is mine." With `0`: "I have none, leave me out" | Everybody, for themselves |
| `/stop` | Leaves the voice channel | Whoever started it, and everybody who may move members |

Good to know:

- What you say with `/seat` counts until the bot stops. After the next `/listen`, say it again. It follows your name at the table, also if the seats get new
  numbers when the game starts.
- The bot leaves by itself when the last person leaves the voice channel, when somebody moves it to another channel, when the host asks for a new
  key, and when the room is gone. It says so in the chat.
- If the connection to the game server breaks, it tries again for half an hour. After a restart of the server, the old key is worth
  nothing, so get a new one and use `/listen` again. A server that the 3D table started ends with the table.
- It can listen in one voice channel for each Discord server. For two tables at the same time in one Discord server, make a second bot.

## What the others have to know

The bot hears everybody in the voice channel, so they have to know about it, and agree, **before** you start it. The bot writes a notice into the chat of the
voice channel each time. But whoever joins later may not look there, so tell them.

What it does with voices:

- Discord sends the bot the sound of everybody in the channel. The sound of people without a seat is thrown away as it is, without decoding it.
- For players, it works out how loud the last moment was, and forgets the sound. That happens fifty times a second.
- To the game server it sends the number of the seat and a level from 0 to 1, at most eight times a second. The server passes that on to
  the players at the table, and does not keep it.
- In the memory of the program is only who is in the voice channels, as Discord tells it, and while it listens, who has which seat. When the program ends, that is gone.
- It writes no files, reads no others than the two named here, for its token and the room, and prints neither names of players nor who said something and when.
- Whoever does not want to be measured types `/seat number:0`, or leaves the channel.

For Discord you are the developer of your bot, so [Discord's terms for developers](https://support-dev.discord.com/hc/en-us/articles/8562894815383-Discord-Developer-Terms-of-Service)
and its [policy](https://support-dev.discord.com/hc/en-us/articles/8563934450327-Discord-Developer-Policy) are for you. Among other things they ask for a
text that tells people which data the bot uses and what for; the list above can be that text. They also ask that people can reach you if something is wrong.

## If it does not work

| You see | Try this |
|---|---|
| "Discord does not know this token" | Copy it again: page **Bot**, **Reset Token** |
| "does not look like the token of a bot" | Only the token may be in the file, saved as plain text in UTF-8. The Application ID and the Client Secret are something else |
| No commands when you type `/` | Is the program running? Did you use the address from step 4? Close Discord and open it again |
| "this key fits no voice here" | Get a new key in the game. Only the newest one counts, and none survives a restart of the server |
| "I cannot write into the chat of your voice channel" | Give the bot's role View Channel and Send Messages there |
| "I could not join your voice channel" | Give the bot's role Connect there. Is the channel full? |
| `/who` says "I have not heard any sound yet" although somebody speaks | A firewall may hold back UDP, which Discord uses for sound. Start the program with `--verbose`: then it also prints what the voice library complains about |
| `/who` is right, but no mouth moves | The 3D table has to show voices. Does `/who` say that the connection to the game server is lost? |
| The build stops at `libopus_sys` | CMake or the C compiler is missing, or the window was open before you installed them |

## For developers

This folder is a package of its own, not a part of the server's workspace, so that the server's checks need neither Discord's libraries nor a C compiler. It talks to
the server only through its [protocol](../docs/PROTOCOL.md); see also [VOICE.md](../docs/VOICE.md).

| File | What it does |
|---|---|
| `src/matching.rs` | Which person has which seat |
| `src/sound.rs`, `src/loudness.rs` | From packets to a level, and when to send it |
| `src/listening.rs` | All that is known about one table |
| `src/server.rs`, `src/ears.rs` | The game server: messages, and connecting again |
| `src/discord.rs` | Discord. As thin as possible, because tests cannot reach it |

```sh
cargo test                                            # without a server, three tests are skipped
ONLINE_SERVER=/path/to/online-server cargo test       # all tests, with a real server
cargo clippy --all-targets -- -D warnings
```

Always use `--release` with the real Discord: in a debug build, one of the libraries prints parts of the messages for the encryption.

`sound.rs` decodes the packets itself, although songbird could do it. Songbird 0.6.1 takes the encryption between people (DAVE) off the packets, but still
gives its decoder the dozen bytes that the encryption had added at the end. The sound then has errors, and a quiet voice can look loud. Its
event `RtpPacket` has the right length.

### What has been checked

- The tests run matching, loudness and decoding, and play voices to a real game server over its protocol: two players get the right seats and levels, a new key turns the bot
  out for good, and after a cut connection it comes back.
- The whole bot has run against an imitation of Discord on one computer: signing in, commands, joining, encrypted sound with Discord's end-to-end encryption in version 1,
  somebody joining that encryption later, a change of the voice server, being moved and being thrown out. The imitation is not in this repository.
  It was made by the same people from the same documentation, and its encryption comes from the same library, so it shares their mistakes.
- With Discord itself, somebody made a bot as described above and invited it. It signed in, showed its commands and answered `/listen`.
- **Not checked:** real voices on Discord, and how the limits for the loudness feel with real microphones
  (`QUIET` and `LOUD` in `loudness.rs`).
- For every pull request, GitHub builds it on Linux and on Windows with Visual Studio, and runs the tests there. macOS has not been tried.

### Licences

The bot is GPL-3.0-or-later like the rest. What it is built from fits that: [serenity](https://github.com/serenity-rs/serenity) and
[songbird](https://github.com/serenity-rs/songbird) have the ISC licence, [Opus](https://opus-codec.org) the BSD licence with three clauses, and the others MIT, Apache-2.0, BSD, ISC,
Zlib, 0BSD, Unlicense, BSL-1.0, Unicode-3.0, MPL-2.0 (`symphonia`, `hpke-rs`), or CDLA-Permissive-2.0 (`webpki-roots`, which is a list of certificates).
