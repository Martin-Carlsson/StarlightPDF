"""What every hook does first: prompt, and the gate the others pass."""

import contextlib
import os
import re
import sys
import time
from pathlib import Path

from hook_state import (
    CLOCK,
    DONE,
    STATE,
    lines,
    out,
    read,
    remove,
    replace,
    stop,
)

LIMIT = 259200
PAUSED = "status: paused"


def gate(mode: str) -> str:
    """Return the input of the hook MODE; exit unless a build runs, not paused."""
    # A finished build is kept for the pane; a new build's state differs from it.
    if not Path(STATE).is_file() or finished():
        sys.exit(0)
    if mode == "prompt":
        prompt()
        sys.exit(0)
    if "status: blocked" in lines(STATE):
        if mode == "stop":
            remove(CLOCK)
        sys.exit(0)
    if PAUSED in lines(STATE) or pause(mode):
        if mode == "tool":
            stop("paused after 72 hours without the user. Say so and stop.", 2)
        sys.exit(0)
    return given()


def finished() -> bool:
    """Whether the state is that of the build that ended last."""
    try:
        return Path(STATE).read_bytes() == Path(DONE).read_bytes()
    except OSError:
        return False


def given() -> str:
    """Return the hook's input, a JSON object, on one line; nothing from a terminal."""
    if sys.stdin is None or os.isatty(0):
        return ""
    with open(0, "rb", closefd=False) as file:
        return os.fsdecode(file.read()).replace("\n", " ")


def prompt() -> None:
    """Restart the clock and end a pause, unless the prompt is a task notification."""
    if "<task-notification>" in given():
        return
    restart(int(time.time()))
    if PAUSED in lines(STATE):
        working = "status: working"
        kept = [working if line == PAUSED else line for line in lines(STATE)]
        replace(STATE, "".join(f"{line}\n" for line in kept))


def restart(now: int) -> None:
    """Set the clock to NOW, if it can be written."""
    with contextlib.suppress(OSError):
        replace(CLOCK, f"{now}\n")


def pause(mode: str) -> bool:
    """Start the clock if it is not running; past LIMIT seconds pause the build.

    Returns whether it did, or exits if MODE is stop.
    """
    now = int(time.time())
    started = read(CLOCK).rstrip("\n")
    if not re.fullmatch("[0-9]+", started):
        restart(now)
        return False
    if now - int(started) <= LIMIT:
        return False
    kept = [line for line in lines(STATE) if not line.startswith("status: ")]
    replace(STATE, "".join(f"{line}\n" for line in [PAUSED, *kept]))
    remove(CLOCK)
    if mode == "stop":
        message = "build: paused after 72 hours without the user"
        out(f'{{"systemMessage":"{message}"}}\n')
        sys.exit(0)
    return True
