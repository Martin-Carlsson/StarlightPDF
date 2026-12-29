"""The stop and subagent hooks and `ci`."""

import os
import pathlib
from collections.abc import Mapping

from hook_test_base import (
    COMMAND,
    URL,
    Fixture,
    How,
    Run,
    case,
    compact,
    lines,
    read,
)

PR = f"status: working\ncheck: true\npr: {URL}\n"
COMMENTED = f"{PR}comment: {URL}#c\n"
FAILING = "status: working\ncheck: false\n"


@case("no state allows stop")
def _(t: Fixture) -> None:
    t.reset()
    t.stop(0)


@case("blocked allows stop")
def _(t: Fixture) -> None:
    t.reset("status: blocked\ncheck: false\n")
    t.write(t.clock, "0\n")
    t.stop(0)
    t.assertTrue(t.state.is_file())
    t.assertFalse(t.clock.exists())


# Checks must have passed on the files as they are now.


@case("no checks refuses")
def _(t: Fixture) -> None:
    t.reset(f"status: working\npr: {URL}\n")
    t.stop(2, "no check")


@case("checks never run refuses")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.stop(2, r"hook\.py check")


@case("check: fails when a check fails", "failing check refuses")
def _(t: Fixture) -> None:
    t.reset(f"status: working\ncheck: true\ncheck: echo boom; false\npr: {URL}\n")
    t.check(1, "fail echo boom; false")
    t.stop(2, "not passing: echo boom; false")
    t.assertTrue(t.state.is_file())


@case("check: passes without a pr", "missing pr refuses")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    t.check(0, "pass true")
    t.reviewed()
    t.stop(2, "pr:")


@case("check: runs from the root")
def _(t: Fixture) -> None:
    t.reset(
        f"status: working\ncheck: test -f marker\npr: {URL}\ncomment: {URL}#c\n",
    )
    t.write("marker", "")
    t.check(0, "pass test -f marker")


# A check yields to interactive work.
@case("check: runs a check at a nice value above 0")
def _(t: Fixture) -> None:
    t.reset(
        "status: working\ncheck: python3 -c 'import os, sys; sys.exit(os.nice(0) <= 0)'"
        "\n",
    )
    t.check(0, "pass python3")


@case("check: passes", "files changed since the checks refuses")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.check(0, "pass true")
    t.write("file", "change\n")
    t.stop(2, "changed")


@case("check added since the run refuses")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.check(0, "pass true")
    t.append(t.state, "check: false\n")
    t.stop(2, "not passing: false")


# Then a clean review of the current files must be recorded, then the pull request.


@case("stop asks for the review")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    t.check(0, "pass true")
    t.stop(2, r"hook\.py reviewed")


@case("reviewed stop asks for the pull request")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    t.check(0, "pass true")
    t.stop(2, r"hook\.py reviewed")
    t.reviewed()
    done = t.stop(2, "pr:")
    t.lacks(done.text, r"hook\.py reviewed")


@case("review before a file change does not count")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    t.write("file", "a\n")
    t.git("add", "file")
    t.git("commit", "-qm", "file")
    t.check(0, "pass true")
    t.reviewed()
    t.write("file", "b\n")
    t.check(0, "pass true")
    t.stop(2, r"hook\.py reviewed")


# CI on the pull request must be green (gh pr checks buckets).


def checked(t: Fixture, state: str) -> None:
    """Start a build whose checks passed and whose review is recorded."""
    t.reset(state)
    t.check(0, "pass true")
    t.reviewed()


def refuses(t: Fixture, pattern: str) -> None:
    """Assert that the stop is refused and the build not recorded as done."""
    t.stop(2, pattern)
    t.assertFalse((t.dir / "done").exists())


@case("pending CI check refuses", "skipping CI check counts as green")
def _(t: Fixture) -> None:
    checked(t, COMMENTED)
    t.gh_says("pass\npending\n", 8, "")
    refuses(t, "pending")
    fields = "[.bucket, .workflow, .name, .state, .link]"
    query = (
        f"pr checks {URL} --json bucket,workflow,name,state,link"
        f" --jq .[] | {fields} | @tsv"
    )
    t.assertIn(query, lines(read(t.gh_log)))
    t.gh_says("pass\nskipping\n", 0, "")
    refuses(t, r"hook\.py merge")


@case("failing CI check refuses", "cancelled CI check refuses")
def _(t: Fixture) -> None:
    checked(t, PR)
    t.gh_says("pass\nfail\npending\n", 1, "")
    refuses(t, "failing")
    t.gh_says("pass\ncancel\n", 1, "")
    refuses(t, "failing")


@case("no CI checks counts as green")
def _(t: Fixture) -> None:
    checked(t, COMMENTED)
    t.gh_says("", 1, "no checks reported on the 'main' branch\n")
    refuses(t, r"hook\.py merge")


@case("other gh failure refuses")
def _(t: Fixture) -> None:
    checked(t, PR)
    t.gh_says("", 4, "gh: authentication required")
    refuses(t, ".")


@case("stop: without gh on PATH, refuses")
def _(t: Fixture) -> None:
    checked(t, PR)
    t.stop(2, "gh failed", env=t.only("git"))


@case("stop: without git on PATH, refuses")
def _(t: Fixture) -> None:
    checked(t, PR)
    t.stop(2, r"hook\.py check", env=t.only())
    # Nor can git name the root.
    how: How = {"env": t.only(), "unset": "CLAUDE_PROJECT_DIR", "cwd": t.proj}
    t.stop(2, r"hook\.py check", **how)


# A gh warning on stderr is never read as a bucket.
@case("gh warning on stderr counts as green")
def _(t: Fixture) -> None:
    checked(t, COMMENTED)
    t.gh_says("pass\n", 0, "warning: 1 check failed to load\n")
    refuses(t, r"hook\.py merge")


@case("pending CI names the wait command")
def _(t: Fixture) -> None:
    checked(t, COMMENTED)
    t.gh_says("pending\n", 8, "")
    t.stop(2, r"hook\.py ci")


# `ci` reads pr: from the state and the pull request's checks as stop does, polling
# until they are green or failed or its limit passes: CI_LIMIT seconds, by default 510.
# It prints green, failed or pending.

# Time passes only by sleep, its total in a file, so no case really waits.
CLOCK = """# clock: the hook reads time by time.time() and waits by time.sleep() alone
import pathlib, time
path = pathlib.Path({path!r})
def slept():
    return float(path.read_text()) if path.exists() else 0.0
def sleep(seconds):
    path.write_text(str(slept() + seconds))
time.sleep = sleep
time.time = lambda: 2_000_000_000 + slept()
"""


def ci(
    t: Fixture, limit: int | None = None, env: Mapping[str, str] | None = None
) -> tuple[Run, float]:
    """Run `ci`, with CI_LIMIT and `env` if given.

    Return how it ended and the seconds slept.
    """
    path = t.tmp / "slept"
    path.unlink(missing_ok=True)
    env = {**(env or {}), **({} if limit is None else {"CI_LIMIT": str(limit)})}
    done = t.hook("ci", env=env, preamble=CLOCK.format(path=str(path)))
    return done, float(read(path)) if path.exists() else 0


def waited(t: Fixture, slept: float, most: int) -> None:
    """Assert that `ci` slept, and at most `most` seconds."""
    t.assertGreater(slept, 0)
    t.assertLessEqual(slept, most)


@case("ci: green")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.gh_says("pass\n", 0, "")
    t.matches(ci(t)[0].out, r"\bgreen\b")


@case("ci: failed")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.gh_says("pass\nfail\n", 1, "")
    t.matches(ci(t)[0].out, r"\bfailed\b")


@case("ci: pending at the limit")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.gh_says("pending\n", 8, "")
    done, slept = ci(t, 30)
    t.matches(done.out, r"\bpending\b")
    waited(t, slept, 30)


@case("ci: default limit within 9 minutes")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.gh_says("pending\n", 8, "")
    done, slept = ci(t)
    t.matches(done.out, r"\bpending\b")
    waited(t, slept, 540)


@case("ci: retries a transient gh error")
def _(t: Fixture) -> None:
    t.reset(PR)
    error = "HTTP 502: Bad Gateway (https://api.github.com/graphql)\n"
    t.write(t.tmp / "gh.once", error)
    t.gh_says("pass\n", 0, "")
    t.matches(ci(t)[0].out, r"\bgreen\b")


@case("ci: without gh on PATH, retries until the limit")
def _(t: Fixture) -> None:
    t.reset(PR)
    done, slept = ci(t, 60, t.only())
    t.matches(done.out, r"\bpending\b.*\bgh\b")
    t.assertEqual(done.code, 1, done.text)
    t.assertEqual(slept, 60)


# Right after the pull request opens, CI may report no checks yet.
@case("ci: no checks reported is pending")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.write(t.tmp / "gh.once", "no checks reported on the '81-x' branch\n")
    t.gh_says("pending\n", 8, "")
    t.matches(ci(t, 30)[0].out, r"\bpending\b")


# None by the limit counts as green, as in stop.
@case("ci: no checks at the limit is green")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.gh_says("", 1, "no checks reported on the '81-x' branch\n")
    done, slept = ci(t, 30)
    t.matches(done.out, r"\bgreen\b")
    waited(t, slept, 30)


@case("ci: pending names the last gh error")
def _(t: Fixture) -> None:
    t.reset(PR)
    t.gh_says("", 4, "gh: authentication required")
    done, _ = ci(t, 30)
    t.matches(done.out, r"\bpending\b")
    t.matches(done.out, "authentication required")


def row(
    result: str,
    job: int,
    name: str,
    workflow: str = "Continuous integration",
    run: int = 100,
) -> str:
    """Return a pr checks row of job `job`; `result` is "BUCKET STATE"."""
    bucket, state = result.split()
    link = f"https://github.com/o/r/actions/runs/{run}/job/{job}"
    return f"{bucket}\t{workflow}\t{name}\t{state}\t{link}\n"


def job_line(t: Fixture, out: str, name: str, conclusion: str, job: int) -> None:
    """Assert that one line names the job, its conclusion and its log's command."""
    found = [line for line in lines(out) if name in line]
    t.assertEqual(len(found), 1, out)
    t.matches(found[0], rf"\b{conclusion}\b")
    path = f"repos/{{owner}}/{{repo}}/actions/jobs/{job}/logs"
    t.assertIn(f"gh api --allow-escape-sequences {path}", found[0])


def ci_ends(t: Fixture, limit: int, first: str, count: int) -> str:
    """Assert that `ci` prints `count` lines, `first` first; exit 0 is for green."""
    done, _ = ci(t, limit)
    t.assertEqual(done.code == 0, first == "green", done.text)
    found = lines(done.out)
    t.assertEqual((found[0], len(found)), (first, count), done.text)
    return done.out


# "All checks pass" is a failed job only when it fails alone.
@case("ci: failed names each failed job with its conclusion and log command")
def _(t: Fixture) -> None:
    t.reset(PR)
    alert = "https://github.com/o/r/security/code-scanning/3"
    rows = [
        row("pass SUCCESS", 9200, "Changes"),
        row("fail FAILURE", 9201, "Check core on ubuntu-26.04"),
        row("cancel CANCELLED", 9202, "Check fuzz-structure on macos-26"),
        row("fail TIMED_OUT", 9203, "Check javascript-worker on windows-2025"),
        row("pending IN_PROGRESS", 9204, "Check python on ubuntu-26.04"),
        row("fail FAILURE", 9205, "All checks pass"),
        f"fail\t\tCodeQL\tFAILURE\t{alert}\n",
    ]
    t.gh_says("".join(rows), 1, "")
    out = ci_ends(t, 30, "failed", 4)
    job_line(t, out, "Check core on ubuntu-26.04", "failure", 9201)
    job_line(t, out, "Check fuzz-structure on macos-26", "cancelled", 9202)
    job_line(t, out, "Check javascript-worker on windows-2025", "timed out", 9203)
    t.lacks(out, "All checks pass|CodeQL")
    t.lacks(read(t.gh_log), "^run rerun ")
    t.reset(PR)
    rows = [
        row("pass SUCCESS", 9200, "Changes"),
        row("fail FAILURE", 9205, "All checks pass"),
    ]
    t.gh_says("".join(rows), 1, "")
    out = ci_ends(t, 30, "failed", 2)
    job_line(t, out, "All checks pass", "failure", 9205)


# A completed first attempt of ci.yml whose only jobs not passing were cancelled is
# rerun once; its rows still listing the jobs rerun are pending.
CANCELLED = (
    row("pass SUCCESS", 9200, "Changes")
    + row("cancel CANCELLED", 9202, "Check fuzz-structure on macos-26")
    + row("fail FAILURE", 9205, "All checks pass")
)
RERUN_PASSES = (
    row("pass SUCCESS", 9300, "Changes")
    + row("pass SUCCESS", 9302, "Check fuzz-structure on macos-26")
    + row("pass SUCCESS", 9305, "All checks pass")
)
RERUN_CANCELLED = (
    row("pass SUCCESS", 9300, "Changes")
    + row("cancel CANCELLED", 9302, "Check fuzz-structure on macos-26")
    + row("fail FAILURE", 9305, "All checks pass")
)
FIRST = "1 completed .github/workflows/ci.yml"


def cancelled(t: Fixture, rows: str = CANCELLED, run: str = FIRST) -> None:
    """Start a build whose CI has those rows, of that run."""
    t.reset(PR)
    t.gh_says(rows, 1, "")
    t.write(t.tmp / "gh.run", f"{run}\n")


def reruns_are(t: Fixture, count: int) -> None:
    """Assert that gh was asked for `count` reruns, each of run 100's failed jobs."""
    calls = [line for line in lines(read(t.gh_log)) if line.startswith("run rerun ")]
    t.equal(calls, ["run rerun 100 --failed"] * count)


@case("ci: reruns cancelled jobs once")
def _(t: Fixture) -> None:
    cancelled(t)
    t.write(t.tmp / "gh.rerun", RERUN_PASSES)
    ci_ends(t, 300, "green", 1)
    reruns_are(t, 1)
    cancelled(t)
    t.write(t.tmp / "gh.rerun", RERUN_CANCELLED)
    out = ci_ends(t, 300, "failed", 2)
    job_line(t, out, "Check fuzz-structure on macos-26", "cancelled", 9302)
    reruns_are(t, 1)
    # A transient gh error on the run query, then on the rerun: retried on the next
    # poll.
    for when, count in (("actions/runs/100", 1), ("run rerun", 2)):
        cancelled(t)
        t.write(t.tmp / "gh.rerun", RERUN_PASSES)
        t.write(t.tmp / "gh.when", f"{when}\n")
        t.write(t.tmp / "gh.once", "HTTP 502: Bad Gateway\n")
        ci_ends(t, 300, "green", 1)
        reruns_are(t, count)
    # A rerun failing until the limit: pending naming its run.
    cancelled(t)
    t.write(t.tmp / "gh.rerun.fail", "")
    done, _ = ci(t, 30)
    t.assertRegex(lines(done.out)[0], "^pending.*100")
    t.assertEqual(done.code, 1)
    not_rerun(t)


def not_rerun(t: Fixture) -> None:
    """Assert that a run CI's cancelling did not end is not rerun."""
    # Rerun before, a failed job beside, another workflow: failed at once.
    beside = CANCELLED + row("fail FAILURE", 9201, "Check core on ubuntu-26.04")
    analyze = row("cancel CANCELLED", 9702, "Analyze (rust)", "CodeQL", 700)
    for rows, run in (
        (CANCELLED, "2 completed .github/workflows/ci.yml"),
        (beside, FIRST),
        (
            row("pass SUCCESS", 9200, "Changes") + analyze,
            "1 completed .github/workflows/codeql.yml",
        ),
    ):
        cancelled(t, rows, run)
        done, slept = ci(t, 30)
        t.assertEqual((lines(done.out)[0], slept), ("failed", 0), run)
        reruns_are(t, 0)
    # A run not completed: waits.
    cancelled(t, run="1 in_progress .github/workflows/ci.yml")
    done, slept = ci(t, 30)
    t.assertRegex(done.out, "^pending")
    waited(t, slept, 30)
    reruns_are(t, 0)


# The ideas and retro comment must be recorded once CI is green.


@case(
    "pending CI without a comment refuses for CI first",
    "green CI without a comment refuses",
    "green CI with a comment asks for the merge",
)
def _(t: Fixture) -> None:
    checked(t, PR)
    t.gh_says("pending\n", 8, "")
    t.stop(2, "pending")
    t.gh_says("pass\n", 0, "")
    refuses(t, "comment:")
    t.append(t.state, f"comment: {URL}#c\n")
    refuses(t, r"hook\.py merge")


@case("missing pr refuses without asking gh")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    t.check(0, "pass true")
    t.reviewed()
    t.stop(2, "pr:")
    t.assertFalse(t.gh_log.exists())


# While subagents run: the Stop hook input lists background_tasks.


def given(session: str, *tasks: object, transcript: pathlib.Path | None = None) -> str:
    """Return a Stop hook's input; a task that is a string is a subagent's status."""
    entries = [
        {"id": "a", "type": "subagent", "status": task}
        if isinstance(task, str)
        else task
        for task in tasks
    ]
    path = {} if transcript is None else {"transcript_path": str(transcript)}
    call = {
        "hook_event_name": "Stop",
        "session_id": session,
        **path,
        "stop_hook_active": False,
        "background_tasks": entries,
    }
    return compact(call)


@case("stop passes while a subagent runs")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.write(t.refusals, "3\n")
    # Field order and whitespace vary.
    t.stop(
        0,
        stdin='{ "background_tasks": [ { "status": "running", "type": "subagent",'
        ' "id": "x" } ], "session_id": "s" }',
    )
    t.assertEqual(read(t.refusals), "3\n")
    t.stop(2, stdin=given("s", {"id": "b", "type": "shell", "status": "running"}))
    # A brace inside a string is not the end of the entry.
    task = {
        "id": "c",
        "type": "subagent",
        "description": "fix {x}",
        "status": "running",
    }
    t.stop(0, stdin=given("s", task))
    # A string ending in a keyword after an escaped quote does not mispair quotes.
    t.stop(
        0,
        stdin=r'{"last_assistant_message":"he said \"type",'
        '"background_tasks":[{"type":"subagent","status":"running"}],'
        '"session_id":"s"}',
    )


@case("stop refused only once every subagent ends")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.stop(0, stdin=given("s", "completed", "running"))
    t.stop(0, stdin=given("s", "completed", "pending"))
    t.stop(2, stdin=given("s", "completed", "failed", "killed"))


# The hook keeps nothing between stops.
@case("subagent from an ended session does not count")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.stop(0, stdin=given("s1", "running"))
    t.stop(2, stdin=given("s2"))


# Subagent transcripts, nested or not: <session>/subagents/agent-*.jsonl.


def started(task: str) -> str:
    """Return the line logged when background command `task` starts."""
    text = (
        f"Command running in background with ID: {task}. Output is being written to:"
        f" /private/tmp/x/S/tasks/{task}.output. You will be notified when it completes"
    )
    result = {"tool_use_id": "toolu_1", "type": "tool_result", "content": text}
    message = {"role": "user", "content": [result]}
    return compact({"type": "user", "message": message}) + "\n"


def shell_task(status: str) -> object:
    """Return the entry of a shell command, bm65ui4g5."""
    return {
        "id": "bm65ui4g5",
        "type": "shell",
        "status": status,
        "description": "Sleep for 100 seconds in background",
        "command": "sleep 100",
    }


def transcripts(t: Fixture, main: str, **agents: str) -> pathlib.Path:
    """Write a session's transcript and its subagents'; return the session's."""
    path = t.tmp / "t" / "S.jsonl"
    t.write(path, main)
    for agent, text in agents.items():
        t.write(path.parent / "S" / "subagents" / f"agent-{agent}.jsonl", text)
    return path


@case("stop passes while a subagent command runs")
def _(t: Fixture) -> None:
    started_by = {"afaec8e9ec510e089": started("bm65ui4g5")}
    path = transcripts(t, started("x7k2m9q1z"), **started_by)
    t.reset(FAILING)
    t.stop(0, stdin=given("S", shell_task("running"), transcript=path))
    t.assertFalse(t.refusals.exists())


# The parent's file sorts first.
@case("stop passes while a nested subagent command runs")
def _(t: Fixture) -> None:
    path = transcripts(
        t,
        started("x7k2m9q1z"),
        a0c1d2e3f4a5b6c7d='{"type":"assistant"}\n',
        b8e9f0a1b2c3d4e5f=started("bm65ui4g5"),
    )
    t.reset(FAILING)
    t.stop(0, stdin=given("S", shell_task("running"), transcript=path))
    t.assertFalse(t.refusals.exists())


@case("stop refused while only a main session command runs")
def _(t: Fixture) -> None:
    path = transcripts(
        t,
        started("x7k2m9q1z") + started("bm65ui4g5"),
        a0c1d2e3f4a5b6c7d='{"type":"assistant"}\n',
        b8e9f0a1b2c3d4e5f=started("p3n8v5r2w"),
    )
    t.reset(FAILING)
    t.stop(2, stdin=given("S", shell_task("running"), transcript=path))
    t.assertEqual(read(t.refusals), "1\n")


@case("stop refused once a subagent command ends")
def _(t: Fixture) -> None:
    path = transcripts(
        t,
        started("x7k2m9q1z"),
        a0c1d2e3f4a5b6c7d='{"type":"assistant"}\n',
        b8e9f0a1b2c3d4e5f=started("bm65ui4g5"),
    )
    t.reset(FAILING)
    t.stop(2, stdin=given("S", transcript=path))
    for status in ("completed", "pending", "failed", "killed"):
        t.stop(2, stdin=given("S", shell_task(status), transcript=path))
    t.assertEqual(read(t.refusals), "5\n")


# The main session's background check: its shell runs `check` while a live process holds
# the check lock.


def checker(status: str, line: str) -> object:
    """Return the entry of such a shell."""
    return {
        "id": "bq7",
        "type": "shell",
        "status": status,
        "description": "Run every check",
        "command": line,
    }


CHECKING = checker("running", f"{COMMAND} check all")


@case(
    "stop: passes uncounted while a background shell runs hook.py check and the lock"
    " is held",
)
def _(t: Fixture) -> None:
    t.reset(FAILING)
    (t.dir / "lock").symlink_to(str(os.getpid()))
    t.stop(0, stdin=given("S", CHECKING))
    t.assertFalse(t.refusals.exists())
    # Another running command, or a check no longer running, does not count.
    t.stop(2, stdin=given("S", checker("running", "sleep 100")))
    t.stop(2, stdin=given("S", checker("completed", f"{COMMAND} check all")))


@case(
    "stop: refuses a background shell that ran hook.py check once the lock is free",
)
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.stop(2, stdin=given("S", CHECKING))
    ended = t.start("sh", "-c", ":")
    ended.wait()
    lock = t.dir / "lock"
    lock.symlink_to(str(ended.pid))
    t.stop(2, stdin=given("S", CHECKING))
    t.assertEqual(read(t.refusals), "2\n")
    # A target that is no PID: a signal reaches 0 (own group) and -1 (every process).
    for target in ("0", "-1"):
        lock.unlink(missing_ok=True)
        lock.symlink_to(target)
        t.stop(2, stdin=given("S", CHECKING))


# SubagentStop: a subagent may not stop while a background command it started runs.
# The main session started bg35qmd2e, subagent OWN bkrevwlo3, subagent OTHER bp4t7x2nq.
OWN = "a4065bb979f3f92d1"
OTHER = "a03014c374824af22"


def task(name: str, status: str, line: str) -> object:
    """Return a shell entry of background_tasks."""
    return {
        "id": name,
        "type": "shell",
        "status": status,
        "description": "Sleep in background",
        "command": line,
    }


MINE = task("bkrevwlo3", "running", "sleep 75")
MAIN = task("bg35qmd2e", "running", "sleep 90")
THEIRS = task("bp4t7x2nq", "running", "sleep 60")


def ending(t: Fixture, agent: str, *tasks: object) -> str:
    """Return the SubagentStop input of `agent` with those tasks."""
    path = transcripts(
        t,
        started("bg35qmd2e"),
        **{OWN: started("bkrevwlo3"), OTHER: started("bp4t7x2nq")},
    )
    own = path.parent / "S" / "subagents" / f"agent-{agent}.jsonl"
    call = {
        "session_id": "S",
        "transcript_path": str(path),
        "agent_id": agent,
        "agent_type": "general-purpose",
        "hook_event_name": "SubagentStop",
        "stop_hook_active": False,
        "agent_transcript_path": str(own),
        "last_assistant_message": "STARTED",
        "background_tasks": tasks,
        "session_crons": [],
    }
    return compact(call)


def subagent(t: Fixture, code: int, agent: str, *tasks: object) -> Run:
    """Run the SubagentStop hook of `agent` with those tasks; it must exit `code`."""
    return t.says(code, "", "subagent", stdin=ending(t, agent, *tasks))


def edited(t: Fixture, call: str, old: str, new: str) -> None:
    """Assert that the hook passes `call` with `old` replaced."""
    t.assertIn(old, call)
    t.says(0, "", "subagent", stdin=call.replace(old, new))


@case("subagent stop refused while its own command runs")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.assertIn("sleep 75", subagent(t, 2, OWN, MAIN, MINE).err)
    subagent(t, 2, OWN, task("bkrevwlo3", "pending", "sleep 75"))


@case("subagent stop passes with no build")
def _(t: Fixture) -> None:
    t.reset()
    subagent(t, 0, OWN, MINE)
    for status in ("blocked", "paused"):
        t.reset(f"status: {status}\ncheck: false\n")
        subagent(t, 0, OWN, MINE)
    t.reset(FAILING)
    subagent(t, 2, OWN, MINE)


@case("subagent stop passes while only commands of others run")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    ended = task("bkrevwlo3", "completed", "sleep 75")
    subagent(t, 0, OWN, MAIN, THEIRS, ended)
    subagent(t, 0, OTHER, MAIN, MINE)
    subagent(t, 2, OWN, MAIN, THEIRS, MINE)
    call = ending(t, OWN, MAIN, THEIRS, MINE)
    edited(t, call, f"agent-{OWN}.jsonl", "agent-gone.jsonl")
    tasks = compact([MAIN, THEIRS, MINE])
    edited(t, call, f'"background_tasks":{tasks},', "")


@case("subagent stop passes, uncounted, without a usable agent_id")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    subagent(t, 2, OWN, MINE)
    call = ending(t, OWN, MINE)
    for new in ("", '"agent_id":"../x",'):
        edited(t, call, f'"agent_id":"{OWN}",', new)
    counts = [path.name for path in t.dir.glob("refusals*")]
    t.equal(counts, [f"refusals.{OWN}"])


# OWN's 31st refusal in a row passes; a passed stop ends the row, OTHER's refusals do
# not; then enforcement resumes.
@case("subagent cap allows stop")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    for _ in range(3):
        subagent(t, 2, OWN, MINE)
    subagent(t, 0, OWN)
    for _ in range(29):
        subagent(t, 2, OWN, MINE)
    for _ in range(5):
        subagent(t, 2, OTHER, THEIRS)
    subagent(t, 2, OWN, MINE)
    subagent(t, 0, OWN, MINE)
    subagent(t, 2, OWN, MINE)
