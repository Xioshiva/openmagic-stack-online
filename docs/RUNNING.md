# Running a server

```
online-server                          only for this computer
online-server --listen 0.0.0.0:7777    for everybody who can reach this computer
```

It prints the address, keeps rooms in the folder `online-data`, and stops with Ctrl+C. Rooms survive that: after a new start, everybody
comes back to their seat. `online-server --help` lists all options.

A program that starts the server, as the 3D table does, adds `--stop-with-stdin` and keeps the other end of the server's standard input. When that
closes, also because the program crashed, the server saves all rooms and stops. The line `Listening on ADDRESS` says that it is ready.

With `--web FOLDER` it also hands out a web page, such as the
[browser interface](https://github.com/Xioshiva/openmagic-stack-web). Then friends need nothing but a browser and the address.

## Playing with friends

**In the same house.** Start it with `--listen 0.0.0.0:7777`. The others connect to the address of your computer in the network, such as
`192.168.1.20:7777`. The firewall has to let the program through; Windows asks at the first start.

**Over the internet, without opening your network.** A private network between your computers, such as WireGuard, Tailscale or ZeroTier, makes it
the same as playing in one house. Only people you let in can reach the server.

**Over the internet, with an open port.** Forward port 7777 in your router to your computer and give your friends the address of your router. Then anybody
can find the server, so let only friends make rooms: put a long word into a file and start with `--key-file FILE`. The connection is not
encrypted: whoever sits in between can read it, also the token that belongs to a seat.

**Over the internet, through a tunnel.** Some services give a program on your computer a public `https://` address for as long as it runs, without
touching your router, for example Cloudflare's `cloudflared tunnel --url http://localhost:7777`. Start the server with `--behind-proxy` then, and
with `--key-file`, because the address is open to everybody who knows it. The service can read everything that passes, and the address is
a new one at every start. Leave `--listen` as it is, so that nobody reaches the server past the tunnel. Players need only the address and the code of a
room; whoever makes one needs the key too. Tried on Windows with cloudflared 2026.12.2: the page opens, somebody joined a room that way, and a room
without the key was refused.

**On a rented computer, with a name and a certificate.** Put a program in front of it that does the encryption. With [Caddy](https://caddyserver.com) this is all of its
configuration:

```
cards.example.org {
    reverse_proxy 127.0.0.1:7777
}
```

Start the server with `--behind-proxy`, and leave `--listen` as it is. Only then does it believe the proxy about where players come from, which the limits per
address need. Other proxies have to pass WebSockets on and add the address they saw as the last entry of `X-Forwarded-For`, as nginx does with
`$proxy_add_x_forwarded_for` and Caddy by itself. Use `--behind-proxy` only if nobody can reach the server past the proxy: whoever can, may call
themselves any address, and the limits per address no longer hold them. This is also the way to go if players want to
use their microphone in the browser page: browsers allow that only on encrypted pages.

## What it needs

- About 45 MB of memory for the server and the same for each room, a little more in long games. `--room-memory` is the most that one room may take.
- Little work for the processor: a bot decides in about a millisecond, and an update for one player is about 5 KB.
- One program file. Rooms run in processes of their own, which the server starts by itself.

## Good to know

- Whoever runs the server can see all cards: they are in its memory and in `online-data`. Play on the server of somebody you trust.
- `online-data` also holds all decks. Rooms that nobody came back to are deleted after 30 days.
- After an update to a newer rules engine, saved games may not load any more.
- What the server does against people who want to harm it or to cheat: [SECURITY.md](SECURITY.md).
