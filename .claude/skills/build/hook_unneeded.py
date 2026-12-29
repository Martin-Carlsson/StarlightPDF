"""The code lines the branch adds that a command passes without: unneeded.

Trials run in copies, one a CPU, each in a worker process of its own. In the directory
tmp, p.K holds the PID of worker K's trial (0: the baseline's), claim.I marks line I as
a worker's, out.I holds what to print for it, done has a line for each line judged, and
stopped appears once every trial is killed.
"""

import contextlib
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import traceback
from pathlib import Path

from hook_lints import lints
from hook_operands import Pair, operands
from hook_pick import Picked, fingerprint, pick
from hook_process import Signals, fork, ignore, kill, seconds, spawn
from hook_run import copy, output
from hook_state import DIR, UNNEEDED, append, lines, out, read, remove, say, write

PID = f"{DIR}/unneeded.pid"


def unneeded(args: list[str]) -> None:
    """Judge the lines in the paths ARGS name after the command, all if none."""
    if not args:
        say("build: usage: hook.py unneeded 'CMD' [PATH...]")
        sys.exit(2)
    run = Run(args[0], tempfile.mkdtemp())
    Path(DIR).mkdir(parents=True, exist_ok=True)
    status = 1
    try:
        try:
            run.signals.install("SIGPIPE")
            write(PID, f"{os.getpid()}\n")
            status = run.judged(args[1:])
        finally:
            # From here a signal kills the trials and no more exits.
            run.ending = True
    finally:
        run.finish()
    sys.exit(status)


class Run:
    """A run. A first signal exits; a further one kills every trial."""

    def __init__(self, command: str, tmp: str) -> None:
        """Judge by COMMAND, working in the directory TMP."""
        self.signals = Signals(self.leave)
        self.command = command
        self.tmp = tmp
        self.ending = False
        # In a worker, the run handles a further signal.
        self.worker = 0
        self.workers: list[int] = []
        self.trial: subprocess.Popen[bytes] | None = None
        # The copy trials run in, once made; the lines picked, their operands, and the
        # numbers of those to try.
        self.copy = ""
        self.lines: list[Picked] = []
        self.pairs: list[list[Pair]] = []
        self.todo: list[int] | None = None

    def leave(self, status: int) -> None:
        """Exit with STATUS on a first signal; on a further one kill the trials."""
        if not self.ending:
            self.ending = True
            sys.exit(status)
        if not self.worker:
            self.stop()

    def stop(self) -> None:
        """Kill every trial and its process group.

        A worker whose trial ends after this records nothing.
        """
        write(f"{self.tmp}/stopped", "")
        for path in Path(self.tmp).glob("p.*"):
            if pid := read(str(path)).strip():
                kill(int(pid), "SIGKILL", lead=True)

    def end(self) -> None:
        """Send TERM to this process's trial, if any, and its group; wait for it."""
        if self.trial:
            kill(self.trial.pid, "SIGTERM", lead=True)
            self.trial.wait()

    def finish(self) -> None:
        """End the baseline, then the workers, each ending its trial.

        Then count the lines left untried and drop the copies.
        """
        self.end()
        for pid in self.workers:
            terminate(pid)
        self.wait()
        self.stop()
        ignore()
        left = len(self.todo or []) - len(lines(f"{self.tmp}/done"))
        if left > 0:
            with contextlib.suppress(OSError):
                say(f"build: {left} lines left untried")
        shutil.rmtree(self.tmp, ignore_errors=True)
        remove(PID)

    def wait(self) -> None:
        """Wait for every worker."""
        while self.workers:
            # One a signal cut the wait for just as it ended is gone.
            with contextlib.suppress(ChildProcessError):
                os.waitpid(self.workers[-1], 0)
            self.workers.pop()

    def judged(self, paths: list[str]) -> int:
        """Print the lines in PATHS found unneeded; the exit status."""
        self.recall()
        self.lines = pick(UNNEEDED, paths)
        self.todo = list(range(len(self.lines)))
        self.pairs = []
        for i, line in enumerate(self.lines):
            splits = "&&" in line.text or "|" in line.text
            self.pairs.append(operands(line.file, line.text) if splits else [])
            if (found := self.judge(i)) is not None:
                write(self.found(i), found)
                self.todo.remove(i)
        if self.todo:
            self.compare()
        found = "".join(read(self.found(i)) for i in range(len(self.lines)))
        out(found)
        if found or len(lines(f"{self.tmp}/done")) < len(self.todo):
            return 1
        if not self.todo:
            say("build: no line to try")
        return 0

    def found(self, i: int) -> str:
        """Return the file of what to print for line I."""
        return f"{self.tmp}/out.{i}"

    def recall(self) -> None:
        """Drop the lines recorded unneeded if the code or the command changed."""
        code = f"{fingerprint()}\n{self.command}\n"
        now = f"code\t{output('git', 'hash-object', '--stdin', data=code)}"
        recorded = lines(UNNEEDED)
        if now not in recorded:
            kept = [line for line in recorded if re.match(r"needed( [0-9.]+)?\t", line)]
            write(UNNEEDED, "".join(f"{line}\n" for line in [*kept, now]))

    def compare(self) -> None:
        """Try the lines to try in copies.

        They are clones, build products included, of the one the baseline ran in.
        """
        first = f"{self.tmp}/c1"
        Path(first).mkdir()
        copy(first)
        self.copy = first
        if not self.passes(self.command, limit=None):
            say("build: CMD fails on the unchanged files; nothing to compare")
            sys.exit(1)
        count = min(os.cpu_count() or 1, len(self.todo or []))
        clone = ["-c"] if sys.platform == "darwin" else []
        for k in range(2, count + 1):
            output("cp", "-pR", *clone, first, f"{self.tmp}/c{k}")
        for k in range(1, count + 1):
            with self.signals.start():
                pid = fork()
                if not pid:
                    self.work(k)
                self.workers.append(pid)
        self.wait()

    def work(self, k: int) -> None:
        """Judge, as worker K, the lines no other claims, then end the process."""
        status = 1
        try:
            try:
                self.worker = k
                self.workers = []
                self.copy = f"{self.tmp}/c{k}"
                self.signals.starting = False
                if not self.signals.held:
                    self.claim()
                    status = 0
            finally:
                self.ending = True
        finally:
            error = sys.exception()
            if error and not isinstance(error, SystemExit):
                traceback.print_exception(error)
            self.end()
            os._exit(status)

    def claim(self) -> None:
        """Judge each line to try no other worker has claimed."""
        for i in self.todo or []:
            try:
                Path(f"{self.tmp}/claim.{i}").touch(exist_ok=False)
            except FileExistsError:
                continue
            line = self.lines[i]
            text = lines(f"{self.copy}/{line.file}")
            # A line the copy does not hold is left untried.
            if text[line.number - 1 : line.number] != [line.text]:
                continue
            write(self.found(i), self.judge(i) or "")
            append(f"{self.tmp}/done", f"{i}\n")

    def judge(self, i: int) -> str | None:
        """Return what to print for line I: itself or its operands found unneeded.

        Tries each not recorded and records its verdict or, with no copy, returns None.
        """
        line = self.lines[i]
        place = f"{line.file}:{line.number}: "
        verdict = line.verdict
        if verdict == "-":
            if not self.copy:
                return None
            verdict = self.verdict(line, None)
            append(UNNEEDED, f"{verdict}\t{line.file}\t{line.text}\n")
        if verdict == "unneeded":
            return f"{place}{line.text}\n"
        found = ""
        for j, (operand, left) in enumerate(self.pairs[i]):
            # Operand J of the M-th line of that text is J.M, .1 left out.
            name = f"{j}.{line.nth}" if line.nth > 1 else f"{j}"
            key = f" {name}\t{line.file}\t{line.text}"
            recorded = lines(UNNEEDED)
            if f"unneeded{key}" in recorded:
                verdict = "unneeded"
            elif f"needed{key}" in recorded:
                verdict = "needed"
            elif self.copy:
                verdict = self.verdict(line, left)
                append(UNNEEDED, f"{verdict}{key}\n")
            else:
                return None
            if verdict == "unneeded":
                found += f"{place}operand {operand}: {line.text}\n"
        return found

    def verdict(self, line: Picked, left: str | None) -> str:
        """Try LINE left out, or replaced by LEFT, in the copy.

        It is unneeded if the command, then each lint of its file passes.
        """
        path = Path(self.copy, line.file)
        before = path.read_bytes()
        kept = lines(str(path))
        kept[line.number - 1 : line.number] = [] if left is None else [left]
        after = os.fsencode("".join(f"{text}\n" for text in kept))
        path.write_bytes(after)
        limit = seconds("UNNEEDED_LIMIT", 300)
        needed = not self.passes(self.command, limit)
        areas = Path(self.copy, "ci/check").is_dir()
        for lint in lints([line.file], formatters=False) if areas else []:
            if needed:
                break
            if not self.passes(lint, limit):
                # One that fails with the line in place too counts as passing.
                path.write_bytes(before)
                needed = self.passes(lint, limit)
                path.write_bytes(after)
        path.write_bytes(before)
        return "needed" if needed else "unneeded"

    def passes(self, command: str, limit: int | None) -> bool:
        """Whether COMMAND passes in the copy within LIMIT seconds."""
        listed = f"{self.tmp}/p.{self.worker}"
        env = {"CARGO_TARGET_DIR": f"{self.copy}/target"}
        status = 1
        with self.signals.start():
            trial = spawn(["sh", "-c", command], self.copy, env)
            self.trial = trial
            write(listed, f"{trial.pid}\n")
        with contextlib.suppress(subprocess.TimeoutExpired):
            status = trial.wait(limit)
        kill(trial.pid, "SIGKILL")
        trial.wait()
        self.trial = None
        write(listed, "")
        if Path(f"{self.tmp}/stopped").exists():
            sys.exit(1)
        return status == 0


def terminate(pid: int) -> None:
    """Send TERM to the process PID, if it runs."""
    with contextlib.suppress(OSError):
        os.kill(pid, signal.SIGTERM)
