OpenMagic Stack: play with others
=================================

What this is
windows|  online-server.exe   the game server
windows|  web\                the game as a web page; the server hands it out
windows|  online-discord.exe  a bot for Discord, so that one sees who is talking.
linux|  online-server       the game server
linux|  web/                the game as a web page; the server hands it out
linux|  online-discord      a bot for Discord, so that one sees who is talking.
                      DISCORD.txt says how. You can play without it

linux|What it runs on
linux|  Any Linux with a 64-bit Intel or AMD processor and glibc 2.31 or newer, such
linux|  as Ubuntu 20.04, Debian 11, Fedora 32, Arch or SteamOS 3, or newer. Nothing
linux|  has to be installed. Alpine and other systems without glibc don't work.
linux|  Open a terminal in this folder and start the files as they stand here.
linux|
Try it alone
windows|  1. Double-click "Start server.cmd". A black window opens and stays open;
windows|     that is the server. Your browser opens http://localhost:7777.
linux|  1. ./start-server.sh
linux|     The terminal stays busy; that is the server. Your browser opens
linux|     http://localhost:7777.
  2. Click "Play with others", type a name, click "Make a room".
  3. Click "Add a bot", choose a deck, click "I am ready", then "Start the game".
  To see two players, open the same address in a second browser window and
  join with the code of the room.

Try it with somebody in your home network
windows|  1. Double-click "Start server for my home network.cmd" instead.
linux|  1. ./start-server-for-my-home-network.sh
     It shows the address of this computer, such as 192.168.1.20.
  2. The others open http://192.168.1.20:7777 in their browser (your number)
     and join with the code of the room. They install nothing.
windows|  3. Windows may ask once whether the program may be reached from the
windows|     network. Say yes for private networks.
linux|  3. If they cannot reach it, a firewall may hold port 7777 back.

With the 3D table
  The same room is open to the 3D table, Tapped Out Isle:
  https://github.com/Xioshiva/openmagic-stack-3d-table/releases/latest
  This package is there, too. Take both from the same version.
  1. Start the server for your home network, as above.
  2. At the 3D table, click "With friends", "Host a game", and then "Copy the
     invitation". It is one line, such as http://192.168.1.20:7777/#room=KXP7QD.
  3. Send it to your friends. They paste it at the 3D table under "Join a
     friend", or open it in a browser.
  If there is a folder "server" in the folder of your 3D table, it starts the
  server by itself when you click "Host a game". Then you need this package only
  for the Discord bot.

Over the internet
  Not set up here on purpose. docs/RUNNING.md in the repository below says
  how, through a tunnel and without opening your network to everybody. That
windows|  way was tried on Windows, and it works. If an older folder of yours has
windows|  "Start server for the internet.cmd", copy it into this one, together with
windows|  cloudflared and room-key.txt.
linux|  way was tried on Windows, and it works. It is the same on Linux.

Formats and decks
  - The host chooses the format of the room: Commander, Standard, Pioneer,
    Modern, Legacy, Vintage, Pauper, Brawl, Standard Brawl, Oathbreaker, and
    four without lists of banned cards. Each has ready-made decks.
  - For a deck of your own, choose "My own list" in the room and paste it, as
    Moxfield, Archidekt, MTGTop8, Arena and others write it.
  - Two players can play a best of three ("Match" in the room), and change
    their decks between the games. Both need the web page for it: the 3D
    table cannot change decks yet.

What you should know
  - It plays with all 32,620 cards that are or were allowed in Vintage.
windows|  - The programs were built on Linux for Windows. If one does not start, tell
windows|    us what the black window says.
windows|  - Windows may warn about an unknown publisher, because the programs are not
windows|    signed. "More info", then "Run anyway".
  - The server keeps running games in the folder online-data next to it, so
    that a game survives a restart. Delete the folder to forget them.
    Games of an older version of this program may not go on with this one.
  - Card pictures are loaded by the browser from Scryfall. Without internet
    the cards show as text.
  - Without the bot, each player can click "Voice" in a game. The browser then
    measures their own microphone and sends only how loud they are, never
    sound. It is off until they switch it on.
  - token.txt and room-key.txt are secrets. Do not pass this folder on once
    they are in it.

Source and license
  GNU General Public License 3 or later, see LICENSE.txt. The libraries inside
  have their own licences, see LICENCES.txt and the files beside it.
  Server and bot: https://github.com/Xioshiva/openmagic-stack-online
                  commit SERVER_COMMIT
  Page:           https://github.com/Xioshiva/openmagic-stack-web
                  commit PAGE_COMMIT
  Unofficial fan project, not affiliated with Wizards of the Coast.
