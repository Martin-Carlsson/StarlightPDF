"""Checks that a nightly may become a release; see Releases in CLAUDE.md.

Usage: release.py NIGHTLY VERSION, in a clone with main as origin/main and every
tag. Prints the nightly's commit. Fails unless NIGHTLY is a `nightly-YYYY-MM-DD`
tag on main; VERSION is `X.Y.Z`, the workspace version in that commit's
Cargo.toml, above every `vX.Y.Z` tag and not tagged itself; and the latest CI gate
check of that commit, read with `gh api`, passed.
"""

import datetime as dt
import json
import re
import subprocess
import sys
import tomllib
from typing import cast

# The CI workflow and its job that passes only when every check passed.
WORKFLOW = "ci.yml"
GATE = "All checks pass"
NIGHTLY = re.compile(r"nightly-([0-9]{4}-[0-9]{2}-[0-9]{2})")
# SemVer 2.0.0, clause 2: no leading zeros.
VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")


def git(*args: str) -> str | None:
    """Return git's output for `args`, or None if it fails."""
    done = subprocess.run(  # noqa: S603 arguments are this script's
        ["git", *args], capture_output=True, text=True, check=False
    )
    return None if done.returncode else done.stdout


def api(path: str, key: str) -> list[dict[str, object]]:
    """Return the `key` list of GitHub's answer to `path`, all of it, or fail."""
    done = subprocess.run(  # noqa: S603 arguments are this script's
        ["gh", "api", path], capture_output=True, text=True, check=False
    )
    if done.returncode:
        sys.exit(f"gh api {path}: {done.stderr}")
    try:
        answer: dict[str, object] = json.loads(done.stdout)
        items = cast("list[dict[str, object]]", answer[key])
        complete = answer["total_count"] == len(items)
    except (ValueError, KeyError, TypeError):
        sys.exit(f"gh api {path}: unexpected answer")
    if not complete:
        sys.exit(f"gh api {path}: more than one page")
    return items


def version(text: str) -> tuple[int, ...] | None:
    """Return the numbers of `X.Y.Z` `text`, or None."""
    found = VERSION.fullmatch(text)
    return tuple(map(int, found.groups())) if found else None


def commit(nightly: str) -> str:
    """Return the commit of tag `nightly` on main, or fail."""
    found = NIGHTLY.fullmatch(nightly)
    try:
        dt.date.fromisoformat(found[1] if found else "")
    except ValueError:
        sys.exit(f"{nightly!r} is not nightly-YYYY-MM-DD")
    sha = git("rev-parse", "-q", "--verify", f"refs/tags/{nightly}^{{commit}}")
    if not sha:
        sys.exit(f"no tag {nightly}")
    sha = sha.strip()
    if git("merge-base", "--is-ancestor", sha, "refs/remotes/origin/main") is None:
        sys.exit(f"{nightly} is not on main")
    return sha


def check_version(given: str, sha: str) -> None:
    """Fail unless `given` is a new version above every release and `sha`'s own."""
    numbers = version(given)
    if numbers is None:
        sys.exit(f"{given!r} is not X.Y.Z")
    tags = git("tag", "-l", "v*")
    if tags is None:
        sys.exit("cannot list the v tags")
    if f"v{given}" in tags.split():
        sys.exit(f"v{given} exists")
    for tag in tags.split():
        released = version(tag.removeprefix("v"))
        if released is not None and released >= numbers:
            sys.exit(f"{given} is not above {tag}")
    text = git("show", f"{sha}:Cargo.toml") or ""
    try:
        manifest: dict[str, dict[str, dict[str, object]]] = tomllib.loads(text)
        stated = manifest["workspace"]["package"]["version"]
    except (ValueError, KeyError, TypeError):
        stated = None
    if stated != given:
        sys.exit(f"Cargo.toml at {sha} states version {stated!r}, not {given!r}")


def check_ci(sha: str) -> None:
    """Fail unless the latest gate check of a nightly's CI run on `sha` passed."""
    repo = "repos/{owner}/{repo}"
    runs = api(
        f"{repo}/actions/workflows/{WORKFLOW}/runs?head_sha={sha}&per_page=100",
        "workflow_runs",
    )
    # A push's run checks nothing.
    nightly = [
        run for run in runs if run.get("event") in {"schedule", "workflow_dispatch"}
    ]
    suites = {run.get("check_suite_id") for run in nightly} - {None}
    checks = api(
        f"{repo}/commits/{sha}/check-runs?check_name={GATE.replace(' ', '%20')}"
        "&filter=all&per_page=100",
        "check_runs",
    )
    gates = [
        check
        for check in checks
        if check.get("name") == GATE
        and cast("dict[str, object]", check.get("check_suite", {})).get("id") in suites
    ]
    if not gates:
        sys.exit(f"no {WORKFLOW} run checked {sha}")
    ids = [cast("int", check["id"]) for check in gates]
    latest = gates[ids.index(max(ids))]
    if (latest.get("status"), latest.get("conclusion")) != ("completed", "success"):
        sys.exit(f"{WORKFLOW}'s latest {GATE!r} on {sha} did not pass")


def main() -> None:
    """Check the arguments and print the nightly's commit."""
    if len(sys.argv) != 3:  # noqa: PLR2004 - the script and its two arguments
        sys.exit("usage: release.py NIGHTLY VERSION")
    sha = commit(sys.argv[1])
    check_version(sys.argv[2], sha)
    check_ci(sha)
    sys.stdout.write(f"{sha}\n")


main()
