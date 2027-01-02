#!/bin/sh
# The game server, only for this computer.
cd "$(dirname "$0")" || exit 1
echo
echo "  OpenMagic Stack, game server"
echo "  The game opens in your browser: http://localhost:7777"
echo "  Only this computer can reach it. Ctrl+C stops the server."
echo
echo "  Do you play with others in your home network? Then stop it, and start"
echo "  ./start-server-for-my-home-network.sh instead."
echo
(sleep 1; xdg-open http://localhost:7777) > /dev/null 2>&1 &
exec ./online-server --web web
