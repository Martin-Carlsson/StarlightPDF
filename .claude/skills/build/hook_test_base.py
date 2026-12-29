"""What the build hook's tests share: case registry, fixture repository and stubs."""

import atexit
import concurrent.futures
import fnmatch
import itertools
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from collections.abc import Callable, Mapping
from typing import NamedTuple, TypedDict, Unpack

SKILL = pathlib.Path(__file__).resolve().parent
ROOT = SKILL.parents[2]
HOOK = SKILL / "hook.py"
# The hook as its messages and the state file name it, and the type-check's check line.
COMMAND = "python3 .claude/skills/build/hook.py"
TYPECHECK = "python3 .claude/mods/typecheck.py"
URL = "https://example.test/1"
# Holds everything the tests write; each case has a directory of its own in it.
BASE = pathlib.Path(tempfile.mkdtemp())
atexit.register(shutil.rmtree, BASE, ignore_errors=True)

# Logs its arguments to gh.log and answers from the case's gh.* files.
# blocked_by of issue N: gh.blocked.N (none if absent). The pull request's head, labels
# and body: gh.head, gh.labels and gh.body; its checks: gh.checks, "NAME BUCKET LINK"
# lines. A merge: gh.merge.err on stderr, status gh.merge.code (0); a pr edit: nothing.
# issue edit N --add-label building claims N. With gh.issues, "NUMBER BUILDING" lines,
# issue list prints it after a delay (search lags), issue view N whether N is claimed.
# api graphql: review threads' isResolved values, gh.threads.
# main's latest ci run: gh.main, a "CONCLUSION RUN_ID HEAD_SHA URL" line (none if
# absent); its failed jobs: gh.jobs, a name per line; api on a run: gh.run, "ATTEMPT
# STATUS PATH". issue view N --json title: gh.title (t).
# With gh.once, a call, only one holding gh.when if any, prints it on stderr, exits 1
# and removes it: a transient error.
# run rerun: exits 1 with gh.rerun.fail; else attempt 2 is in progress, the next pr
# checks still prints gh.out, then gh.rerun replaces it and the attempt completes.
# All else prints gh.out (pass), gh.err on stderr, and exits gh.code (0); gh.out holds
# "BUCKET<TAB>WORKFLOW<TAB>NAME<TAB>STATE<TAB>LINK" lines, or their first columns.
GH = r"""#!/bin/sh
t=$(dirname "$0")/..
echo "$*" >>"$t/gh.log"
w=$(cat "$t/gh.when" 2>/dev/null) || w=
if [ -f "$t/gh.once" ]; then
  case "$*" in
    *"${w}"*)
      cat "$t/gh.once" >&2
      rm -f "$t/gh.once"
      exit 1
      ;;
    *) ;;
  esac
fi
case "$*" in
  *actions/runs/[0-9]*)
    case "$*" in */jobs*) cat "$t/gh.jobs" ;; *) cat "$t/gh.run" ;; esac 2>/dev/null
    exit 0
    ;;
  'issue view '*' --json title '*)
    cat "$t/gh.title" 2>/dev/null || echo t
    exit 0
    ;;
  'run rerun '*)
    if [ -f "$t/gh.rerun.fail" ]; then exit 1; fi
    if [ -f "$t/gh.rerun" ]; then mv "$t/gh.rerun" "$t/gh.next"; fi
    echo '2 in_progress .github/workflows/ci.yml' >"$t/gh.run"
    exit 0
    ;;
  *actions/*runs*)
    cat "$t/gh.main" 2>/dev/null
    exit 0
    ;;
  *issues/*/dependencies/blocked_by*)
    n=$*
    n=${n#*issues/}
    cat "$t/gh.blocked.${n%%/*}" 2>/dev/null
    exit 0
    ;;
  'pr view '*' --json headRefOid,labels,body '*)
    cat "$t/gh.head"
    sed 's/^/label: /' "$t/gh.labels"
    echo body:
    exec cat "$t/gh.body"
    ;;
  'pr checks '*' --json name,bucket,link '*)
    if [ ! -s "$t/gh.checks" ]; then
      echo "no checks reported on the '81-x' branch" >&2
      exit 1
    fi
    cat "$t/gh.checks"
    if grep -Eq ' (fail|cancel) ' "$t/gh.checks"; then exit 1; fi
    if grep -q ' pending ' "$t/gh.checks"; then exit 8; fi
    exit 0
    ;;
  'issue list '*)
    if [ -f "$t/gh.issues" ]; then
      sleep 0.5
      exec cat "$t/gh.issues"
    fi
    ;;
  'issue view '*)
    if [ -f "$t/gh.issues" ]; then
      n=$*
      n=${n#issue view }
      if grep -qx "${n%% *}" "$t/gh.claimed" 2>/dev/null; then
        echo true
      else
        echo false
      fi
      exit 0
    fi
    ;;
  'issue edit '*' --add-label building')
    n=$*
    n=${n#issue edit }
    echo "${n%% *}" >>"$t/gh.claimed"
    exit 0
    ;;
  'api graphql '*)
    cat "$t/gh.threads" 2>/dev/null
    exit 0
    ;;
  'pr edit '*) exit 0 ;;
  'pr merge '*)
    if [ -f "$t/gh.merge.err" ]; then cat "$t/gh.merge.err" >&2; fi
    exit "$(cat "$t/gh.merge.code" 2>/dev/null || echo 0)"
    ;;
  *) ;;
esac
if [ -f "$t/gh.err" ]; then cat "$t/gh.err" >&2; fi
if [ -f "$t/gh.out" ]; then cat "$t/gh.out"; else echo pass; fi
if [ "$1" = pr ] && [ -f "$t/gh.next" ]; then
  mv "$t/gh.next" "$t/gh.out"
  echo '2 completed .github/workflows/ci.yml' >"$t/gh.run"
fi
if [ -f "$t/gh.code" ]; then exit "$(cat "$t/gh.code")"; fi
"""

# Runs argv[4:] with the signals argv[1] names at their default action, those argv[2]
# names ignored and the file descriptors in argv[3] closed.
LAUNCH = """
import os, signal, sys
for name in sys.argv[1].split():
    signal.signal(signal.Signals["SIG" + name], signal.SIG_DFL)
for name in sys.argv[2].split():
    signal.signal(signal.Signals["SIG" + name], signal.SIG_IGN)
for number in sys.argv[3].split():
    os.close(int(number))
os.execvp(sys.argv[4], sys.argv[4:])
"""
# After a preamble: runs the hook as `python3 hook.py` would.
RUN = """
import os, runpy, sys
sys.argv = sys.argv[1:]
sys.path[0] = os.path.dirname(sys.argv[0])
runpy.run_path(sys.argv[0], run_name="__main__")
"""


class Run(NamedTuple):
    """How a command ended."""

    code: int
    out: str
    err: str

    @property
    def text(self) -> str:
        """Both outputs."""
        return self.out + self.err


class How(TypedDict, total=False):
    """How to start a command, where it differs from the default."""

    stdin: str
    env: Mapping[str, str]
    unset: str  # a variable to leave out
    cwd: pathlib.Path
    preamble: str  # Python run in the hook's process before it
    signals: str  # names of signals to set to their default action
    ignored: str  # names of signals to ignore
    closed: str  # numbers of file descriptors to close
    group: bool  # lead a process group


def command(args: tuple[str, ...], preamble: str) -> list[str]:
    """Return the command line that runs the hook with `args`."""
    if preamble:
        return [sys.executable, "-c", preamble + RUN, str(HOOK), *args]
    return [sys.executable, str(HOOK), *args]


def python(body: str) -> str:
    """Return a Python script that becomes `sh` running `body` with its arguments."""
    return f'import os, sys\nos.execvp("sh", ["sh", "-c", {body!r}, *sys.argv])\n'


def read(path: pathlib.Path) -> str:
    """Return the text of `path`; any byte survives."""
    return path.read_bytes().decode("utf-8", "surrogateescape")


def lines(text: str) -> list[str]:
    """Return the lines of `text`, each ended by LF."""
    return text.removesuffix("\n").split("\n") if text else []


def compact(value: object) -> str:
    """Return `value` as JSON, spaced as Claude Code sends it."""
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def alive(pid: int) -> bool:
    """Return whether a signal reaches `pid`."""
    try:
        os.kill(pid, 0)
    except (ProcessLookupError, PermissionError):
        return False
    return True


def kill(pid: int, name: str) -> None:
    """Send signal `name` to `pid`, if it still runs."""
    try:
        os.kill(pid, signal.Signals[f"SIG{name}"])
    except ProcessLookupError:
        return


def kill_group(pid: int, name: str) -> None:
    """Send signal `name` to the process group `pid` leads."""
    if sys.platform != "win32":
        os.killpg(pid, signal.Signals[f"SIG{name}"])


class Running:
    """A command in the background, its outputs in files."""

    def __init__(self, argv: list[str], into: pathlib.Path, how: How) -> None:
        """Start `argv`, writing to `into`.out and `into`.err."""
        self.out = into.with_suffix(".out")
        self.err = into.with_suffix(".err")
        given = into.with_suffix(".in")
        given.write_bytes(how.get("stdin", "").encode("utf-8", "surrogateescape"))
        env = {k: v for k, v in how.get("env", {}).items() if k != how.get("unset")}
        with (
            given.open("rb") as stdin,
            self.out.open("wb") as out,
            self.err.open("wb") as err,
        ):
            self.process = subprocess.Popen(  # noqa: S603 arguments are this test's
                argv,
                stdin=stdin,
                stdout=out,
                stderr=err,
                cwd=how.get("cwd"),
                env=env,
                process_group=0 if how.get("group") else None,
            )
        self.pid = self.process.pid

    def wait(self) -> Run:
        """Return how it ended, a signal as the shell reports it."""
        code = self.process.wait(300)
        return Run(code if code >= 0 else 128 - code, read(self.out), read(self.err))

    def end(self) -> None:
        """Kill it if it still runs."""
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait()


class Fixture(unittest.TestCase):
    """One case's directory: a repository, `proj`, on a local origin, and a stub gh."""

    def __init__(self) -> None:
        """Make the directory."""
        super().__init__()
        self.maxDiff = None
        self.tmp = pathlib.Path(tempfile.mkdtemp(dir=BASE))
        self.proj = self.tmp / "proj"
        self.dir = self.proj / ".claude" / "build"
        self.state = self.dir / "state"
        self.results = self.dir / "results"
        self.refusals = self.dir / "refusals"
        self.clock = self.dir / "started"
        self.gh_log = self.tmp / "gh.log"
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        (self.bin / "gh").symlink_to(BASE / "gh")
        (self.tmp / "runs").mkdir()
        self.count = itertools.count()
        self.running: list[Running] = []
        self.env = {
            **os.environ,
            "TMPDIR": str(self.tmp),
            "CLAUDE_PROJECT_DIR": str(self.proj),
            "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}",
            # Outside the working tree, where compiled modules would be new files.
            "PYTHONPYCACHEPREFIX": str(BASE / "pycache"),
        }

    def close(self) -> None:
        """End what still runs and remove the directory."""
        for running in self.running:
            running.end()
        shutil.rmtree(self.tmp, ignore_errors=True)

    # Commands.

    def start(self, *argv: str, **how: Unpack[How]) -> Running:
        """Start `argv` in the background."""
        how["env"] = {**self.env, **how.get("env", {})}
        if "signals" in how or "ignored" in how or "closed" in how:
            options = (how.get("signals"), how.get("ignored"), how.get("closed"))
            before = [sys.executable, "-c", LAUNCH, *(o or "" for o in options)]
        else:
            before = []
        into = self.tmp / "runs" / str(next(self.count))
        running = Running([*before, *argv], into, how)
        self.running.append(running)
        return running

    def call(self, *argv: str, **how: Unpack[How]) -> Run:
        """Run `argv` to its end."""
        return self.start(*argv, **how).wait()

    def start_hook(self, *args: str, **how: Unpack[How]) -> Running:
        """Start the hook in the background."""
        return self.start(*command(args, how.get("preamble", "")), **how)

    def hook(self, *args: str, **how: Unpack[How]) -> Run:
        """Run the hook to its end."""
        return self.start_hook(*args, **how).wait()

    def says(self, code: int, pattern: str, *args: str, **how: Unpack[How]) -> Run:
        """Run the hook, which must exit `code` with a line matching `pattern`."""
        done = self.hook(*args, **how)
        self.assertEqual(done.code, code, done.text)
        self.matches(done.text, pattern)
        return done

    def stop(self, code: int, pattern: str = "", **how: Unpack[How]) -> Run:
        """Run the stop hook as `says` does."""
        return self.says(code, pattern, "stop", **how)

    def check(self, code: int, pattern: str = "", **how: Unpack[How]) -> Run:
        """Run `check` as `says` does."""
        return self.says(code, pattern, "check", **how)

    def reviewed(self) -> None:
        """Record a clean review of the current files."""
        self.hook("reviewed")

    def tool(self, code: int, pattern: str, name: str, given: object) -> Run:
        """Run the tool hook on a call of tool `name` with input `given`, as `says`."""
        call = {
            "session_id": "s",
            "hook_event_name": "PreToolUse",
            "tool_name": name,
            "tool_input": given,
        }
        return self.says(code, pattern, "tool", stdin=compact(call))

    def bash(self, code: int, pattern: str, line: str) -> Run:
        """Run the tool hook on a Bash call of `line`, as `says`."""
        return self.tool(code, pattern, "Bash", {"command": line})

    def git(self, *args: str, cwd: pathlib.Path | None = None) -> str:
        """Run git, by default in `proj`, which must pass; return what it prints."""
        done = self.call("git", *IDENTITY, *args, cwd=cwd or self.proj)
        self.assertEqual(done.code, 0, f"git {args}: {done.err}")
        return done.out.removesuffix("\n")

    # Files.

    def write(self, path: pathlib.Path | str, text: str, *, add: bool = False) -> None:
        """Write `text` to `path`, from `proj`, making its directory."""
        path = self.proj / path
        path.parent.mkdir(parents=True, exist_ok=True)
        data = text.encode("utf-8", "surrogateescape")
        with path.open("ab" if add else "wb") as file:
            file.write(data)

    def append(self, path: pathlib.Path | str, text: str) -> None:
        """Append `text` to `path`, from `proj`."""
        self.write(path, text, add=True)

    def script(self, path: pathlib.Path, text: str) -> None:
        """Write the executable `path`.

        In a process of its own: with the file open here, another case's process started
        at that moment would hold it open too, and running it fails with ETXTBSY.
        """
        path.parent.mkdir(parents=True, exist_ok=True)
        line = 'cat >"$1" && chmod +x "$1"'
        done = self.call("sh", "-c", line, "sh", str(path), stdin=text)
        self.assertEqual(done.code, 0, done.err)

    def typecheck(self, status: int) -> None:
        """Write a type-check of the mods that exits `status`."""
        self.write(".claude/mods/typecheck.py", f"raise SystemExit({status})\n")

    def recorded(self) -> list[str]:
        """Return the lines of `results` but its tree."""
        found = lines(read(self.results))
        return [line for line in found if not line.startswith("tree ")]

    # Assertions.

    def equal(self, got: object, want: object) -> None:
        """Assert equality; mypy takes a list literal here, not in assertEqual."""
        self.assertEqual(got, want)

    def matches(self, text: str, pattern: str) -> None:
        """Assert that a line of `text` matches `pattern`."""
        self.assertRegex(text, re.compile(pattern, re.MULTILINE))

    def lacks(self, text: str, pattern: str) -> None:
        """Assert that no line of `text` matches `pattern`."""
        self.assertNotRegex(text, re.compile(pattern, re.MULTILINE))

    def has_lines(self, path: pathlib.Path, count: int) -> None:
        """Assert that `path` has `count` lines; one that is absent has none."""
        text = read(path) if path.exists() else ""
        self.assertEqual(text.count("\n"), count, f"{path}: {text}")

    def until(self, done: Callable[[], bool], what: str, seconds: float = 60) -> None:
        """Wait until `done`; fail naming `what` after `seconds`."""
        end = time.monotonic() + seconds
        while not done():
            self.assertLess(time.monotonic(), end, f"not within {seconds} s: {what}")
            time.sleep(0.05)

    def until_file(self, path: pathlib.Path, seconds: float = 60) -> None:
        """Wait until `path` exists."""
        self.until(path.exists, str(path), seconds)

    def only(self, *programs: str) -> dict[str, str]:
        """Return the variable PATH that names a new directory of `programs` alone."""
        path = pathlib.Path(tempfile.mkdtemp(dir=self.tmp))
        for program in programs:
            (path / program).symlink_to(shutil.which(program) or program)
        return {"PATH": str(path)}

    # Repositories.

    def reset(self, state: str | None = None) -> None:
        """Make `proj` anew, with that state file if given, and drop gh's files."""
        for path in self.tmp.glob("gh.*"):
            path.unlink()
        if self.proj.exists():
            shutil.rmtree(self.proj)
        shutil.copytree(BASE / "fresh", self.proj, symlinks=True)
        if state is not None:
            self.write(self.state, state)

    def commit(self, message: str) -> None:
        """Commit every file."""
        self.git("add", "-A")
        self.git("commit", "-qm", message)

    def gh_says(self, out: str, code: int, err: str) -> None:
        """Set what gh does from now on."""
        self.write(self.tmp / "gh.out", out)
        self.write(self.tmp / "gh.code", f"{code}\n")
        self.write(self.tmp / "gh.err", err)

    def publish(self) -> None:
        """Push HEAD as origin's main and fetch it."""
        self.git("push", "-q", "origin", "HEAD:main")
        self.git("fetch", "-q", "origin", "main")

    def pr_base(self) -> None:
        """Start branch 81-x on an origin of the case's own.

        Its main holds README.md, core/tests/a.rs, tests/b.txt, an empty tests/e and a
        passing type-check.
        """
        self.reset(f"status: working\ncheck: true\npr: {URL}\ncomment: {URL}#c\n")
        self.typecheck(0)
        self.write("core/tests/a.rs", "a\nb\n")
        self.write("tests/b.txt", "a\nb\n")
        self.write("tests/e", "")
        self.write("README.md", "base\n")
        self.commit("base")
        origin = self.tmp / "pr.git"
        for path in (origin, self.tmp / "other"):
            shutil.rmtree(path, ignore_errors=True)
        self.git("init", "-q", "--bare", "-b", "main", str(origin), cwd=self.tmp)
        self.git("remote", "set-url", "origin", str(origin))
        self.publish()
        self.git("checkout", "-q", "-b", "81-x")

    def pr_ready(self) -> str:
        """Make the branch ready to merge; return its head.

        Commit and push it, run the checks, record a clean review, and give its head
        green CI, a clean body and a safe verdict.
        """
        self.commit("change-subject")
        self.git("push", "-q", "-u", "origin", "81-x")
        self.hook("check")
        self.reviewed()
        head = self.git("rev-parse", "HEAD")
        self.write(self.tmp / "gh.head", f"{head}\n")
        checks = "All checks pass pass https://example.test/runs/7\n"
        self.write(self.tmp / "gh.checks", checks)
        self.write(self.tmp / "gh.labels", "feature\n")
        body = (
            "## Merge impact",
            "",
            "- **API:** none",
            "- **Dependencies:** none",
            "- **Decisions made by the build:** none",
            "- **Affects:** docs",
        )
        self.write(self.tmp / "gh.body", "".join(f"{line}\r\n" for line in body))
        self.append(self.state, f"verdict: safe {head} docs-only-reason\n")
        return head

    def main_changes(self, *names: str) -> None:
        """Append a line to each of the files on origin's main."""
        other = self.tmp / "other"
        shutil.rmtree(other, ignore_errors=True)
        origin = str(self.tmp / "pr.git")
        self.git("clone", "-q", "-b", "main", origin, str(other), cwd=self.tmp)
        for name in names:
            self.append(other / name, "main\n")
        self.git("commit", "-qam", "main", cwd=other)
        self.git("push", "-q", "origin", "main", cwd=other)

    def worktree(self) -> tuple[object, ...]:
        """Return index, status and every file but the build's own.

        Of each file its content and whether it is executable.
        """
        files: dict[str, tuple[bytes, bool]] = {}
        for top, names, found in os.walk(self.proj):
            here = pathlib.Path(top)
            kept = (n for n in names if here / n not in {self.proj / ".git", self.dir})
            names[:] = kept
            for path in (here / name for name in found):
                if not path.is_symlink():
                    executable = bool(path.stat().st_mode & 0o100)
                    files[str(path)] = (path.read_bytes(), executable)
        status = self.git("status", "--porcelain", "-uall")
        return self.git("ls-files", "-s"), status, files


IDENTITY = (
    *("-c", "user.name=t", "-c", "user.email=t@example.test"),
    *("-c", "commit.gpgsign=false"),
)

Body = Callable[[Fixture], None]


class Case(NamedTuple):
    """The names one body of steps passes or fails together."""

    names: tuple[str, ...]
    body: Body
    alone: bool


CASES: list[Case] = []


def case(*names: str, alone: bool = False) -> Callable[[Body], Body]:
    """Register the function under `names`; with `alone`, beside no other case."""

    def register(body: Body) -> Body:
        CASES.append(Case(names, body, alone))
        return body

    return register


def prepare() -> None:
    """Make what the cases share: gh and a repository on an origin of one commit."""
    fixture = Fixture()
    fixture.script(BASE / "gh", GH)
    origin = BASE / "origin.git"
    fresh = BASE / "fresh"
    (fresh / ".claude" / "build").mkdir(parents=True)
    fixture.git("init", "-q", "--bare", "-b", "main", str(origin), cwd=BASE)
    tree = fixture.git("mktree", cwd=origin)
    first = fixture.git("commit-tree", "-m", "init", tree, cwd=origin)
    fixture.git("update-ref", "refs/heads/main", first, cwd=origin)
    fixture.git("init", "-q", "-b", "main", cwd=fresh)
    fixture.write(fresh / ".gitignore", ".claude/build/\n")
    fixture.git("remote", "add", "origin", str(origin), cwd=fresh)
    fixture.git("fetch", "-q", "origin", "main", cwd=fresh)
    fixture.git("update-ref", "refs/heads/main", "origin/main", cwd=fresh)
    fixture.close()


def perform(body: Body, before: list[concurrent.futures.Future[None]]) -> None:
    """Run `body` on a fixture of its own once `before` have ended."""
    concurrent.futures.wait(before)
    fixture = Fixture()
    try:
        body(fixture)
    finally:
        fixture.close()


def judge(name: str, outcome: concurrent.futures.Future[None]) -> unittest.TestCase:
    """Return a test whose id is `name` and whose outcome is `outcome`."""

    def test() -> None:
        outcome.result()

    test.__name__ = name
    return unittest.FunctionTestCase(test)


def suite(patterns: list[str] | None) -> unittest.TestSuite:
    """Return a test per name that one of `patterns` (unittest's -k) matches.

    The cases run at the same time, as each has files of its own; those that measure
    time run after the others, one by one.
    """
    names = [name for case in CASES for name in case.names]
    twice = sorted({name for name in names if names.count(name) > 1})
    if twice:
        message = f"names used twice: {twice}"
        raise ValueError(message)
    prepare()
    tests = unittest.TestSuite()
    together = concurrent.futures.ThreadPoolExecutor(WORKERS)
    single = concurrent.futures.ThreadPoolExecutor(1)
    before: list[concurrent.futures.Future[None]] = []
    ordered = [c for c in CASES if not c.alone] + [c for c in CASES if c.alone]
    for item in ordered:
        chosen = [
            name
            for name in item.names
            if patterns is None or any(fnmatch.fnmatchcase(name, p) for p in patterns)
        ]
        if not chosen:
            continue
        pool = single if item.alone else together
        outcome = pool.submit(perform, item.body, list(before) if item.alone else [])
        if not item.alone:
            before.append(outcome)
        tests.addTests([judge(name, outcome) for name in chosen])
    return tests


WORKERS = os.cpu_count() or 1
