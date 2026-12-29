# Runs on: linux
"""Checks the documentation's Python code.

Its declarations, against the stub, and its examples, formatted, linted and type
checked as the tests are, and run.
"""

import tempfile
from pathlib import Path

import lib

RUFF = "target/bin/ruff"
OUT = Path("target/docs/python")

lib.need(RUFF, "docs-python")
stub = "bindings/python/starlightpdf/__init__.pyi"
lib.run("python3 -I ci/docs.py generate python", OUT, stub)
# Each fence as written, then each example as run.
fences = OUT / "fences"
examples = sorted(OUT.glob("*.py"))
lib.run(f"{RUFF} format --no-cache --config ruff.toml --check", fences)
lib.run(f"{RUFF} check --no-cache --config ruff.toml --select I", fences)
lib.run(f"{RUFF} check --no-cache --config ruff.toml", *examples)
with tempfile.TemporaryDirectory() as tmp:
    venv = lib.venv(Path(tmp, "venv"))
    lib.run("python3 -m pip install -q --no-index ./bindings/python", python=venv)
    lib.run(
        "python3 -m pip install -q --no-index -f target/python --require-hashes "
        "--only-binary :all: -r bindings/python/requirements-dev.txt",
        python=venv,
    )
    cache = Path(tmp, "mypy")
    lib.run("python3 ci/mypy.py", venv, "--cache-dir", cache, *examples)
    # Examples read encrypted.pdf's password from the environment, as programs should.
    lib.run(
        "python3 -I ci/docs.py run",
        OUT,
        venv,
        *("-I", "-W", "error", "-X", "dev", "-bb"),
        env={"PDF_PASSWORD": "user"},
    )
