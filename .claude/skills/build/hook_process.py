"""Process groups, limits, signals and niceness: every call only POSIX has."""

import contextlib
import math
import os
import signal
import subprocess
import sys
import time
from collections.abc import Callable, Mapping
from types import FrameType
from typing import IO

from hook_state import put, say

Stream = IO[bytes] | int

DROPPED = subprocess.DEVNULL
NICE = 10
SIGNALS = ("SIGHUP", "SIGINT", "SIGTERM", "SIGPIPE")
# Seconds between two looks at a process.
PAUSE = 0.01


class Signals:
    """The first signal caught: leave exits with 128 + N for signal N.

    No handler exits: that could come between a process's start and its listing, or
    where the standard library holds a lock.
    """

    def __init__(self) -> None:
        """Start with none caught."""
        self.held = 0
        # Once set, no signal exits any more.
        self.ending = False
        # What a further signal calls, or any once ending.
        self.further: Callable[[], None] | None = None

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

    def release(self) -> None:
        """Let HUP, INT and TERM end the hook at once; leave if one came."""
        for name in ("SIGHUP", "SIGINT", "SIGTERM"):
            number = signal.Signals[name]
            ignored = signal.getsignal(number) is nothing
            action = signal.SIG_IGN if ignored else signal.SIG_DFL
            _: object = signal.signal(number, action)
        self.leave()

    def caught(self, number: int, _frame: FrameType | None) -> None:
        """Hold the signal NUMBER for leave, or act on a further one."""
        if not (self.held or self.ending):
            self.held = 128 + number
        elif self.further:
            self.further()

    def leave(self) -> None:
        """Exit if a signal came."""
        if self.held and not self.ending:
            self.ending = True
            sys.exit(self.held)

    def wait(self, over: Callable[[], bool], limit: float | None = None) -> bool:
        """Whether OVER holds within LIMIT seconds; leave if a signal comes."""
        end = time.monotonic() + (math.inf if limit is None else limit)
        while not (done := over()) and time.monotonic() < end:
            self.leave()
            time.sleep(PAUSE)
        self.leave()
        return done


signals = Signals()


def nothing(_number: int, _frame: FrameType | None) -> None:
    """Ignore a signal the hook's commands do not."""


def ignore() -> None:
    """Ignore further signals, so none cuts the cleanup short."""
    for name in SIGNALS:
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
    process = spawn(args, where, env, streams)
    try:
        if signals.wait(lambda: process.poll() is not None, limit):
            return int(process.wait() != 0)
        kill(process.pid, "SIGTERM")
        signals.wait(lambda: process.poll() is not None, 5)
        kill(process.pid, "SIGKILL")
    except SystemExit:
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
        # Python drops a signal the copy gets before it is set up.
        names = {signal.Signals[name] for name in SIGNALS}
        before = signal.pthread_sigmask(signal.SIG_BLOCK, names)
        try:
            pid = os.fork()
        finally:
            signal.pthread_sigmask(signal.SIG_SETMASK, before)
    return pid


def ended(pid: int) -> bool:
    """Whether the child PID has ended; reaps it."""
    # No child: reaped by the system, as where SIGCHLD is ignored.
    with contextlib.suppress(ChildProcessError):
        return sys.platform == "win32" or os.waitpid(pid, os.WNOHANG)[0] == pid
    return True
