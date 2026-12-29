"""The pull request's CI: ci."""

import os
import re
import sys
import time
from typing import NamedTuple, NoReturn

from hook_run import attempt, captured
from hook_state import STATE, out, pull_request, say, split, stop

AGGREGATOR = "All checks pass"
WORKFLOW = ".github/workflows/ci.yml"
POLL = 30


class Row(NamedTuple):
    """A check of the pull request."""

    bucket: str
    workflow: str
    name: str
    state: str
    link: str


class Checks(NamedTuple):
    """The pull request's checks but a code scanning alert.

    That is a failing check named CodeQL in no workflow.
    """

    rows: list[Row]
    # Whether no checks are reported.
    none: bool
    # gh's error, if it failed otherwise.
    error: str

    def has(self, *buckets: str) -> bool:
        """Whether a check is in one of BUCKETS."""
        return any(name in row.bucket for name in buckets for row in self.rows)


def checks(url: str) -> Checks:
    """Return the checks of the pull request URL."""
    status, listed, error = captured(
        "gh",
        *("pr", "checks", url, "--json", "bucket,workflow,name,state,link", "--jq"),
        ".[] | [.bucket, .workflow, .name, .state, .link] | @tsv",
    )
    rows = [
        Row(*[*line.split("\t"), "", "", "", ""][:5])
        for line in split(listed)
        if not line.startswith("fail\t\tCodeQL\t") and line != "fail\t\tCodeQL"
    ]
    # gh also exits 1 for a failing check and 8 for a pending one.
    failed = status != 0 and not listed
    none = failed and "no checks reported" in error
    return Checks(
        rows, none, (error or f"gh exited {status}") if failed and not none else ""
    )


def ci() -> None:
    """Wait for the pull request's CI."""
    url = pull_request()
    if not url:
        stop(f"no pr: line in {STATE}")
    end = int(time.time()) + int(os.environ.get("CI_LIMIT") or 510)
    rerun: set[str] = set()
    while True:
        found = checks(url)
        error = found.error
        if error:
            say(f"build: gh failed, retrying: {error}")
        elif not found.none:
            if bad := failures(found.rows, rerun):
                error = retry(bad, rerun)
            elif not found.has("fail", "cancel", "pending"):
                out("green\n")
                return
        left = end - int(time.time())
        if left <= 0:
            if found.none:
                out("green\n")
                return
            out(f"pending{f'; last gh error: {error}' if error else ''}\n")
            sys.exit(1)
        time.sleep(min(left, POLL))


def failures(rows: list[Row], rerun: set[str]) -> list[Row]:
    """Return the failed or cancelled ROWS but those of jobs just RERUN.

    The aggregator counts only if no other failed.
    """
    bad = [row for row in rows if row.bucket in ("fail", "cancel")]
    jobs = [row for row in bad if row.name != AGGREGATOR]
    if jobs:
        return [row for row in jobs if row.link not in rerun]
    return bad[-1:]


def retry(bad: list[Row], rerun: set[str]) -> str:
    """Rerun BAD if a completed first attempt's cancelled jobs; return gh's error.

    The jobs rerun are recorded in RERUN. Else prints BAD and exits, unless the run goes
    on.
    """
    run = cancelled(bad)
    if not run:
        fail(bad)
    status, attempted = attempt(
        "gh",
        *("api", f"repos/{{owner}}/{{repo}}/actions/runs/{run}"),
        *("--jq", '"\\(.run_attempt) \\(.status) \\(.path)"'),
        quiet=True,
    )
    if attempted == f"1 completed {WORKFLOW}":
        if attempt("gh", "run", "rerun", run, "--failed")[0]:
            return f"gh run rerun {run} failed"
        rerun.clear()
        rerun.update(row.link for row in bad)
    elif " completed " in attempted or not (
        status or attempted.endswith(f" {WORKFLOW}")
    ):
        fail(bad)
    return f"gh api on run {run} failed" if status else ""


def cancelled(bad: list[Row]) -> str:
    """Return the run of BAD if all are cancelled jobs of one; else nothing."""
    links = [
        re.fullmatch(".*/actions/runs/(.*)/job/[0-9]+", row.link)
        if row.bucket == "cancel"
        else None
        for row in bad
    ]
    runs = {link[1] if link else "" for link in links}
    return runs.pop() if len(runs) == 1 else ""


def fail(bad: list[Row]) -> NoReturn:
    """Print the name and conclusion of each of BAD and exit 1.

    For an Actions job, also a command printing its log.
    """
    out("failed\n")
    for row in bad:
        job = re.fullmatch(".*/actions/runs/[0-9]+/job/([0-9]+)", row.link)
        log = (
            ": gh api --allow-escape-sequences "
            f"repos/{{owner}}/{{repo}}/actions/jobs/{job[1]}/logs"
            if job
            else ""
        )
        out(f"{row.name}: {row.state.lower().replace('_', ' ')}{log}\n")
    sys.exit(1)
