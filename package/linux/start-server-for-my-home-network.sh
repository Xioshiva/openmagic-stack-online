#!/bin/sh
# The game server, for everybody in the home network.
cd "$(dirname "$0")" || exit 1
echo
echo "  OpenMagic Stack, game server for your home network"
echo "  On this computer: http://localhost:7777"
echo "  For the others: http://THE-ADDRESS-BELOW:7777"
echo
ip -4 -brief address show scope global 2> /dev/null || hostname -I
echo
echo "  Everybody in your network can reach it, if your firewall lets port 7777 through."
echo "  Ctrl+C stops the server."
echo
(sleep 1; xdg-open http://localhost:7777) > /dev/null 2>&1 &
exec ./online-server --listen 0.0.0.0:7777 --web web
