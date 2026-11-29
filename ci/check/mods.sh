#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# Prettier: the standard formatter; large to write here.
npx -y prettier@3.10.1 --check .claude/mods
