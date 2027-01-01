# Voice

The server does not carry sound. It tells everybody **who speaks and how loud**, so that a character on the 3D table can move its mouth
and a page can light up a name. Where that number comes from is up to the client, and there are three ways to get it. They
work side by side.

| Way | What the players hear each other with | What it needs |
|---|---|---|
| Every client measures its own microphone | Anything: a Discord call, a phone, the same room | Each player switches it on |
| A program that hears everybody, such as a Discord bot in the voice channel | That voice chat | The host runs the program |
| Clients that talk to each other directly with WebRTC | The game itself | Not built yet. `signal` is there for it |

## Telling how loud you are

While a player speaks, send this about eight times a second:

```json
{"type": "voice", "level": 0.6}
```

- `level` is from 0 to 1. 0 is silence. The server rounds it to two digits and sends it on to the others.
- Send 0 once when the player stops. If nothing comes for a second, the server takes it as silence.
- Measure the loudness of short pieces, for example 50 milliseconds: the root of the mean of the squares. Speech into a usual microphone has about
  -45 to -15 decibels; make 0 to 1 out of that, with a threshold below which it counts as silence, and hold the last value for a fifth of a second, so that
  the mouth does not close between words.
- Ask the player first, leave it off until they say yes, and show that it is on. Only the number leaves the computer.
- Browsers give a page the microphone only on `https://`, on `localhost`, or if it was opened from a file.

What comes to the others:

```json
{"type": "voice", "seat": 2, "level": 0.6}
```

A few numbers a second make a mouth jump. Go towards the newest one a little in every frame, fast when it opens and slower when it
closes, and change the shape of the mouth a little now and then.

## A program that hears everybody

With such a program nobody has to switch anything on. It has no seat and sees no game. Only the host can let it in:

1. The host's client sends `{"type": "voice_key"}` and gets `{"type": "voice_key", "key": "..."}`. Show it to the host, together with the room's code.
2. The program connects and sends `hello`, and then `{"type": "attach", "room": "KXP7QD", "key": "..."}`.
3. It gets `room` messages, so it knows who sits where, and sends `{"type": "voice", "seat": 2, "level": 0.6}` for anybody. Nothing else is allowed.

The level also goes to the player themselves then, because their own client does not know it. A new key turns the old program out. Keys are not
saved, so after a restart of the server the host asks for a new one.

## Discord

As of January 2027, from Discord's documentation:

- A **bot** in a voice channel gets to know who speaks, and can hear it to measure how loud. Discord encrypts calls from end to end, so the
  library has to support that (DAVE). The host makes a Discord application of their own for it; its token is a secret and must not be in a repository.
  Discord's rules want that people know that a bot listens, and that it only uses what it needs: this one turns sound into a number
  and keeps nothing.
- The **Social SDK** is not free software and must not be linked into a GPL program such as the 3D table. It also wants its application's
  credentials in the program, which Discord forbids for open source projects.
- The local connection to a running Discord program (RPC) gives voice data only to people whom the owner of the application has listed.
- **Activities** run only inside Discord, so they do not help a program of its own.

The bot is in [discord/](../discord/README.md), with the steps to make the application for it. It has not run against Discord itself yet.

That is why the first two ways in the table above come first: one needs no account at all, and the other one only the host's.
