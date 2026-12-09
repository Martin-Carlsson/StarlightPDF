#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# Prettier: the standard formatter; large to write here.
npx --offline -y prettier@3.10.1 --check .claude/mods
