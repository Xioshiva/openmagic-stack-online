#!/bin/sh
# The Discord bot, beside a game server on this computer: start-discord-bot.sh [PORT]
cd "$(dirname "$0")" || exit 1
echo
echo "  OpenMagic Stack, Discord bot: whoever speaks on Discord moves their mouth in the game"
echo
if [ ! -f token.txt ]; then
    echo "  There is no file token.txt in this folder, so the bot cannot sign in to Discord."
    echo "  DISCORD.txt says how to make a bot and get its token. Put the token into a text"
    echo "  file with the name token.txt in this folder, nothing else, and start this again."
    echo "  The token is a password. Show it to nobody."
    exit 1
fi
chmod 600 token.txt

# Whether a game server answers on this port.
answers() {
    if command -v curl > /dev/null; then
        curl --silent --max-time 2 --output /dev/null "http://127.0.0.1:$1/health"
    else
        wget --quiet --timeout=2 --tries=1 --output-document=/dev/null "http://127.0.0.1:$1/health"
    fi
}

# The server for the internet is on port 7778, the others on 7777.
port=$1
if [ -z "$port" ]; then
    for one in 7778 7777; do
        if answers $one 2> /dev/null; then
            port=$one
            break
        fi
    done
fi
if [ -n "$port" ]; then
    echo "  It uses the game server on port $port of this computer."
else
    port=7777
    echo "  No game server is running on this computer yet. That is fine if your 3D table starts one"
    echo "  when you click \"Host a game\". Otherwise start the server now."
    echo "  The bot looks for it when you type /listen."
fi
echo "  In Discord, join the voice channel and type /listen. DISCORD.txt says the rest."
echo "  Ctrl+C stops the bot."
echo
exec ./online-discord --server "127.0.0.1:$port" --token-file token.txt
