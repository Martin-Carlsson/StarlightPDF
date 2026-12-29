# Runs on: linux
"""Checks the mods: their format, and their versions and the tests of that check."""

import os

import lib

# Prettier: the standard formatter; large to write here.
lib.run("npx --offline -y prettier@3.10.3 --check .claude/mods")
lib.run("python3 -W error -X dev -bb ci/unit.py -s .claude/mods -p test_version.py")
# Against BASE, the commit checked against: CI's base, else origin/main.
base = os.environ.get("BASE") or "origin/main"
lib.run("python3 .claude/mods/version.py", base)
