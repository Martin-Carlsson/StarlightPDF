"""Runs each workflow's check-out step with a `git` stub whose fetches hang or fail.

No network: the stub records its calls; a hanging fetch sleeps.
"""

import contextlib
import dataclasses
import os
import pathlib
import re
import signal
import subprocess
import sys
import tempfile
import textwrap
import time
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github" / "workflows"
LIMIT = 1  # FETCH_LIMIT the steps run with, in seconds.
FETCHES = 4
HANG = 20  # A hanging fetch's seconds, far past LIMIT.
MARGIN = 3  # Seconds for all but the fetches.
STEP, KEY = 6, 8  # Indents of a step and of its keys.
URL = "https://example.invalid/o/r"
GITHUB_SHA = "1" * 40
SHA = "2" * 40
ERROR = "fatal: unable to access stub: Connection timed out"
# What each step fetches and checks out, by workflow and job.
CHECKOUTS = {
    ("ci.yml", "changes"): (GITHUB_SHA, "FETCH_HEAD"),
    ("ci.yml", "check"): (GITHUB_SHA, "FETCH_HEAD"),
    ("ci.yml", "package"): (GITHUB_SHA, "FETCH_HEAD"),
    ("ci.yml", "browser"): (GITHUB_SHA, "FETCH_HEAD"),
    ("ci.yml", "wheel"): (GITHUB_SHA, "FETCH_HEAD"),
    ("ci.yml", "python"): (GITHUB_SHA, "FETCH_HEAD"),
    ("ci.yml", "ci"): (GITHUB_SHA, "FETCH_HEAD"),
    ("ci.yml", "deploy"): (GITHUB_SHA, "FETCH_HEAD"),
    ("release.yml", "check"): (GITHUB_SHA, GITHUB_SHA),
    ("release.yml", "wheel"): (SHA, "FETCH_HEAD"),
    ("release.yml", "npm"): (SHA, "FETCH_HEAD"),
    ("release.yml", "pypi"): (GITHUB_SHA, GITHUB_SHA),
}
# Records each call, arguments ended by US; the Nth fetch does word N of STUB_FETCHES.
GIT = f"""#!/bin/sh
{{ printf '%s\\037' "$@"; echo; }} >>"${{STUB_DIR}}/calls"
while [ "$1" = -c ] || [ "$1" = -C ]; do shift 2; done
case $1 in
  init) mkdir -p .git ;;
  config | checkout) ;;
  fetch)
    echo >>"${{STUB_DIR}}/fetched"
    n=$(wc -l <"${{STUB_DIR}}/fetched")
    how=$(printf '%s\\n' ${{STUB_FETCHES}} | sed -n "$((n))p")
    if ls .git/*.lock >/dev/null 2>&1; then
      echo "fatal: Unable to create '.git/shallow.lock': File exists." >&2
      exit 128
    fi
    case ${{how}} in
      ok) ;;
      hang)
        mkdir -p .git
        : >.git/shallow.lock
        echo $$ >>"${{STUB_DIR}}/hung"
        exec sleep {HANG} </dev/null >/dev/null 2>&1
        ;;
      *)
        echo "{ERROR}" >&2
        exit 128
        ;;
    esac
    ;;
  *)
    echo "git stub: no $1" >&2
    exit 1
    ;;
esac
"""


@dataclasses.dataclass(frozen=True)
class Step:
    """A check-out step: its workflow, job and `run:` script."""

    workflow: str
    job: str
    script: str


@dataclasses.dataclass(frozen=True)
class Run:
    """A step's run: exit status (None: ran past the deadline), time, git calls."""

    status: int | None
    seconds: float
    output: str
    calls: list[list[str]]
    hung: int
    alive: list[int]

    def called(self, command: str) -> list[list[str]]:
        """Return the calls of git `command`."""
        return [call for call in self.calls if call[:1] == [command]]


def lines(workflow: pathlib.Path) -> list[tuple[str, str]]:
    """Return each line of `workflow` with its job's id, or "" outside jobs."""
    owned: list[tuple[str, str]] = []
    job, in_jobs = "", False
    for line in workflow.read_text().splitlines():
        if line[:1] not in {"", " ", "#"}:
            job, in_jobs = "", line == "jobs:"
        elif in_jobs and (header := re.fullmatch(r"  ([\w-]+):", line)):
            job = header[1]
        owned.append((job, line))
    return owned


def indent(line: str) -> int:
    """Return the spaces `line` starts with."""
    return len(line) - len(line.lstrip(" "))


def steps() -> list[Step]:
    """Return every step named `Check out` in ci.yml and release.yml."""
    found: list[Step] = []
    for workflow in ("ci.yml", "release.yml"):
        owned = lines(WORKFLOWS / workflow)
        for at, (job, line) in enumerate(owned):
            if not re.fullmatch(r"      - name: Check out(?: .*)?", line):
                continue
            body: list[str] = []
            in_run = False
            for _, after in owned[at + 1 :]:
                if after.strip() and indent(after) <= STEP:
                    break
                if in_run and (not after.strip() or indent(after) > KEY):
                    body.append(f"{after}\n")
                else:
                    in_run = after == "        run: |"
            found.append(Step(workflow, job, textwrap.dedent("".join(body))))
    return found


def end(group: int) -> None:
    """Kill what is left of process group `group`."""
    if sys.platform != "win32":
        with contextlib.suppress(ProcessLookupError, PermissionError):
            os.killpg(group, signal.SIGKILL)


def running(pid: int) -> bool:
    """Return whether process `pid` runs, a zombie not counted."""
    stat = subprocess.run(  # noqa: S603 arguments are this test's
        ["ps", "-o", "stat=", "-p", str(pid)],
        capture_output=True,
        text=True,
        check=False,
    ).stdout.strip()
    return bool(stat) and not stat.startswith("Z")


def run(step: Step, fetches: str) -> Run:
    """Run `step` as GitHub runs it, its fetches doing the words of `fetches`."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        stub = base / "stub"
        stub.mkdir()
        (stub / "git").write_text(GIT)
        (stub / "git").chmod(0o755)
        for name in ("calls", "fetched", "hung"):
            (stub / name).touch()
        work = base / "work"
        work.mkdir()
        (base / "step.py").write_text(step.script)
        env = {
            "PATH": f"{stub}{os.pathsep}{os.environ['PATH']}",
            "HOME": tmp,
            "STUB_DIR": str(stub),
            "STUB_FETCHES": fetches,
            "FETCH_LIMIT": str(LIMIT),
            "URL": URL,
            "GITHUB_SHA": GITHUB_SHA,
            "SHA": SHA,
        }
        start = time.monotonic()
        with subprocess.Popen(
            [sys.executable, "../step.py"],
            cwd=work,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            start_new_session=True,
        ) as process:
            status: int | None
            try:
                output, _ = process.communicate(timeout=FETCHES * LIMIT + MARGIN)
                status = process.returncode
            except subprocess.TimeoutExpired:
                end(process.pid)
                output, _ = process.communicate()
                status = None
        seconds = time.monotonic() - start
        hung = [int(pid) for pid in (stub / "hung").read_text().split()]
        alive = [pid for pid in hung if running(pid)]
        end(process.pid)
        calls = [
            line.split("\x1f")[:-1]
            for line in (stub / "calls").read_text().splitlines()
        ]
        for call in calls:
            while call[:1] in (["-c"], ["-C"]):
                del call[:2]
        return Run(status, seconds, output, calls, len(hung), alive)


class Checkout(unittest.TestCase):
    """A check-out step ends a hanging fetch and fetches again, at most 4 fetches."""

    def each(self, fetches: str) -> list[tuple[Step, Run]]:
        """Run every check-out step with `fetches`, at least seven steps."""
        found = steps()
        self.assertGreaterEqual(len(found), len(CHECKOUTS))
        for step in found:
            self.assertIn((step.workflow, step.job), CHECKOUTS, "add it to CHECKOUTS")
            self.assertTrue(step.script.strip(), f"{step}: no `run: |` script")
        return [(step, run(step, fetches)) for step in found]

    def assert_checked_out(self, step: Step, done: Run, fetches: int) -> None:
        """Assert `done` passed after `fetches` fetches of its commit, checked out."""
        sha, target = CHECKOUTS[step.workflow, step.job]
        self.assertEqual(done.status, 0, done.output)
        fetched = done.called("fetch")
        self.assertEqual(len(fetched), fetches, done.output)
        for call in fetched:
            self.assertIn(URL, call)
            self.assertIn(sha, call)
        checkout = ["checkout", "-q", "--detach", target]
        checkouts: list[list[str]] = [checkout]
        self.assertEqual(done.called("checkout"), checkouts)
        self.assertEqual(done.calls[-1], checkout, "checked out last")

    def test_hanging_fetch_is_ended_and_fetched_again(self) -> None:
        """Issue 295: a fetch running past FETCH_LIMIT is ended; the next succeeds.

        FETCH_LIMIT, in each workflow's top-level env, is at most 30 s.
        """
        for workflow in ("ci.yml", "release.yml"):
            with self.subTest(workflow):
                text = (WORKFLOWS / workflow).read_text()
                block = re.search(r"^env:\n((?:  .*\n)*)", text, re.MULTILINE)
                env = block[1] if block else ""
                value = re.search(r"^  FETCH_LIMIT: ([0-9]+)$", env, re.MULTILINE)
                self.assertIsNotNone(value, "no FETCH_LIMIT: SECONDS in its env")
                self.assertIn(int(value[1]) if value else 0, range(1, 31))
        for step, done in self.each("hang ok"):
            with self.subTest(step.workflow, job=step.job):
                self.assertLessEqual(done.seconds, 2 * LIMIT + MARGIN, done.output)
                self.assert_checked_out(step, done, 2)
                self.assertEqual(done.hung, 1)
                self.assertFalse(done.alive, "the hung fetch still runs")

    def test_failed_fetch_is_fetched_again(self) -> None:
        """Issue 295: a failed fetch is fetched again; one success is enough."""
        for fetches, count in (("fail fail fail ok", 4), ("ok", 1)):
            for step, done in self.each(fetches):
                with self.subTest(step.workflow, job=step.job, fetches=fetches):
                    self.assert_checked_out(step, done, count)

    def test_step_fails_when_every_fetch_fails(self) -> None:
        """Issue 295: after 4 failed or hung fetches the step fails, git's error shown.

        Within 4 limits: 150 s at FETCH_LIMIT 30.
        """
        for step, done in self.each("fail hang fail hang"):
            with self.subTest(step.workflow, job=step.job):
                self.assertNotIn(done.status, (0, None), done.output)
                self.assertEqual(len(done.called("fetch")), FETCHES, done.output)
                self.assertLessEqual(done.seconds, FETCHES * LIMIT + MARGIN)
                self.assertIn(ERROR, done.output)
                self.assertFalse(done.called("checkout"))
                self.assertFalse(done.alive, "a hung fetch still runs")


if __name__ == "__main__":
    unittest.main()
