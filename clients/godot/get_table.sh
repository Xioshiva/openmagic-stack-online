#!/bin/sh
# Copies the scripts of the 3D table that OnlineGame extends into table/, for the tests.
# ./get_table.sh [FOLDER WITH THE TABLE] [COMMIT]    without a folder, from GitHub
set -e
cd "$(dirname "$0")"
from=${1:-}
commit=${2:-origin/main}
if [ -z "$from" ]; then
	from=$(mktemp -d)
	trap 'rm -rf "$from"' EXIT
	git clone --quiet --depth 1 https://github.com/Xioshiva/openmagic-stack-3d-table "$from"
fi
rm -rf table
mkdir table
git -C "$from" archive "$commit" game packs/decks.gd view/signs.gd | tar -x -C table
# These need more of the table than is here.
rm -f table/game/saves.gd*
echo "table/ is from $(git -C "$from" log -1 --format='%h %s' "$commit")"
