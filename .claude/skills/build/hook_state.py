"""The build's files, their formats and the hook's messages."""

import os
import re
import sys
from pathlib import Path
from typing import NoReturn

DIR = ".claude/build"
STATE = f"{DIR}/state"
COUNT = f"{DIR}/refusals"
RESULTS = f"{DIR}/results"
CLOCK = f"{DIR}/started"
DONE = f"{DIR}/done"
LOCK = f"{DIR}/lock"
MERGED = f"{DIR}/merged"
REVIEWED = f"{DIR}/reviewed"
RAN = f"{DIR}/ran"
AREAS = f"{DIR}/areas"
BEHIND = f"{DIR}/behind"
COPIES = f"{DIR}/copies"
UNNEEDED = f"{DIR}/unneeded"
CAP = 30
HOOK = "python3 .claude/skills/build/hook.py"
AGAIN = f"{HOOK} check"
MERGE = f"{HOOK} merge"


def say(text: str) -> None:
    """Print TEXT and a line break on stderr, if open."""
    if sys.stderr is not None:
        put(2, f"{text}\n")


def out(text: str) -> None:
    """Print TEXT on stdout."""
    put(1, text)


def put(handle: int, text: str) -> None:
    """Write TEXT to HANDLE, unbuffered, so in order with what subprocesses print."""
    try:
        data = os.fsencode(text)
    except UnicodeEncodeError:
        data = text.encode("utf-8", "replace")
    while data:
        data = data[os.write(handle, data) :]


def stop(message: str, status: int = 1) -> NoReturn:
    """Exit with STATUS, MESSAGE on stderr."""
    say(f"build: {message}")
    sys.exit(status)


def read(path: str) -> str:
    """Return the text of the file PATH; nothing if it can't be read."""
    try:
        return os.fsdecode(Path(path).read_bytes())
    except OSError:
        return ""


def split(text: str) -> list[str]:
    """Return the lines of TEXT."""
    lines = text.split("\n")
    return lines if lines[-1] else lines[:-1]


def lines(path: str) -> list[str]:
    """Return the lines of the file PATH; none if it can't be read."""
    return split(read(path))


def unique(items: list[str]) -> list[str]:
    """Return ITEMS, each once."""
    found: dict[str, None] = dict.fromkeys(items, None)
    return list(found)


def write(path: str, text: str) -> None:
    """Make TEXT the content of the file PATH."""
    Path(path).write_bytes(os.fsencode(text))


def append(path: str, text: str) -> None:
    """Add TEXT to the file PATH."""
    with Path(path).open("ab") as file:
        file.write(os.fsencode(text))


def replace(path: str, text: str) -> None:
    """Make TEXT the content of the file PATH at once."""
    new = f"{path}.{os.getpid()}"
    write(new, text)
    Path(new).replace(path)


def remove(*paths: str) -> None:
    """Delete the files PATHS that exist."""
    for path in paths:
        Path(path).unlink(missing_ok=True)


def values(key: str) -> list[str]:
    """Return what follows KEY in each line of the state starting with it."""
    return [line[len(key) :] for line in lines(STATE) if line.startswith(key)]


def pull_request() -> str:
    """Return the state's first pr: value."""
    return next(iter(values("pr: ")), "")


def checks() -> bool:
    """Whether the state has a check: line."""
    return any(values("check: "))


def failing() -> str:
    """Return the first check the last run does not hold as passing.

    One also failing on main counts as passing. If all pass, the first fail line, which
    has no check: line.
    """
    recorded = lines(RESULTS)
    for command in values("check: "):
        main = f"also fails on main: {command}"
        if not any(
            line in (f"pass {command}", main) or line.startswith(f"{main}: ")
            for line in recorded
        ):
            return command
    return next((line[5:] for line in recorded if line.startswith("fail ")), "")


def refuse(message: str, count: str = COUNT) -> NoReturn:
    """Exit 2 with MESSAGE, or 0 once the file COUNT holds CAP refusals."""
    text = read(count).strip()
    refusals = int(text) if re.fullmatch("[0-9]+", text) else 0
    if refusals >= CAP:
        remove(count)
        out(f'{{"systemMessage":"build: gave up after {CAP} refused stops"}}\n')
        sys.exit(0)
    write(count, f"{refusals + 1}\n")
    stop(message, 2)


def link(path: str) -> str:
    """Read the target of the link PATH; nothing if it is none."""
    try:
        return str(Path(path).readlink())
    except OSError:
        return ""


def alive(target: str) -> bool:
    """Whether TARGET is the PID of a live process."""
    if not re.fullmatch("[1-9][0-9]*", target):
        return False
    try:
        os.kill(int(target), 0)
    except (OSError, OverflowError):
        return False
    return True


def hold(lock: str) -> bool:
    """Take LOCK, a link to its owner's PID, unless a live process holds it.

    A dead owner's is taken over.
    """

    def take() -> bool:
        try:
            Path(lock).symlink_to(own)
        except OSError:
            return False
        return link(lock) == own

    own = str(os.getpid())
    if take():
        return True
    owner = link(lock)
    if alive(owner):
        return False
    if owner and link(lock) == owner:
        remove(lock)
    return take()
