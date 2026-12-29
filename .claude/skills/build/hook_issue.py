"""Taking up an issue: start, ready and next."""

import os
import re
import sys
import time
from pathlib import Path
from typing import NoReturn

from hook_process import signals
from hook_run import ask, attempt, drop_copies, output, setup
from hook_state import (
    BEHIND,
    DIR,
    REVIEWED,
    UNNEEDED,
    hold,
    out,
    remove,
    say,
    split,
    stop,
    values,
)

SKILL = ".claude/skills/build/SKILL.md"
BUILDING = 'any(.labels[]; .name == "building")'
JOBS = 10


def start(issue: str) -> None:
    """Take up ISSUE, or go on with it if the state names it."""
    resume = any(value.startswith(f"{issue} ") for value in values("issue: "))
    if not resume:
        drop_copies()
    main = fetch()
    if blocked := blockers(issue):
        stop(f"#{issue} is blocked by open {' '.join(blocked)}")
    if building(issue) and not resume:
        stop(f"#{issue} is labelled building; another build may be working on it", 3)
    if not resume:
        refuse_changes()
        refuse_branches(issue)
        refuse_stale(main)
        switch(issue, main)
    begin()
    setup()


def ready() -> None:
    """Print the first issue that can be built."""
    for issue in candidates():
        if not blockers(issue):
            out(f"{issue}\n")
            return
    none()


def following() -> None:
    """Take up the first issue that can be built, one worktree at a time."""
    drop_copies()
    lock = f"{output('git', 'rev-parse', '--git-common-dir')}/build-next"
    signals.install()
    while not hold(lock):
        time.sleep(1)
        signals.leave()
    try:
        issue = take()
    finally:
        remove(lock)
    signals.release()
    setup()
    out(f"{issue}\n")


def take() -> str:
    """Switch to a new branch for the first issue that can be built and label it."""
    main = fetch()
    refuse_changes()
    refuse_stale(main)
    for issue in candidates():
        # The list may lag behind a label just set.
        if blockers(issue) or building(issue):
            continue
        refuse_branches(issue)
        switch(issue, main)
        output("gh", "issue", "edit", issue, "--add-label", "building")
        begin()
        return issue
    return none()


def none() -> NoReturn:
    """Exit 1 as no issue can be built."""
    stop("no open build-ready issue is unblocked and not building")


def begin() -> None:
    """Drop what an earlier build recorded and print main's CI."""
    remove(BEHIND, UNNEEDED, REVIEWED)
    Path(DIR).mkdir(parents=True, exist_ok=True)
    main_ci()


def candidates() -> list[str]:
    """My open build-ready issues not building, lowest first."""
    listed = output(
        "gh",
        *("issue", "list", "--label", "build-ready", "--author", "@me"),
        *("--limit", "1000", "--json", "number,labels"),
        *("--jq", f'.[] | "\\(.number) \\({BUILDING})"'),
    )
    free = [line[:-6] for line in split(listed) if line.endswith(" false")]
    return sorted(free, key=int)


def building(issue: str) -> bool:
    """Whether ISSUE is labelled building."""
    return (
        output("gh", "issue", "view", issue, "--json", "labels", "--jq", BUILDING)
        == "true"
    )


def blockers(issue: str) -> list[str]:
    """List the open issues blocking ISSUE, as #N."""
    listed = output(
        "gh",
        *("api", "--paginate"),
        f"repos/{{owner}}/{{repo}}/issues/{issue}/dependencies/blocked_by",
        *("--jq", '.[] | "\\(.number) \\(.state)"'),
    )
    found = [re.fullmatch("([0-9]*) open", line) for line in split(listed)]
    return [f"#{match[1]}" for match in found if match]


def main_ci() -> None:
    """Print main's latest completed CI run on stderr unless it succeeded.

    Conclusion, URL, origin/main's commits after its commit and up to JOBS failed jobs.
    """
    run = ask(
        "gh",
        "api",
        "repos/{owner}/{repo}/actions/workflows/ci.yml/runs"
        "?branch=main&status=completed&per_page=1",
        "--jq",
        '.workflow_runs[] | "\\(.conclusion) \\(.id) \\(.head_sha) \\(.html_url)"',
    )
    if not run or run.startswith("success "):
        return
    conclusion, number, commit, url = run.split("\n")[0].split(" ", 3)
    status, after = attempt(
        "git", "rev-list", "--count", f"{commit}..origin/main", quiet=True
    )
    say(
        f"build: main's latest CI: {conclusion} {url}; origin/main has "
        f"{'unknown' if status else after} commits after its commit; the build goes on"
    )
    _, listed = attempt(
        "gh",
        *("api", "--paginate"),
        f"repos/{{owner}}/{{repo}}/actions/runs/{number}/jobs?filter=latest&per_page=100",
        "--jq",
        '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped" and '
        '.conclusion != "neutral") | .name',
        quiet=True,
    )
    jobs = split(listed)
    for job in jobs[:JOBS]:
        say(f"build: failed: {job}")
    if len(jobs) > JOBS:
        say(f"build: and {len(jobs) - JOBS} more")


def fetch() -> str:
    """Fetch origin's main and return its commit."""
    output("git", "fetch", "-q", "origin", "main", data="")
    return output("git", "rev-parse", "--verify", "origin/main")


def refuse_changes() -> None:
    """Exit 1 naming tracked files changed."""
    changed = output("git", "status", "--porcelain", "--untracked-files=no")
    if changed:
        stop(f"tracked files changed:\n{changed}")


def refuse_branches(issue: str) -> None:
    """Exit 1 naming ISSUE's local and origin branches, those starting ISSUE-."""
    local = split(
        output("git", "for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads")
    )
    origin = [
        re.sub("^refs/heads/", "origin/", line.split("\t")[1])
        for line in split(output("git", "ls-remote", "--heads", "origin"))
    ]
    found = [
        name
        for name in [*local, *origin]
        if name.startswith((f"{issue}-", f"origin/{issue}-"))
    ]
    if found:
        stop(f"#{issue} has branches: {' '.join(found)}")


def refuse_stale(main: str) -> None:
    """Exit 1 at the commit MAIN, detached, if the build skill differs from its."""
    here = ask("git", "hash-object", SKILL)
    if here != ask("git", "rev-parse", "-q", "--verify", f"{main}:{SKILL}"):
        say(
            f"build: {SKILL} differs from origin/main's; "
            "switching to origin/main: run /build again there"
        )
        output("git", "switch", "-q", "--no-overwrite-ignore", "--detach", main)
        sys.exit(1)


def switch(issue: str, main: str) -> None:
    """Switch to a new branch for ISSUE at MAIN.

    N-<slug of its title>, at most 60 characters.
    """
    title = output("gh", "issue", "view", issue, "--json", "title", "--jq", ".title")
    # By byte, as only ASCII letters stay.
    slug = re.sub(rb"[^a-z0-9]+", b"-", os.fsencode(f"{issue}-{title}").lower())
    name = slug[:60].removesuffix(b"-").decode()
    output("git", "switch", "-q", "--no-overwrite-ignore", "-c", name, main)
