"""Runs `ci/release.py` in a small repository with a `gh` stub.

The stub answers for the nightly's commit only, from fixtures; no network.
"""

import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github" / "workflows"
ENV = {
    **os.environ,
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "a",
    "GIT_AUTHOR_EMAIL": "a@example.invalid",
    "GIT_AUTHOR_DATE": "2026-12-01T00:00:00Z",
    "GIT_COMMITTER_NAME": "a",
    "GIT_COMMITTER_EMAIL": "a@example.invalid",
    "GIT_COMMITTER_DATE": "2026-12-01T00:00:00Z",
}
GATE = "All checks pass"
PUSH = 3  # The suite of a push's run, in every test.
GH = """#!/bin/sh
[ "$1" = api ] || exit 1
case $2 in
  "repos/{owner}/{repo}/actions/workflows/ci.yml/runs?head_sha=${SHA}&"*)
    cat "${FAKE}/runs.json" ;;
  "repos/{owner}/{repo}/commits/${SHA}/check-runs?"*) cat "${FAKE}/checks.json" ;;
  *) exit 1 ;;
esac
"""
# As ci/pypi.py: records its arguments.
PYPI = """\
import pathlib
import sys

pathlib.Path("ran").write_text("\\n".join(sys.argv[1:]))
"""
VERSION = "1.2.0"
WHEELS = ("a.whl", "b.whl")
# Main: 1.1.0 released, then 1.2.0 nightly; a side branch nightly; a lower release.
REPO = """set -eu
git init -q -b main .
v() { printf '[workspace]\\n[workspace.package]\\nversion = "%s"\\n' "$1" >Cargo.toml; }
v 1.1.0
git add Cargo.toml
git commit -qm one
git tag nightly-2026-11-30
git tag v0.9.0
git tag v1.1.0
git tag v2
v 1.2.0
git commit -qam two
git tag nightly-2026-12-01
git update-ref refs/remotes/origin/main HEAD
git checkout -qb side
v 1.3.0
git commit -qam three
git tag nightly-2026-12-02
git tag nightly-2026-02-30
git checkout -q main
"""


def gate(
    check: int, suite: int, conclusion: str | None, name: str = GATE
) -> dict[str, object]:
    """Return check run `check` of `suite`."""
    status = "in_progress" if conclusion is None else "completed"
    return {
        "id": check,
        "name": name,
        "status": status,
        "conclusion": conclusion,
        "check_suite": {"id": suite},
    }


def run(
    nightly: str,
    version: str,
    checks: list[dict[str, object]],
    suites: tuple[int, ...] = (1,),
    tags: str = "",
) -> subprocess.CompletedProcess[str]:
    """Run ci/release.py with CI runs of `suites`, check runs `checks`, `tags` more."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        (base / "bin").mkdir()
        (base / "bin" / "gh").write_text(GH)
        (base / "bin" / "gh").chmod(0o755)
        repo = base / "repo"
        repo.mkdir()
        (base / "repo.sh").write_text(REPO + tags)
        subprocess.run(
            ["sh", "../repo.sh"], cwd=repo, env=ENV, check=True, capture_output=True
        )
        sha = subprocess.run(
            ["sh", "-c", 'exec git rev-parse "refs/tags/${NIGHTLY}^{commit}"'],
            cwd=repo,
            env={**ENV, "NIGHTLY": nightly},
            capture_output=True,
            text=True,
            check=False,
        ).stdout.strip()
        runs = [
            {"id": s, "check_suite_id": s, "event": event}
            for event, ids in (("schedule", suites), ("push", (PUSH,)))
            for s in ids
        ]
        answers: dict[str, dict[str, object]] = {
            "runs.json": {"total_count": len(runs), "workflow_runs": runs},
            "checks.json": {"total_count": len(checks), "check_runs": checks},
        }
        for name, answer in answers.items():
            (base / name).write_text(json.dumps(answer))
        done = subprocess.run(
            ["sh", "-c", 'exec "${PY}" -I "${SCRIPT}" "${NIGHTLY}" "${VERSION}"'],
            cwd=repo,
            env={
                **ENV,
                "PY": sys.executable,
                "SCRIPT": str(ROOT / "ci" / "release.py"),
                "NIGHTLY": nightly,
                "VERSION": version,
                "FAKE": tmp,
                "SHA": sha or "none",
                "PATH": f"{base / 'bin'}{os.pathsep}{ENV['PATH']}",
            },
            capture_output=True,
            text=True,
            check=False,
        )
        if not done.returncode and done.stdout != f"{sha}\n":
            msg = f"printed {done.stdout!r}, not the commit {sha}"
            raise AssertionError(msg)
        return done


GREEN = [gate(10, 1, "success")]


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


def job(name: str) -> str:
    """Return the lines of job `name` in release.yml."""
    owned = lines(WORKFLOWS / "release.yml")
    return "".join(f"{line}\n" for owner, line in owned if owner == name)


def needs(text: str) -> list[str]:
    """Return the jobs a job's `text` needs."""
    found = re.search(r"^    needs: \[?([^\]\n]*)\]?$", text, re.MULTILINE)
    listed: str = found[1] if found else ""
    return [need.strip() for need in listed.split(",") if need.strip()]


def downloaded() -> dict[str, str]:
    """Return what job `pypi` gives its download of artifacts."""
    download = re.search(
        r"uses: actions/download-artifact@[0-9a-f]{40} # v\S+\n"
        r" +with:\n((?: {10}\S.*\n)+)",
        job("pypi"),
    )
    if not download:
        msg = "job pypi downloads no artifact"
        raise AssertionError(msg)
    pairs: list[tuple[str, str]] = re.findall(
        r"^ +([\w-]+): (.*)$", download[1], re.MULTILINE
    )
    return {key: value.strip("'\"") for key, value in pairs}


def uploaded() -> list[str]:
    """Return what job `pypi` gives ci/pypi.py after a download of WHEELS and a file."""
    step = re.search(
        r"^      - name: Upload the wheels\n(?: {8}.*\n)*?"
        r"        run: \|\n((?: {10}.*\n|\n)+)",
        job("pypi"),
        re.MULTILINE,
    )
    if not step:
        msg = "job pypi has no `run: |` step to upload the wheels"
        raise AssertionError(msg)
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        (root / "ci").mkdir()
        (root / "ci/pypi.py").write_text(PYPI)
        wheels = root / downloaded().get("path", ".")
        wheels.mkdir(parents=True, exist_ok=True)
        for name in (*WHEELS, "c.txt"):
            (wheels / name).touch()
        (root / "step.py").write_text(textwrap.dedent(step[1]))
        subprocess.run(  # noqa: S603 arguments are this test's
            [sys.executable, str(root / "step.py")],
            cwd=root,
            env={**ENV, "VERSION": VERSION},
            check=True,
        )
        return (root / "ran").read_text().splitlines()


class Release(unittest.TestCase):
    """A green nightly on main with its manifest's new version passes."""

    def assert_fails(self, cases: dict[str, tuple[str, str]]) -> None:
        """Assert that each case's nightly and version fail on green CI."""
        for case, (nightly, version) in cases.items():
            with self.subTest(case):
                done = run(nightly, version, GREEN)
                self.assertNotEqual(done.returncode, 0, case)
                self.assertEqual(done.stdout, "")

    def test_passes(self) -> None:
        """The nightly's commit is printed."""
        self.assertEqual(run("nightly-2026-12-01", "1.2.0", GREEN).returncode, 0)

    def test_nightly(self) -> None:
        """The tag is `nightly-YYYY-MM-DD` (CLAUDE.md, Releases), exists, on main."""
        self.assert_fails(
            {
                "missing": ("nightly-2026-12-03", "1.2.0"),
                "not on main": ("nightly-2026-12-02", "1.3.0"),
                "no such date": ("nightly-2026-02-30", "1.3.0"),
                "short day": ("nightly-2026-12-1", "1.2.0"),
                "suffix": ("nightly-2026-12-01\n", "1.2.0"),
                "other tag": ("v1.1.0", "1.2.0"),
                "not a tag": ("main", "1.2.0"),
                "commit": ("HEAD", "1.2.0"),
            }
        )

    def test_version(self) -> None:
        """`X.Y.Z` (SemVer 2.0.0, clause 2), the manifest's, above every release."""
        self.assert_fails(
            {
                "not the manifest's": ("nightly-2026-12-01", "1.2.1"),
                "released": ("nightly-2026-11-30", "1.1.0"),
                "two numbers": ("nightly-2026-12-01", "1.2"),
                "leading zero": ("nightly-2026-12-01", "1.02.0"),
                "prefix": ("nightly-2026-12-01", "v1.2.0"),
                "pre-release": ("nightly-2026-12-01", "1.2.0-rc.1"),
                "non-ASCII digit": ("nightly-2026-12-01", "1.\u0662.0"),
            }
        )

    def test_version_above_every_release(self) -> None:
        """A release at or above the version fails it, whichever commit it tags."""
        for tag in ("v1.2.0", "v1.10.0", "v2.0.0"):
            with self.subTest(tag):
                tags = f"git tag {tag} v1.1.0\n"
                done = run("nightly-2026-12-01", "1.2.0", GREEN, tags=tags)
                self.assertNotEqual(done.returncode, 0)

    def test_ci(self) -> None:
        """The latest gate check of a CI run on the commit passed."""
        passing = {
            "a failed run, then a passing one": [
                gate(10, 1, "failure"),
                gate(11, 2, "success"),
            ],
            "another check failed later": [
                gate(10, 1, "success"),
                gate(11, 1, "failure", "Check core on ubuntu-26.04"),
            ],
        }
        failing = {
            "none": [],
            "failed": [gate(10, 1, "failure")],
            "cancelled": [gate(10, 1, "cancelled")],
            "running": [gate(10, 1, None)],
            "a passing run, then a failed one": [
                gate(11, 1, "success"),
                gate(12, 2, "failure"),
            ],
            "a passing run, then a running one": [
                gate(11, 1, "success"),
                gate(12, 2, None),
            ],
            "only another check passed": [
                gate(10, 1, "success", "Check core on ubuntu-26.04")
            ],
            "gate of another workflow": [gate(10, 9, "success")],
        }
        for case, checks in passing.items():
            with self.subTest(case):
                done = run("nightly-2026-12-01", "1.2.0", checks, (1, 2))
                self.assertEqual(done.returncode, 0, done.stderr)
        for case, checks in failing.items():
            with self.subTest(case):
                done = run("nightly-2026-12-01", "1.2.0", checks, (1, 2))
                self.assertNotEqual(done.returncode, 0)
        with self.subTest("no CI run"):
            done = run("nightly-2026-12-01", "1.2.0", GREEN, ())
            self.assertNotEqual(done.returncode, 0)

    def test_push_run(self) -> None:
        """A push's run, which checks nothing, neither passes nor fails a nightly."""
        later = [gate(10, 1, "success"), gate(11, PUSH, "skipped")]
        done = run("nightly-2026-12-01", "1.2.0", later)
        self.assertEqual(done.returncode, 0, done.stderr)
        only = [gate(10, PUSH, "success")]
        done = run("nightly-2026-12-01", "1.2.0", only, ())
        self.assertNotEqual(done.returncode, 0)

    def test_workflow(self) -> None:
        """release.yml builds wheels on CI's runners for python; ci.yml has the gate."""
        ci = (ROOT / ".github" / "workflows" / "ci.yml").read_text()
        release = (ROOT / ".github" / "workflows" / "release.yml").read_text()
        self.assertIn(f"    name: {GATE}\n", ci)
        pairs: list[tuple[str, str]] = re.findall(
            r'^ +"(linux|macos|windows)": "(\S+)",$', ci, re.MULTILINE
        )
        runners = dict(pairs)
        listed = subprocess.run(
            [sys.executable, "ci/check.py", "--list"],
            cwd=ROOT,
            capture_output=True,
            text=True,
            check=True,
        ).stdout
        python = next(
            line.split()[1:]
            for line in listed.splitlines()
            if line.startswith("python ")
        )
        matrix: list[str] = re.findall(r"^ +os: \[(.*)\]$", release, re.MULTILINE)
        want = [", ".join(runners[os] for os in python)]
        self.assertEqual(matrix, want)
        labels: list[str] = re.findall(r"runs-on: (\S+)$", release, re.MULTILINE)
        used, linux = set(labels), {runners["linux"]}
        self.assertEqual(used, linux)

    def test_publishes(self) -> None:
        """Job `pypi` runs ci/pypi.py on the version in environment `pypi`, no secret.

        docs.pypi.org/trusted-publishers: the publisher names workflow and
        environment; trusted publishing needs no stored token.
        """
        pypi = job("pypi")
        self.assertRegex(pypi, r"(?m)^    environment: (?:pypi|\n      name: pypi)$")
        self.assertRegex(pypi, r"(?m)^ +VERSION: \$\{\{ inputs\.version \}\}$")
        self.assertEqual(uploaded()[0], VERSION)
        self.assertNotIn("secrets", (WORKFLOWS / "release.yml").read_text())
        for workflow in WORKFLOWS.iterdir():
            with self.subTest(workflow.name):
                text = workflow.read_text()
                self.assertNotRegex(text, r"(?i)secrets\.\w*(?:pypi|twine)")

    def test_every_wheel(self) -> None:
        """Job `pypi` gets every system's wheel; the GitHub release waits for it."""
        self.assertIn("wheel", needs(job("pypi")))
        self.assertIn("pypi", needs(job("release")))
        given = downloaded()
        self.assertEqual(given.get("pattern"), "wheel-*")
        self.assertEqual(given.get("merge-multiple"), "true")
        wheels = pathlib.Path(given.get("path", "."))
        want = [VERSION, *(str(wheels / name) for name in WHEELS)]
        self.assertEqual(uploaded(), want)

    def test_identity_token(self) -> None:
        """Only job `pypi` of release.yml may request an OIDC identity token."""
        grants: list[tuple[str, str, str]] = []
        for workflow in sorted(WORKFLOWS.iterdir()):
            for owner, line in lines(workflow):
                self.assertNotIn("write-all", line, workflow.name)
                if "id-token" in line:
                    grants.append((workflow.name, owner, line.strip()))
        only = [("release.yml", "pypi", "id-token: write")]
        self.assertEqual(grants, only)


if __name__ == "__main__":
    unittest.main()
