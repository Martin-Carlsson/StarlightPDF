"""Runs mypy with every check, for each platform.

Usage: mypy.py PYTHON|- ARGUMENT..., from the repository root: under PYTHON or, with
-, in a new virtual environment of ci/setup.py's wheels. The arguments are more of
mypy's and the paths.
"""

import os
import sys
import tempfile
from pathlib import Path

import lib

CODES = (
    "deprecated",
    "exhaustive-match",
    "explicit-override",
    "ignore-without-code",
    "mutable-override",
    "possibly-undefined",
    "redundant-expr",
    "redundant-self",
    "truthy-bool",
    "truthy-iterable",
    "unimported-reveal",
    "unused-awaitable",
    "unused-ignore",
)


def check(python: Path, *args: str) -> None:
    """Run mypy under `python` with `args`."""
    codes = [f"--enable-error-code={code}" for code in CODES]
    # Each platform, as a branch on sys.platform is checked only for its own.
    for platform in ("linux", "darwin", "win32"):
        lib.run(
            "python3 -m mypy --config-file= --strict --warn-unreachable "
            "--strict-equality-for-none --disallow-any-expr --disallow-any-decorated "
            "--disallow-any-explicit --disallow-any-unimported --platform",
            platform,
            *args,
            *codes,
            python=python,
            # What bindings/python/tests/test_protection.py and ci/check/ import.
            env={"MYPYPATH": os.pathsep.join(("tests/corpus-generators", "ci"))},
        )


def main() -> None:
    """Find or make the Python to run mypy under."""
    python, *args = sys.argv[1:]
    if python != "-":
        check(Path(python), *args)
        return
    with tempfile.TemporaryDirectory() as tmp:
        made = lib.venv(Path(tmp, "venv"))
        lib.run(
            "python3 -m pip install -q --no-index -f target/python --require-hashes "
            "--only-binary :all: -r bindings/python/requirements-dev.txt",
            python=made,
        )
        check(made, "--cache-dir", str(Path(tmp, "mypy")), *args)


main()
