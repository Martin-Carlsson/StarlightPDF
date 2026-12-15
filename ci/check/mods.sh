#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# Prettier: the standard formatter; large to write here.
npx --offline -y prettier@3.10.3 --check .claude/mods
sh .claude/mods/version.test.sh
# Against BASE, the commit checked against: CI's base, else origin/main.
sh .claude/mods/version.sh "${BASE:-origin/main}"
