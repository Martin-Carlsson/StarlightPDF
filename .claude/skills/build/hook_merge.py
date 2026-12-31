"""Merging the pull request if every condition holds: merge."""

import re
import subprocess
from typing import NamedTuple

from hook_assertions import SPACE, removed
from hook_run import ask, attempt, fetched, output, passes, tree
from hook_state import (
    BEHIND,
    MERGED,
    RESULTS,
    STATE,
    append,
    failing,
    lines,
    out,
    pull_request,
    split,
    stop,
    values,
    write,
)

BASE = "origin/main...HEAD"
TESTS = ":(glob)**/tests/**"
NAMED = (":(glob)**/*.test.*", ":(glob)**/test_*")
UNQUOTED = ("git", "-c", "core.quotePath=false", "diff")
# Refused: the gate, .claude/ but skills/NAME/SKILL.md and mods/ but typecheck.py,
# dependency files, tool configs, and quoted paths.
REFUSED = re.compile(
    r"CLAUDE\.md|(.*/)?Cargo\.lock|LICENSE|(\.github|supply-chain)/.*"
    r"|(.*/)?(\.?(clippy|ruff|rustfmt)|deny|rust-toolchain|\.cargo/config)\.toml"
    r"|ci/(setup\.py|tools/.*\.toml)|\.claude/mods/typecheck\.py|\".*"
    r"|website/(package\.json|pnpm-lock\.yaml|pnpm-workspace\.yaml|wrangler\.jsonc"
    r"|biome\.jsonc|CLAUDE\.md)"
    r"|bindings/(javascript/package\.json|python/requirements-dev\.txt)"
    r"|\.mcp\.json|\.gitignore|\.claude-plugin/marketplace\.json"
    r"|\.claude/(?!skills/[^/]+/SKILL\.md$|mods/).*",
    re.DOTALL,
)
JUDGED = re.compile(r"^(ci|LICENSES)/|\.toml$")
API = "- **API:**"
DEPENDENCIES = "- **Dependencies:** none"
DECISIONS = "- **Decisions made by the build:**"
THREADS = (
    "query($u: URI!, $endCursor: String) "
    "{ resource(url: $u) { ... on PullRequest {\n    reviewThreads(first: 100, "
    "after: $endCursor) { nodes { isResolved } "
    "pageInfo { hasNextPage endCursor } } } } }"
)


class View(NamedTuple):
    """The pull request; all empty if gh failed."""

    url: str
    head: str
    labels: list[str]
    body: list[str]

    def one(self, key: str) -> str:
        """Return the one distinct line of the body starting with KEY, if any."""
        found = {line for line in self.body if line.startswith(key)}
        return found.pop() if len(found) == 1 else ""


class Verdict(NamedTuple):
    """Whether a condition holds, and why."""

    holds: bool
    text: str


def merge() -> None:
    """Label and squash-merge the pull request if every condition holds.

    Else name each failed one, also in a comment on it, and exit 1.
    """
    url = pull_request()
    if not url:
        stop(f"no pr: line in {STATE}")
    if not fetched():
        stop("git fetch origin main failed; nothing merged")
    head = output("git", "rev-parse", "HEAD")
    write(MERGED, f"{head}\n")
    pull = view(url)
    paths = split(output(*UNQUOTED, "--name-only", "--no-renames", BASE))
    found = {
        "paths": allowed(paths),
        "tests": tests(pull.body),
        "threads": threads(url),
        "api and dependencies": api(pull),
        "decisions": decisions(pull),
        "ci": ci(url),
        "up to date": current(head, paths),
        "head": checked(head, pull.head),
        "verdict": safe(pull.head),
    }
    failed = report(found, holds=False)
    if failed:
        # A code block: an @name in a line notifies nobody.
        rows = split(failed.replace("\r", " "))
        items = "".join(f"\n    {row}" for row in rows)
        body = f"`hook.py merge` did not merge {head}:\n{items}"
        attempt("gh", "pr", "comment", url, "--body", body, quiet=True)
        stop(f"not merged\n{failed}".removesuffix("\n"))
    output("gh", "pr", "edit", url, "--add-label", "auto-merged")
    merged = subprocess.run(  # noqa: S603 arguments are the hook's
        ["gh", "pr", "merge", url, "--squash", "--match-head-commit", pull.head],
        check=False,
    )
    if merged.returncode:
        attempt("gh", "pr", "edit", url, "--remove-label", "auto-merged")
        stop("GitHub refused the merge; label removed")
    out(f"merged {url}\n{report(found, holds=True)}")


def report(found: dict[str, Verdict], *, holds: bool) -> str:
    """Return a line for each condition of FOUND that holds, or not."""
    return "".join(
        f"{name}: {verdict.text}".replace("\n", " ") + "\n"
        for name, verdict in found.items()
        if verdict.holds == holds
    )


def view(url: str) -> View:
    """Read the pull request URL."""
    status, text = attempt(
        "gh",
        *("pr", "view", url, "--json", "headRefOid,labels,body", "--jq"),
        '.headRefOid, (.labels[] | "label: \\(.name)"), "body:", .body',
    )
    if status or not text:
        return View(url, "", [], [])
    head, *rest = text.split("\n")
    start = rest.index("body:") if "body:" in rest else len(rest)
    labels = [line.removeprefix("label: ") for line in rest[:start]]
    body = "\n".join(rest[start + 1 :]).replace("\r", "").rstrip("\n")
    return View(url, head, labels, split(body))


def allowed(paths: list[str]) -> Verdict:
    """No path is refused."""
    if bad := [path for path in paths if REFUSED.fullmatch(path)]:
        return Verdict(holds=False, text="not allowed: " + "\n".join(bad))
    if judged := [path for path in paths if JUDGED.search(path)]:
        return Verdict(holds=True, text="left to the verdict: " + "\n".join(judged))
    return Verdict(holds=True, text="\n".join(paths))


def tests(body: list[str]) -> Verdict:
    """No test main has is deleted or loses a line BODY does not account for.

    BODY names each file losing lines and quotes each assertion line lost.
    """
    gone = output(
        *("git", "diff", "--name-only", "--no-renames", "--diff-filter=D"),
        *(BASE, "--", TESTS),
    )
    counted = output(
        *(*UNQUOTED, "--numstat", "--no-renames", "--diff-filter=a"),
        *(BASE, "--", TESTS, *NAMED),
    )
    counts = [line.split("\t") for line in split(counted)]
    less = [path for _, count, path, *_ in counts if count != "0"]
    unnamed = [path for path in less if path not in "\n".join(body)]
    diff = output(
        *(*UNQUOTED, "-U99999999", "--no-color", "--no-ext-diff", "--no-textconv"),
        *("--no-renames", "--diff-filter=a", "--src-prefix=a/", "--dst-prefix=b/"),
        *(BASE, "--", TESTS, *NAMED),
        ":(glob,exclude)tests/corpus/**",
        ":(glob,exclude)tests/corpus-generators/**",
    )
    quotes = {line.strip(SPACE) for line in body}
    asserts = removed(split(diff))
    unquoted = [f"{file}: {line}" for file, line in asserts if line not in quotes]
    quoted = [f"{file}: {line}" for file, line in asserts if line in quotes]
    if gone:
        return Verdict(holds=False, text=f"deleted or renamed: {gone}")
    if unnamed:
        text = "losing lines, unnamed in the body: " + "\n".join(unnamed)
        return Verdict(holds=False, text=text)
    if unquoted:
        text = "assertion lines removed or changed, unquoted in the body: "
        return Verdict(holds=False, text=text + "\n".join(unquoted))
    text = "no file under tests/ deleted or renamed"
    if less:
        text += "; losing lines: " + "\n".join(less)
    if quoted:
        text += "; quoted assertions: " + "\n".join(quoted)
    return Verdict(holds=True, text=text)


def threads(url: str) -> Verdict:
    """No review thread of the pull request URL is unresolved."""
    status, listed = attempt(
        *("gh", "api", "graphql", "--paginate", "-F", f"u={url}"),
        *("-f", f"query={THREADS}"),
        *("--jq", ".data.resource.reviewThreads.nodes[].isResolved"),
    )
    if status:
        return Verdict(holds=False, text="gh api graphql failed")
    if count := split(listed).count("false"):
        return Verdict(holds=False, text=f"{count} unresolved")
    return Verdict(holds=True, text="none unresolved")


def api(pull: View) -> Verdict:
    """PULL adds no dependency and its API line is the one its labels call for."""
    labels = "\n".join(pull.labels)
    # None without an api label, additive with api-additive alone, breaking, results
    # only with api-breaking alone.
    wanted = {
        (False, False): f"{API} none",
        (True, False): f"{API} additive",
        (False, True): f"{API} breaking, results only",
        (True, True): "",
    }["api-additive" in pull.labels, "api-breaking" in pull.labels]
    line = pull.one(API)
    # Text may follow, but none after none.
    agrees = wanted and (
        line == wanted or (line.startswith(wanted) and wanted != f"{API} none")
    )
    if not pull.head and not pull.body:
        return Verdict(holds=False, text="gh pr view failed")
    if "adds-dependency" in pull.labels:
        return Verdict(holds=False, text=f"labels: {labels}")
    if DEPENDENCIES not in pull.body:
        return Verdict(holds=False, text=f"body lacks '{DEPENDENCIES}'")
    if not agrees:
        text = (
            f"labels: {labels}; body: {line or 'no single API line'}; wanted: {wanted}"
        )
        return Verdict(holds=False, text=text)
    text = f"labels: {labels}; body: {line}, {DEPENDENCIES}"
    return Verdict(holds=True, text=text)


def decisions(pull: View) -> Verdict:
    """Judge whether PULL's body has a single line of decisions."""
    line = pull.one(DECISIONS)
    if not line:
        return Verdict(holds=False, text=f"body lacks a single '{DECISIONS}' line")
    if line == f"{DECISIONS} none":
        return Verdict(holds=True, text=f"body: {line}")
    return Verdict(holds=True, text=f"left to the verdict: {line}")


def ci(url: str) -> Verdict:
    """CI passes on the pull request URL, with no code scanning alert."""
    _, listed = attempt(
        *("gh", "pr", "checks", url, "--json", "name,bucket,link"),
        *("--jq", '.[] | "\\(.name) \\(.bucket) \\(.link)"'),
    )
    rows = [
        row
        for row in split(listed)
        if row.startswith(("All checks pass ", "CodeQL fail "))
    ]
    holds = bool(rows) and all(row.startswith("All checks pass pass ") for row in rows)
    return Verdict(holds, "\n".join(rows) or "no check named All checks pass")


def current(head: str, paths: list[str]) -> Verdict:
    """HEAD contains main, or main changed none of PATHS since.

    Else HEAD is recorded as behind.
    """
    short = output("git", "rev-parse", "--short=7", "HEAD")
    main = ask("git", "rev-parse", "--short=7", "origin/main")
    if passes("git", "merge-base", "--is-ancestor", "origin/main", "HEAD"):
        return Verdict(holds=True, text=f"head {short} contains main {main}")
    status, listed = attempt(
        *UNQUOTED, "--name-only", "--no-renames", "HEAD...origin/main"
    )
    both = [path for path in split(listed) if path in paths]
    if not status and not both:
        text = f"main {main} changed no file head {short} changes"
        return Verdict(holds=True, text=text)
    if head not in lines(BEHIND):
        append(BEHIND, f"{head}\n")
    text = f"head {short} lacks main {main}, which also changed: "
    return Verdict(holds=False, text=text + ("\n".join(both) or "git diff failed"))


def checked(head: str, pulled: str) -> Verdict:
    """Judge whether the checks passed on the files of HEAD.

    They are also those of the working tree and the pull request's head PULLED.
    """
    short = output("git", "rev-parse", "--short=7", "HEAD")
    files = output("git", "rev-parse", "HEAD^{tree}")
    why = ""
    if check := failing():
        why = f"check not passing: {check}"
    elif f"tree {files}" not in lines(RESULTS):
        why = "last check run was not on the files of the head commit"
    elif tree() != files:
        why = "uncommitted changes"
    elif head != pulled:
        why = f"local head {short} is not the pull request's head {pulled or 'unknown'}"
    return Verdict(not why, why or f"checks passed on the files of {short}")


def safe(head: str) -> Verdict:
    """Judge whether the last verdict is safe for HEAD, with a reason."""
    last = next(iter(values("verdict: ")[::-1]), "")
    prefix = f"safe {head} "
    if last.startswith(prefix) and last != prefix:
        return Verdict(holds=True, text=last.removeprefix(prefix))
    text = f"no safe verdict for {head or 'the head'}"
    return Verdict(holds=False, text=f"{text}; last: verdict: {last}" if last else text)
