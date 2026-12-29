#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
py=$(python_311)
# Prettier: the standard formatter; large to write here.
npx --offline -y prettier@3.10.3 --check .claude/mods
"${py}" -W error -X dev -bb ci/unit.py -s .claude/mods -p test_version.py
# Against BASE, the commit checked against: CI's base, else origin/main.
"${py}" .claude/mods/version.py "${BASE:-origin/main}"
