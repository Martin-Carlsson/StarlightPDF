"""What the CI scripts share. Each works from the root: `os.chdir(lib.ROOT)`."""

from __future__ import annotations

import io
import os
import re
import shlex
import shutil
import subprocess
import sys
import threading
import traceback
from pathlib import Path
from typing import IO, TYPE_CHECKING, TypedDict

if TYPE_CHECKING:
    from collections.abc import Iterable
    from typing import Unpack

if sys.version_info < (3, 11):  # noqa: UP036 an older Python may start a script
    sys.exit("Python 3.11 or newer not found")
# What other programs read is the same bytes on every system.
if isinstance(sys.stdout, io.TextIOWrapper):
    sys.stdout.reconfigure(encoding="utf-8", errors="surrogateescape", newline="\n")

ROOT = Path(__file__).resolve().parent.parent

DOWNLOAD_TRIES = 3
# The default limit of a try.
DOWNLOAD_SECONDS = 30
# Between tries.
DOWNLOAD_PAUSE = 2
# curl's exits for a connection error.
CONNECTION_ERRORS = {5, 6, 7, 16, 18, 28, 35, 52, 55, 56, 92}
# Set once a download has finally failed.
_gave_up = threading.Event()


class Options(TypedDict, total=False):
    """How to start a command."""

    cwd: str | Path
    # Added to this process's environment.
    env: dict[str, str]
    # The text it reads, in place of this process's input.
    stdin: str
    stdout: IO[bytes] | IO[str] | int
    stderr: IO[bytes] | IO[str] | int
    # Seconds until it is killed and subprocess.TimeoutExpired raised.
    timeout: float
    # What a first word `python3` stands for, in place of this process's Python.
    python: Path


def run(command: str, *args: str | Path, **options: Unpack[Options]) -> None:
    """Run `command`, split as sh does, with `args` after it; exit if it fails."""
    _check(_start(command, args, options).returncode, command, args)


def status(command: str, *args: str | Path, **options: Unpack[Options]) -> int:
    """Run a command as `run` does, but return its exit status."""
    return _start(command, args, options).returncode


def output(command: str, *args: str | Path, **options: Unpack[Options]) -> str:
    r"""Run a command as `run` does and return its output, each line ending in \n."""
    done = _start(command, args, {**options, "stdout": subprocess.PIPE})
    _check(done.returncode, command, args)
    return done.stdout.decode("utf-8", "surrogateescape").replace("\r\n", "\n")


def download(
    url: str, command: str, *args: str | Path, **options: Unpack[Options]
) -> subprocess.CompletedProcess[bytes]:
    """Run a curl command on `url` and return how it ended.

    A connection error or the time limit is tried again; the last exits, naming `url`,
    and no thread then starts another try.
    """
    limit = options.get("timeout", DOWNLOAD_SECONDS)
    code, error = 1, ""
    for attempt in range(DOWNLOAD_TRIES):
        if attempt:
            _gave_up.wait(DOWNLOAD_PAUSE)
        if _gave_up.is_set():
            sys.exit(1)
        try:
            done = _start(command, (*args, url), {**options, "timeout": limit})
        except subprocess.TimeoutExpired:
            code, error = 1, f"no end within {limit} s"
            continue
        if done.returncode not in CONNECTION_ERRORS:
            return done
        code, error = done.returncode, f"curl exit {done.returncode}"
        # What curl printed, if `options` captured it.
        sys.stderr.write((done.stderr or b"").decode(errors="replace"))
    _gave_up.set()
    sys.stderr.write(f"{url}: {error}\n")
    sys.exit(code)


def _start(
    command: str, args: tuple[str | Path, ...], options: Options
) -> subprocess.CompletedProcess[bytes]:
    """Run a command: status 127 if it cannot start, 128 + N if signal N ends it."""
    argv = [*shlex.split(command), *map(str, args)]
    env = {**os.environ, **options.get("env", {})}
    if argv[0] == "python3":
        argv[0] = str(options.get("python", sys.executable))
    elif sys.platform == "win32":
        # Windows itself finds no npm.cmd by the name npm.
        argv[0] = shutil.which(argv[0], path=env.get("PATH")) or argv[0]
    text = options.get("stdin")
    sys.stdout.flush()
    sys.stderr.flush()
    try:
        done = subprocess.run(  # noqa: S603 arguments are the scripts'
            argv,
            cwd=options.get("cwd"),
            env=env,
            input=None if text is None else text.encode("utf-8", "surrogateescape"),
            stdout=options.get("stdout"),
            stderr=options.get("stderr"),
            timeout=options.get("timeout"),
            check=False,
        )
    except OSError as error:
        sys.stderr.write(f"{error}\n")
        return subprocess.CompletedProcess(argv, 127, b"", b"")
    if done.returncode < 0:
        done.returncode = 128 - done.returncode
    return done


def _check(code: int, command: str, args: tuple[str | Path, ...]) -> None:
    """Exit with `code` if a command failed, naming the script's line that ran it."""
    if not code:
        return
    frames = reversed(traceback.extract_stack())
    caller = next(frame for frame in frames if frame.filename != __file__)
    path = Path(ROOT, caller.filename).resolve().relative_to(ROOT).as_posix()
    more = " ..." if args else ""
    sys.stderr.write(f"{path}:{caller.lineno}: exit {code}: {command}{more}\n")
    sys.exit(code)


def need(tool: str, area: str) -> None:
    """Exit unless `tool`, a path or a command, is there; ci/setup.py installs it."""
    cargo = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo", "bin")
    if not (shutil.which(tool) or shutil.which(cargo / tool)):
        name = tool.rsplit("/", 1)[-1]
        sys.exit(f"{name} is missing: run python3 ci/setup.py {area}")


def need_node_24() -> None:
    """Exit unless Node.js is 24 or newer."""
    old = "if (parseInt(process.versions.node, 10) < 24) process.exit(1)"
    if status("node -e", old):
        sys.exit("Node.js 24 or newer not found")


def venv(directory: Path) -> Path:
    """Make a virtual environment in `directory` and return its Python."""
    run("python3 -m venv", directory)
    windows = directory / "Scripts" / "python.exe"
    return windows if windows.exists() else directory / "bin" / "python"


def base_tree(directory: Path) -> Path | None:
    """Return a tree of BASE's files, made in `directory`, None if BASE is HEAD."""
    # CI's base, else origin/main.
    base = os.environ.get("BASE") or "origin/main"
    head, commit = output("git rev-parse HEAD", base).split()
    if commit == head:
        return None
    tree = directory / "base"
    tree.mkdir()
    archive = directory / "base.tar"
    run("git archive -o", archive, commit)
    run("tar -xf", archive, "-C", tree)
    return tree


def fuzz_rows() -> list[list[str]]:
    """Return each row of ci/fuzz-areas.txt: area, seeds, then targets and counts."""
    text = (ROOT / "ci" / "fuzz-areas.txt").read_text(encoding="utf-8")
    lines = (line for line in text.splitlines() if not line.startswith("#"))
    return [row for row in map(str.split, lines) if row]


def seeded(seeds: str, paths: Iterable[str]) -> list[str]:
    """Return the `paths` under tests/corpus that `seeds` of ci/fuzz-areas.txt match."""
    globs = seeds.rsplit(":", 1)[0].split(",")
    pattern = "|".join(".*".join(map(re.escape, glob.split("*"))) for glob in globs)
    return [path for path in paths if re.fullmatch(pattern, path)]


def tool_crates() -> list[tuple[str, str, str]]:
    """Return how, name and version of each `NAME@VERSION` crate ci/setup.py installs.

    How is fetch, from a release archive its crate's own lockfile built, or build,
    from ci/tools/NAME/Cargo.lock.
    """
    text = (ROOT / "ci" / "setup.py").read_text(encoding="utf-8")
    found = re.finditer(r'^ *(fetch|build)\(\s*"([^"@]+)@([^"]+)"', text, re.MULTILINE)
    return [(call[1], call[2], call[3]) for call in found]
