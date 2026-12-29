# Runs on: linux
"""Lints, formats and type checks the Python files."""

import re
import sys
from pathlib import Path

import lib

# ruff (MIT): the standard Python linter and formatter; large to write here.
RUFF = "target/bin/ruff"
CONFIG = re.compile(
    r'target-version = "py311"|\[lint\]|select = \["ALL"\]|ignore = \['
    r'|  "[A-Z]+[0-9]+", # .*[^\W_].*|\]|'
)
BARE = re.compile(
    r"#\s*((ruff|flake8):\s*)?[Nn][Oo][Qq][Aa]\s*:?\s*([A-Z]+[0-9]+[\s,]*)*[\W_]*$"
)

lib.need(RUFF, "ruff")
listed = "git ls-files -co --exclude-standard"
files = lib.output(f"{listed} '*.py' '*.pyi'").splitlines()
config = Path("ruff.toml").read_text(encoding="utf-8").splitlines()
if 'select = ["ALL"]' not in config or not all(map(CONFIG.fullmatch, config)):
    sys.exit('ruff.toml: only select = ["ALL"] and ignore entries "CODE", # reason')
bare = [
    f"{file}:{number}:{line}"
    for file in files
    for number, line in enumerate(
        Path(file).read_text(encoding="utf-8").splitlines(), 1
    )
    if BARE.search(line)
]
if bare:
    sys.exit("\n".join([*bare, "give each noqa a reason after its codes"]))
lib.run(f"{RUFF} check --no-cache --config ruff.toml", *files)
lib.run(f"{RUFF} format --no-cache --config ruff.toml --check", *files)
# The Python of the CI scripts and .claude/, which no other area type checks.
claude = lib.output(f"{listed} '.claude/*.py' '.claude/*.pyi'").splitlines()
lib.run("python3 ci/mypy.py -", *sorted(Path("ci").glob("*.py")), "tests/ci", *claude)
# By themselves, as some are named as a script of ci/ is.
lib.run("python3 ci/mypy.py -", *sorted(Path("ci/check").glob("*.py")))
