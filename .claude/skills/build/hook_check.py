"""Running the build's checks: check."""

import os
import re
import shlex
import shutil
import sys
import tempfile
from collections.abc import Mapping
from pathlib import Path
from typing import IO

from hook_lints import lints
from hook_process import DROPPED, Signals, Stream, ignore, limited, nice
from hook_run import ask, attempt, extract, fetched, output, passes, tree
from hook_state import (
    AREAS,
    COUNT,
    LOCK,
    RAN,
    RESULTS,
    append,
    checks,
    hold,
    lines,
    out,
    put,
    read,
    remove,
    replace,
    split,
    stop,
    unique,
    values,
    write,
)

AREA = "sh ci/check.sh "
MODS = ".claude/mods"
PLAIN = re.compile("[A-Za-z0-9 ._/=:,+-]*")
INPUTS = "# inputs: "
MAIN = "also fails on main:"
FAILED, ENDED = 1, 2


def check(scope: str) -> None:
    """Run the state's checks and the changed files' lints; exit 1 if one fails.

    With SCOPE all, the areas too.
    """
    if not checks():
        stop("no build in progress, or no check: lines")
    nice()
    signals = Signals()
    signals.install()
    if not hold(LOCK):
        stop("a check is in progress; no checks run")
    try:
        tmp = tempfile.mkdtemp()
        try:
            # A copy a check makes lands in tmp.
            os.environ["TMPDIR"] = tmp
            tempfile.tempdir = tmp
            passed = prepare(signals, tmp, everything=scope == "all").run()
        finally:
            ignore()
            shutil.rmtree(tmp, ignore_errors=True)
    finally:
        remove(LOCK)
    sys.exit(not passed)


def prepare(signals: Signals, tmp: str, *, everything: bool) -> "Run":
    """Fetch main and list new files git does not ignore."""
    if not fetched():
        stop("git fetch origin main failed; no checks run")
    # Removals stay unstaged.
    output("git", "add", "-N", "--ignore-removal", ".")
    remove(COUNT)
    write(f"{RESULTS}.tmp", "")
    return Run(signals, tmp, everything=everything)


def shared(command: str) -> str:
    """Return the plain command before COMMAND's first " | "; nothing if none.

    It runs once if several checks share it.
    """
    suite, pipe, _ = command.partition(" | ")
    return suite if pipe and PLAIN.fullmatch(suite.replace("2>&1", "")) else ""


class Run:
    """A run of the checks."""

    def __init__(self, signals: Signals, tmp: str, *, everything: bool) -> None:
        """List the checks."""
        self.signals = signals
        self.tmp = tmp
        self.root = os.environ["PWD"]
        self.everything = everything
        self.merge_base = ask("git", "merge-base", "HEAD", "origin/main")
        self.empty = output("git", "hash-object", "-t", "tree", os.devnull)
        self.base = self.merge_base or self.empty
        self.tree = tree()
        self.checks = values("check: ")
        if self.mods(self.tree) != (self.merge_base and self.mods(self.merge_base)):
            self.checks.append(f"python3 {MODS}/typecheck.py")
        self.changed = self.differing(self.base, self.tree)
        # Where the areas are, the changed files' lints as the areas run them.
        self.lints: list[str] = []
        if Path("ci/check").is_dir():
            files = [file for file in split(self.changed) if Path(file).is_file()]
            self.lints = lints(files, formatters=True)
        self.checks += self.lints
        # The areas selected and, of them, the tree each kept one passed on; the checks
        # kept with them.
        self.areas: list[str] = []
        self.kept: dict[str, str] = {}
        self.keep: set[str] = set()
        self.since: dict[str, list[str]] = {}
        self.ended: set[str] = set()
        self.selects = everything and Path("ci/areas.sh").is_file()
        if self.selects:
            self.select()
        self.suites = [shared(command) for command in self.checks]
        self.stale: set[str] = set()
        for command in self.checks:
            if not self.holds(command):
                self.stale |= {command, shared(command)} - {""}

    def mods(self, name: str) -> str:
        """Return the hash of the mods in the tree NAME."""
        return ask("git", "rev-parse", "--verify", "-q", f"{name}:{MODS}")

    def differing(self, old: str, new: str) -> str:
        """Return the paths that differ between the trees OLD and NEW."""
        return output(
            *("git", "-c", "core.quotePath=false", "diff", "--name-only"),
            *("--no-renames", old, new),
        )

    def select(self) -> None:
        """Add the areas ci/areas.sh selects for the build's diff, as CI does.

        All but those kept are set up first.
        """
        self.areas = split(output("sh", "ci/areas.sh", data=f"{self.changed}\n"))
        for area in self.areas:
            passed = next(
                (
                    name
                    for name, passing in fields(AREAS)
                    if passing == area and re.fullmatch("[0-9a-f]+", name)
                ),
                "",
            )
            since = self.selected_since(passed) if passed else None
            if since is None or area in since:
                continue
            self.kept[area] = passed
            script = f"ci/check/{area}.sh"
            held = {f"sh {script}", *lines(script)}
            self.keep |= {f"{AREA}{area}", *held.intersection(self.lints)}
        if run := [area for area in self.areas if area not in self.kept]:
            self.checks.append(f"sh ci/setup.sh {' '.join(run)}")
        self.checks += [f"{AREA}{area}" for area in self.areas]

    def selected_since(self, old: str) -> list[str] | None:
        """Return the areas selected for the paths changed since the tree OLD.

        None if git or ci/areas.sh fails.
        """
        if old in self.since:
            return self.since[old]
        status, changed = attempt(
            *("git", "-c", "core.quotePath=false", "diff", "--name-only"),
            *("--no-renames", old, self.tree),
            quiet=True,
        )
        areas = ""
        # No line would select all.
        if not status and changed:
            status, areas = attempt("sh", "ci/areas.sh", data=f"{changed}\n")
        if status:
            return None
        self.since[old] = split(areas)
        return self.since[old]

    def holds(self, command: str) -> bool:
        """Whether COMMAND's recorded result still holds."""
        if command in self.keep:
            return True
        passed = next((name for name, ran in fields(RAN) if ran == command), "")
        if self.everything or not passed or f"pass {command}" not in lines(RESULTS):
            return False
        _, marker, inputs = command.rpartition(INPUTS)
        if not marker:
            return passed == self.tree
        try:
            paths = shlex.split(inputs)
        except ValueError:
            return False
        same = ("git", "diff", "--quiet")
        return passes(*same, passed, self.tree, "--", *paths) and not passes(
            *same, self.empty, self.tree, "--", *paths
        )

    def run(self) -> bool:
        """Run the checks and record the results; whether all pass."""
        passed = True
        for command, suite in zip(self.checks, self.suites, strict=True):
            verdict, names = "pass", ""
            if command in self.stale or suite in self.stale:
                verdict, names = self.judge(command, suite)
            passed = passed and verdict != "fail"
            line = f"{verdict} {command}{f': {names}' if names else ''}\n"
            append(f"{RESULTS}.tmp", line)
        return self.record() and passed

    def judge(self, command: str, suite: str) -> tuple[str, str]:
        """Run COMMAND, after SUITE if shared: its verdict and the names after it."""
        run = command
        given = os.devnull
        if suite and self.suites.count(suite) > 1:
            run = command.removeprefix(f"{suite} | ")
            given = f"{self.tmp}/{self.suites.index(suite)}"
            if not Path(given).exists() and self.suite(suite, given) == ENDED:
                self.ended.add(suite)
        area = self.everything and command.startswith(AREA)
        if suite in self.ended:
            # A shared suite ended at the limit fails each check of its group.
            status = ENDED
        else:
            with Path(given).open("rb") as stdin:
                if command in self.lints:
                    status = self.lint(command, run, stdin)
                elif area:
                    status = self.area(run, self.root, stdin, f"{self.tmp}/run")
                else:
                    status = self.limited(["sh", "-c", run], self.root, {}, stdin)
        if area and status == FAILED:
            return self.on_main(command)
        return "fail" if status else "pass", ""

    def limited(
        self,
        args: list[str],
        where: str,
        env: Mapping[str, str],
        stdin: Stream = DROPPED,
        stdout: Stream = DROPPED,
    ) -> int:
        """Run ARGS limited, stderr dropped."""
        streams = (stdin, stdout, DROPPED)
        return limited(self.signals, args, where, env, streams)

    def suite(self, command: str, output: str) -> int:
        """Run the shared COMMAND, its stdout to the file OUTPUT."""
        with Path(output).open("wb") as file:
            return self.limited(["sh", "-c", command], self.root, {}, stdout=file)

    def lint(self, command: str, run: str, stdin: IO[bytes]) -> int:
        """Run the lint COMMAND as RUN; if it fails, print its output on stderr."""
        log = f"{self.tmp}/lint"
        # Uncolored: Prettier colors its output where CI is set.
        env = {"NO_COLOR": "1"}
        with Path(log).open("wb") as file:
            args = ["sh", "-c", run]
            streams = (stdin, file, file)
            status = limited(self.signals, args, self.root, env, streams)
        if status:
            put(2, f"build: {command}\n{read(log)}")
        return status

    def area(self, command: str, where: str, stdin: Stream, output: str) -> int:
        """Run the area check COMMAND in WHERE, BASE set, printing to the file OUTPUT.

        Its ci/check/AREA.sh, if any, runs instead, traced ("+STATUS LINE: ").
        """
        script = f"ci/check/{command.removeprefix(AREA)}.sh"
        run = command
        if Path(where, script).is_file():
            # Debian's dash has no LINENO.
            plain = passes("sh", "-c", '[ -z "${LINENO-}" ]') and shutil.which("bash")
            shell = "bash --posix" if plain else "sh"
            run = f"PS4='+$? ${{LINENO-}}: ' {shell} -x '{script}'"
        # $0 there, the last argument, names a run ended at the limit.
        args = ["sh", "-c", f"exec 2>&1; {run}", command]
        env = {"BASE": self.merge_base or "origin/main"}
        with Path(output).open("wb") as file:
            return self.limited(args, where, env, stdin, file)

    def on_main(self, command: str) -> tuple[str, str]:
        """Return the verdict on the failing area check COMMAND and the names after it.

        Its output is in tmp/run. It runs on the merge base if the ci/check.sh there
        lists it.
        """
        area = command.removeprefix(AREA)
        here = f"{self.tmp}/run"
        failing = tests(here)
        at = step(area, here, self.root)
        there: list[str] = []
        also = False
        if self.merge_base and self.listed(area.split(" ")[0]):
            output = f"{here}.base"
            base = self.main()
            if self.area(command, base, DROPPED, output) == FAILED:
                there = tests(output)
                also = (
                    set(failing) <= set(there)
                    if failing
                    else not there and step(area, output, base) == at
                )
        if also:
            return MAIN, ", ".join(failing) or at
        return "fail", ", ".join(name for name in failing if name not in there)

    def listed(self, area: str) -> bool:
        """Whether the merge base's ci/check.sh lists AREA."""
        path = f"{self.tmp}/list"
        with Path(path).open("wb") as file:
            args = ["sh", "-c", "sh ci/check.sh --list"]
            status = self.limited(args, self.main(), {}, stdout=file)
        return not status and any(line.split()[:1] == [area] for line in lines(path))

    def main(self) -> str:
        """Return the copy of the merge base, made once a run.

        It holds its tracked files, a .git listing them and links to ignored paths.
        """
        base = f"{self.tmp}/base"
        if Path(base).is_dir():
            return base
        Path(base).mkdir()
        extract(self.merge_base, base)
        output("git", "init", "-q", where=base)
        absolute = "--path-format=absolute"
        objects = output("git", "rev-parse", absolute, "--git-path", "objects")
        write(f"{base}/.git/objects/info/alternates", f"{objects}\n")
        output("git", "reset", "-q", self.merge_base, where=base)
        others = ("git", "ls-files", "-o", "-i", "--exclude-standard", "--directory")
        for line in split(output(*others)):
            name = line.removesuffix("/")
            path = Path(base, name)
            path.parent.mkdir(parents=True, exist_ok=True)
            if not path.exists() and not path.is_symlink():
                path.symlink_to(f"{self.root}/{name}")
        return base

    def record(self) -> bool:
        """Record the results; whether main changed none of the build's files."""
        now = tree()
        names = ("git", "diff", "--name-only", "--no-renames", self.base)
        theirs = split(output(*names, "origin/main"))
        both = set(theirs).intersection(split(output(*names, now)))
        text = read(f"{RESULTS}.tmp")
        for path in sorted(both, key=os.fsencode):
            text += f"fail merge origin/main, which also changed {path}\n"
        if self.selects:
            # The tree each selected area passed on: a kept one's, else these files'.
            passed = {
                area: self.tree
                for area in self.areas
                if f"pass {AREA}{area}" in split(text)
            }
            trees = {**passed, **self.kept}
            order = [area for area in self.areas if area in trees]
            replace(AREAS, "".join(f"{trees[area]} {area}\n" for area in order))
        out(text)
        write(f"{RESULTS}.tmp", f"{text}tree {now}\n")
        replace(RAN, "".join(f"{self.tree} {command}\n" for command in self.checks))
        Path(f"{RESULTS}.tmp").replace(RESULTS)
        return not both


def fields(path: str) -> list[tuple[str, str]]:
    """Return the first word and the rest of each line of the file PATH."""
    parts = [line.partition(" ") for line in lines(path)]
    return [(first, rest) for first, _, rest in parts]


def tests(path: str) -> list[str]:
    """List each test the output in the file PATH fails, once.

    Cargo's "test NAME ... FAILED", TAP's "not ok N - NAME", unittest's "FAIL: NAME" or
    "ERROR: NAME", and "FAIL NAME".
    """
    patterns = (
        r"FAIL ([^:].*?)(?:: exit [0-9]+, stderr: .*)?",
        r"(?:FAIL|ERROR): (.*)",
        r" *not ok [0-9]+ - (.*)",
        r"test (.*) \.\.\. FAILED",
    )
    found: list[str] = []
    for line in lines(path):
        for pattern in patterns:
            if match := re.fullmatch(pattern, line, re.DOTALL):
                found += filter(None, [str(match[1])])
                break
    return unique(found)


def step(area: str, path: str, where: str) -> str:
    """Return "line N: TEXT", the last line of ci/check/AREA.sh in WHERE to run.

    TEXT holds the lines it continues in. It is the last traced in the file PATH after a
    command that did not fail ("+0 LINE: "); an EXIT trap's first command follows one
    that did. Nothing if there is no such script.
    """
    script = Path(where, f"ci/check/{area}.sh")
    if not script.is_file():
        return ""
    traced = [re.match(r"\++0 ([0-9]+): ", line) for line in lines(path)]
    last = next((match[1] for match in reversed(traced) if match), "")
    text = ""
    if last:
        rest = iter(["", *lines(str(script))][int(last) :])
        text = next(rest, "")
        while text.endswith("\\"):
            text = text[:-1] + next(rest, "")
    return re.sub(r"[ \t\n\v\f\r]+", " ", f"line {last}: {text}")
