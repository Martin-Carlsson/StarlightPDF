"""Process groups, limits, signals and niceness: every call only POSIX has."""

import contextlib
import os
import signal
import subprocess
import sys
from collections.abc import Callable, Generator, Mapping
from types import FrameType
from typing import IO

from hook_state import put, say

Stream = IO[bytes] | int

DROPPED = subprocess.DEVNULL
NICE = 10


class Signals:
    """Leaves with 128 + N on signal N; while a process starts, once it has."""

    def __init__(self, leave: Callable[[int], None] | None = None) -> None:
        """Leave by calling LEAVE, or by exiting."""
        self.leave = leave or quit_with
        self.starting = False
        self.held = 0

    def install(self, *names: str) -> None:
        """Handle HUP, INT, TERM and NAMES.

        The hook goes on ignoring one ignored at its start; its commands do not.
        """
        for name in ("SIGHUP", "SIGINT", "SIGTERM", *names):
            number = signal.Signals[name]
            before: object = signal.getsignal(number)
            # Python itself ignores PIPE.
            if before is signal.SIG_IGN and name != "SIGPIPE":
                _: object = signal.signal(number, nothing)
            else:
                _ = signal.signal(number, self.caught)

    def caught(self, number: int, _frame: FrameType | None) -> None:
        """Leave for the signal NUMBER."""
        if self.starting:
            self.held = 128 + number
        else:
            self.leave(128 + number)

    @contextlib.contextmanager
    def start(self) -> Generator[None]:
        """Hold signals back while a process starts and is recorded."""
        self.starting = True
        try:
            yield
        finally:
            self.starting = False
        if self.held:
            status, self.held = self.held, 0
            self.leave(status)


def quit_with(status: int) -> None:
    """Exit with STATUS, whatever signals follow."""
    ignore()
    sys.exit(status)


def nothing(_number: int, _frame: FrameType | None) -> None:
    """Ignore a signal the hook's commands do not."""


def ignore() -> None:
    """Ignore further signals, so none cuts the cleanup short."""
    for name in ("SIGHUP", "SIGINT", "SIGTERM", "SIGPIPE"):
        _: object = signal.signal(signal.Signals[name], signal.SIG_IGN)


def seconds(name: str, default: int) -> int | None:
    """Return the limit the environment variable NAME sets, else DEFAULT; none if 0."""
    return int(os.environ.get(name) or default) or None


def spawn(
    args: list[str],
    where: str,
    env: Mapping[str, str],
    streams: tuple[Stream, Stream, Stream] = (DROPPED, DROPPED, DROPPED),
) -> subprocess.Popen[bytes]:
    """Start ARGS in its own process group in WHERE; STREAMS: stdin, stdout, stderr."""
    return subprocess.Popen(  # noqa: S603 the state file's commands and the areas
        args,
        cwd=where,
        env={**os.environ, "PWD": where, **env},
        stdin=streams[0],
        stdout=streams[1],
        stderr=streams[2],
        process_group=0,
    )


def kill(pid: int, name: str, *, lead: bool = False) -> None:
    """Send the signal NAME to the process group PID and, with LEAD, to PID itself."""
    if sys.platform != "win32":
        # macOS: EPERM for a group of zombies.
        with contextlib.suppress(OSError):
            os.killpg(pid, signal.Signals[name])
        if lead:
            with contextlib.suppress(OSError):
                os.kill(pid, signal.Signals[name])


def limited(
    signals: Signals,
    args: list[str],
    where: str,
    env: Mapping[str, str],
    streams: tuple[Stream, Stream, Stream],
) -> int:
    """Run ARGS as spawn does: 0 passed, 1 failed, 2 ended at the limit.

    Past $CHECK_LIMIT seconds (default 600) its group is ended, and ARGS' last is named
    on STREAMS' stderr or, if that is dropped, the hook's. A signal kills the group at
    once.
    """
    limit = seconds("CHECK_LIMIT", 600)
    process = None
    try:
        with signals.start():
            process = spawn(args, where, env, streams)
        with contextlib.suppress(subprocess.TimeoutExpired):
            return int(process.wait(limit) != 0)
        kill(process.pid, "SIGTERM")
        with contextlib.suppress(subprocess.TimeoutExpired):
            process.wait(5)
        kill(process.pid, "SIGKILL")
    except SystemExit:
        if process:
            kill(process.pid, "SIGKILL", lead=True)
        raise
    ended = f"build: ended after {limit} s: {args[-1]}"
    if isinstance(streams[2], int):
        say(ended)
    else:
        put(streams[2].fileno(), f"{ended}\n")
    return 2


def nice() -> None:
    """Run at NICE at least."""
    if sys.platform != "win32" and os.getpriority(os.PRIO_PROCESS, 0) < NICE:
        os.setpriority(os.PRIO_PROCESS, 0, NICE)


def fork() -> int:
    """Start a copy of this process: 0 in it, else its PID."""
    pid = 0
    if sys.platform != "win32":
        pid = os.fork()
    return pid
