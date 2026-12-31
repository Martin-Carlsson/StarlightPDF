"""Runs cargo test of starlightpdf-memory, each test in a process of its own.

A measurement counts its whole process. One process a core at once, each one's
output printed whole.

Usage: memory-tests.py ARG..., cargo test's; or, as cargo's runner of a test binary,
memory-tests.py --runner BINARY ARG..., libtest's.
"""

import json
import os
import shlex
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import lib


def runner(binary: str, *args: str) -> None:
    """Run each test of `binary` that `args` select; fail if one fails."""
    command = shlex.quote(binary)
    listed = lib.output(command, *args, "--list", "--format", "terse").splitlines()
    names = [line.removesuffix(": test") for line in listed if line.endswith(": test")]
    with tempfile.TemporaryDirectory() as tmp:
        logs = [Path(tmp, str(number)) for number in range(len(names))]

        def test(name: str, log: Path) -> int:
            with log.open("wb") as file:
                to = subprocess.STDOUT
                return lib.status(
                    command, "--exact", name, stdin="", stdout=file, stderr=to
                )

        with ThreadPoolExecutor(os.cpu_count()) as pool:
            # A list, as any alone would cancel the tests after a failing one.
            failed = any(list(pool.map(test, names, logs)))
        for log in logs:
            text = log.read_bytes().decode("utf-8", "surrogateescape")
            sys.stdout.write(text)
    sys.exit(failed)


def main() -> None:
    """Run cargo test, or one binary for it."""
    if sys.argv[1:2] == ["--runner"]:
        runner(*sys.argv[2:])
    os.chdir(lib.ROOT)
    script = str(lib.ROOT / "ci" / "memory-tests.py")
    command: list[str] = [sys.executable, script, "--runner"]
    # An array of strings in JSON is one in TOML too, whatever the paths hold.
    value = json.dumps(command, ensure_ascii=False)
    # Measure code with cargo's default LTO, which Cargo.toml turns off for tests.
    lto = "--config profile.test.lto=false"
    test = f"cargo test --locked -p starlightpdf-memory {lto} --config"
    lib.run(test, f"target.'cfg(all())'.runner = {value}", *sys.argv[1:])


main()
