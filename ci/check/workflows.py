# Runs on: linux
"""Lints the workflows and their scripts."""

import shutil
from pathlib import Path

import lib

# actionlint (MIT): the standard workflow linter; large to write here. Ruff and
# mypy check the scripts, in place of its pyflakes.
ACTIONLINT = "target/bin/actionlint"
RUFF = "target/bin/ruff"
SCRIPTS = Path("target/workflows")

lib.need(ACTIONLINT, "workflows")
lib.need(RUFF, "workflows")
files = sorted(
    path
    for path in Path(".github/workflows").rglob("*")
    if path.suffix in {".yml", ".yaml"}
)
shutil.rmtree(SCRIPTS, ignore_errors=True)
SCRIPTS.mkdir(parents=True)
# First, as actionlint would run a shell linter it finds on scripts not in Python.
lib.run("python3 ci/workflows.py", SCRIPTS, *files)
lib.run(f"{ACTIONLINT} -pyflakes=", *files)
scripts = sorted(SCRIPTS.iterdir())
lib.run(f"{RUFF} check --no-cache --config ruff.toml", *scripts)
lib.run(f"{RUFF} format --no-cache --config ruff.toml --check", *scripts)
lib.run("python3 ci/mypy.py -", *scripts)
