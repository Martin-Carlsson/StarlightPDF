"""`next`, `ready` and `start`: picking an issue and preparing its branch."""

import os
import pathlib
import re
import shutil

from hook_test_base import Fixture, Run, case, kill, lines, python, read

SKILL_FILE = ".claude/skills/build/SKILL.md"
RUN_URL = "https://example.test/runs/9"
MODES = ("start", "next")
WAITS = """# waits: next waits for its lock by time.sleep()
import pathlib, time
sleep = time.sleep
def noticed(seconds):
    pathlib.Path({path!r}).touch()
    sleep(seconds)
time.sleep = noticed
"""


def blocked(t: Fixture, issue: int, *blockers: str) -> None:
    """Set the issues blocking `issue`, each "NUMBER STATE"."""
    text = "".join(f"{blocker}\n" for blocker in blockers)
    t.write(t.tmp / f"gh.blocked.{issue}", text)


def logged(t: Fixture) -> str:
    """Return the calls of gh so far."""
    return read(t.gh_log) if t.gh_log.exists() else ""


# Next: the lowest build-ready issue blocked by no open issue. Candidates are "NUMBER
# BUILDING" lines in any order.


@case(
    "next: lowest eligible",
    "next: only my issues",
    "next: claims it",
    "next: claim clears heads behind main",
    "next: claim clears the review record",
)
def _(t: Fixture) -> None:
    t.reset()
    t.gh_says("10 false\n2 true\n7 false\n3 false\n5 false\n", 0, "")
    blocked(t, 3, "20 closed", "21 open")
    names = ("behind", "unneeded", "reviewed")
    for name in names:
        t.write(t.dir / name, "a\n")
    t.says(0, "^5$", "next")
    t.matches(logged(t), "^issue list .*--author @me")
    t.assertIn("issue edit 5 --add-label building", lines(logged(t)))
    for name in names:
        t.assertFalse((t.dir / name).exists(), name)


@case("next: closed blockers")
def _(t: Fixture) -> None:
    t.reset()
    t.gh_says("8 false\n4 false\n", 0, "")
    blocked(t, 4, "20 closed", "21 closed")
    t.says(0, "^4$", "next")


@case("next: none", "next: none claims nothing")
def _(t: Fixture) -> None:
    t.reset()
    t.gh_says("2 false\n6 true\n", 0, "")
    blocked(t, 2, "20 closed", "21 open")
    t.says(1, ".", "next")
    t.lacks(read(t.gh_log), "^issue edit")


@case("ready: picks", "ready: claims nothing")
def _(t: Fixture) -> None:
    t.reset()
    t.gh_says("9 false\n", 0, "")
    t.says(0, "^9$", "ready")
    t.lacks(read(t.gh_log), "^issue edit")


def nexts(t: Fixture, *issues: int) -> tuple[list[int], list[str]]:
    """Run `next` from proj and a second worktree together, `issues` being eligible.

    Return both exit statuses and all lines printed, each sorted.
    """
    t.reset()
    t.write(t.tmp / "gh.issues", "".join(f"{issue} false\n" for issue in issues))
    t.git("commit", "-q", "--allow-empty", "-m", "base")
    second = t.tmp / "wt"
    t.git("worktree", "add", "-q", "-b", "wt", str(second))
    both = [
        t.start_hook("next", env={"CLAUDE_PROJECT_DIR": str(path)})
        for path in (t.proj, second)
    ]
    ended = [running.wait() for running in both]
    printed = [line for done in ended for line in lines(done.text)]
    return sorted(done.code for done in ended), sorted(printed)


@case("next: concurrent runs pick different issues")
def _(t: Fixture) -> None:
    t.equal(nexts(t, 3, 5), ([0, 0], ["3", "5"]))


@case("next: second run finds none eligible")
def _(t: Fixture) -> None:
    codes, printed = nexts(t, 3)
    t.equal(codes, [0, 1])
    t.assertEqual(printed.count("3"), 1, printed)
    refusals = [line for line in printed if line.startswith("build: ")]
    t.assertEqual(len(refusals), 1, printed)


# Start N: refuse an issue blocked by an open issue (exit 1), refuse one labelled
# building by another build (exit 3). The label query prints true or false.


def build_files(t: Fixture) -> dict[str, bytes | None] | None:
    """Return the content of each of the build's files; None for no directory."""
    if not t.dir.exists():
        return None
    return {
        path.name: path.read_bytes() if path.is_file() else None
        for path in t.dir.iterdir()
    }


def snapshot(t: Fixture) -> tuple[object, ...]:
    """Return the branches, HEAD and the build's files."""
    refs = t.git("for-each-ref", "refs/heads")
    return refs, t.git("symbolic-ref", "HEAD"), build_files(t)


def only_reads(t: Fixture) -> None:
    """Assert that gh was only asked to read."""
    options = "-X|--method|-f|-F|--field|--raw-field|--input"
    for line in lines(logged(t)):
        t.assertRegex(line, "^((api|issue view) |$)")
        t.assertNotRegex(line, f" ({options})( |=|$)")


def start_is(t: Fixture, code: int, issue: int) -> Run:
    """Assert that `start` exits `code`, changes nothing and makes only gh reads."""
    before = snapshot(t)
    done = t.hook("start", str(issue))
    t.assertEqual(done.code, code, done.text)
    t.equal(snapshot(t), before)
    only_reads(t)
    return done


@case("start: open blocker names it and stops")
def _(t: Fixture) -> None:
    t.reset()
    t.gh_says("false\n", 0, "")
    blocked(t, 40, "11 closed", "12 open", "13 open")
    done = start_is(t, 1, 40)
    t.matches(done.err, r"\b12\b")
    t.matches(done.err, r"\b13\b")
    t.lacks(done.err, r"\b11\b")


# Another build's issue 77 is not issue 7.
@case("start: building elsewhere refuses")
def _(t: Fixture) -> None:
    t.reset("status: working\nissue: 77 t\n")
    t.gh_says("true\n", 0, "")
    start_is(t, 3, 7)


@case("start: building here builds")
def _(t: Fixture) -> None:
    t.reset("status: working\nissue: 7 t\n")
    t.gh_says("true\n", 0, "")
    start_is(t, 0, 7)


@case("start: blocked and building refuses")
def _(t: Fixture) -> None:
    t.reset("status: working\nissue: 9 t\n")
    t.gh_says("true\n", 0, "")
    blocked(t, 40, "12 open")
    start_is(t, 1, 40)


@case("start: closed blockers builds", "start clears the review record")
def _(t: Fixture) -> None:
    t.reset()
    t.gh_says("false\n", 0, "")
    blocked(t, 40, "11 closed", "12 closed")
    # The build's files, once start has cleared these two, are as before them.
    before = build_files(t)
    for name in ("unneeded", "reviewed"):
        t.write(t.dir / name, "a\n")
    done = t.hook("start", "40")
    t.assertEqual(done.code, 0, done.text)
    t.assertIn("issues/40/dependencies/blocked_by", logged(t))
    only_reads(t)
    t.equal(build_files(t), before)
    t.assertFalse((t.dir / "unneeded").exists())
    t.assertFalse((t.dir / "reviewed").exists())


# Start and next, where they exit 0, run ci/setup.py with no argument; its output and
# failure change neither stdout nor exit code.


def begin(t: Fixture, mode: str) -> int:
    """Reset for `start` or `next`; return the one eligible issue."""
    t.reset()
    t.gh_says("false\n" if mode == "start" else "5 false\n", 0, "")
    return 40 if mode == "start" else 5


def call(t: Fixture, mode: str) -> Run:
    """Run `start` on issue 40, or `next`."""
    return t.hook(*(("start", "40") if mode == "start" else ("next",)))


def passed(t: Fixture, mode: str, done: Run) -> None:
    """Assert exit 0, and on stdout nothing (start) or 5 alone (next)."""
    t.assertEqual(done.code, 0, done.text)
    t.assertEqual(done.out, "" if mode == "start" else "5\n")


def setup_is(t: Fixture, code: int) -> None:
    """Write a ci/setup.py that exits `code`.

    It logs its arguments, and "locked" while next's lock is held, to setup.log, takes
    that lock as another worktree would, prints on stdout and names area area-x on
    stderr.
    """
    log = t.tmp / "setup.log"
    log.unlink(missing_ok=True)
    text = (
        f"printf '%s\\n' \"$# $*\" >>'{log}'",
        f"if [ -L .git/build-next ]; then echo locked >>'{log}'; fi",
        "ln -s 1 .git/build-next",
        "echo set up",
        "echo area area-x failed >&2",
        f"exit {code}",
    )
    t.write("ci/setup.py", python("\n".join(text)))


def set_up_once(t: Fixture) -> None:
    """Assert that setup ran once, with no argument and next's lock free."""
    t.assertEqual(read(t.tmp / "setup.log"), "0 \n")


@case("start, next: run ci/setup.py for every area and still exit 0")
def _(t: Fixture) -> None:
    for code in (0, 3):
        for mode in MODES:
            begin(t, mode)
            setup_is(t, code)
            passed(t, mode, call(t, mode))
            set_up_once(t)
            if mode == "next":
                # Next left setup's lock.
                t.assertTrue((t.proj / ".git" / "build-next").is_symlink())


# While another live process, this one, holds the lock, then while ci/setup.py runs.
@case("next: a signal ends it as it waits and as it sets up")
def _(t: Fixture) -> None:
    begin(t, "next")
    waiting, lock = t.tmp / "waiting", t.proj / ".git" / "build-next"
    t.write(
        "ci/setup.py",
        python(
            f"echo $$ >'{waiting}.new'; mv '{waiting}.new' '{waiting}'\nexec sleep 30"
        ),
    )
    lock.symlink_to(str(os.getpid()))
    running = t.start_hook("next", preamble=WAITS.format(path=str(waiting)))
    t.until_file(waiting)
    kill(running.pid, "TERM")
    t.assertEqual(running.wait().code, 143)
    t.assertTrue(lock.is_symlink())
    lock.unlink()
    waiting.unlink()
    running = t.start_hook("next")
    t.until_file(waiting)
    kill(running.pid, "TERM")
    t.assertEqual(running.wait().code, 143)
    kill(int(read(waiting)), "KILL")
    t.assertFalse(lock.is_symlink())


def main_is(t: Fixture, conclusion: str) -> None:
    """Set the result of main's latest CI run, at proj's origin/main."""
    first = t.git("rev-parse", "origin/main")
    t.write(t.tmp / "gh.main", f"{conclusion} 9 {first} {RUN_URL}\n")


# Main green, green with no .claude/build yet, then failed: stderr is empty, then main's
# CI alone.
@case("start, next: print none of a passing ci/setup.py's output")
def _(t: Fixture) -> None:
    for mode in MODES:
        for fresh, conclusion in (
            (False, "success"),
            (True, "success"),
            (False, "failure"),
        ):
            begin(t, mode)
            setup_is(t, 0)
            if fresh:
                shutil.rmtree(t.dir)
            main_is(t, conclusion)
            done = call(t, mode)
            passed(t, mode, done)
            set_up_once(t)
            t.lacks(done.err, "set up|area-x")
            if conclusion == "success":
                t.assertEqual(done.err, "")
            else:
                t.assertIn(RUN_URL, done.err)


# Prints line 1 to line 30, odd ones on stdout and even ones on stderr, then names
# area-x as ci/setup.py does and exits 3.
LOUD = """i=1
while [ "${i}" -le 30 ]; do
  if [ $((i % 2)) -eq 1 ]; then echo "line ${i}"; else echo "line ${i}" >&2; fi
  i=$((i + 1))
done
echo 'setup failed: area-x' >&2
exit 3
"""


def is_whole_log(word: str) -> bool:
    """Return whether `word` is the absolute path of a file with all LOUD prints."""
    path = pathlib.Path(word.lstrip("\"'(").rstrip("\"'.,:;)"))
    if not path.is_absolute() or not path.is_file():
        return False
    found = lines(read(path))
    numbered = [line for line in found if re.fullmatch("line [0-9]*", line)]
    count = 30
    return "setup failed: area-x" in found and len(numbered) == count


# Stderr holds area-x and line 30 but none of line 1 to line 11, in at most 22 lines,
# and the path of a file holding all 31 lines.
@case(
    "start, next: a failing ci/setup.py prints its area, last 20 lines and log path"
    " and changes no exit",
)
def _(t: Fixture) -> None:
    for mode in MODES:
        begin(t, mode)
        t.write("ci/setup.py", python(LOUD))
        main_is(t, "success")
        done = call(t, mode)
        passed(t, mode, done)
        t.assertIn("area-x", done.err)
        t.matches(done.err, r"\bline 30\b")
        t.assertLessEqual(done.err.count("\n"), 22, done.err)
        for number in range(1, 12):
            t.lacks(done.err, rf"\bline {number}\b")
        words = re.split("[ \n]", done.err)
        t.assertTrue(any(is_whole_log(word) for word in words), done.err)


def moved(t: Fixture, skill: str | None = None) -> tuple[str, str]:
    """Give proj an origin of its own, fetched, then move its main on four commits.

    The last holds README and, if given, `skill` as the build skill. Return the commit
    fetched and the last.
    """
    work = t.tmp / "m"
    origin = t.tmp / "moved.git"
    for path in (work, origin):
        shutil.rmtree(path, ignore_errors=True)
    t.git("init", "-q", "-b", "main", str(work), cwd=t.tmp)
    t.git("init", "-q", "--bare", "-b", "main", str(origin), cwd=t.tmp)
    t.git("commit", "-q", "--allow-empty", "-m", "1", cwd=work)
    fetched = t.git("rev-parse", "HEAD", cwd=work)
    t.git("push", "-q", str(origin), "HEAD:main", cwd=work)
    t.git("remote", "set-url", "origin", str(origin))
    t.git("fetch", "-q", "origin", "main")
    for message in ("2", "3", "4"):
        t.git("commit", "-q", "--allow-empty", "-m", message, cwd=work)
    t.write(work / "README", "main\n")
    if skill is not None:
        t.write(work / SKILL_FILE, f"{skill}\n")
    t.git("add", "-A", cwd=work)
    t.git("commit", "-q", "-m", "5", cwd=work)
    t.git("push", "-q", str(origin), "HEAD:main", cwd=work)
    return fetched, t.git("rev-parse", "HEAD", cwd=work)


JOBS = tuple(
    f"Check {name}"
    for name in (
        *("alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf"),
        *("hotel", "india", "juliett", "kilo", "lima", "mike"),
    )
)


# Main's latest run failed thirteen jobs four commits behind origin's main, which proj
# has not fetched: stderr holds the conclusion, URL, ten of the jobs, the three more and
# the four commits.
@case("start, next: main's failed CI in at most 12 lines")
def _(t: Fixture) -> None:
    for mode in MODES:
        begin(t, mode)
        fetched, _ = moved(t)
        url = "https://example.test/runs/77"
        t.write(t.tmp / "gh.main", f"failure 77 {fetched} {url}\n")
        t.write(t.tmp / "gh.jobs", "".join(f"{job}\n" for job in JOBS))
        done = call(t, mode)
        passed(t, mode, done)
        t.assertLessEqual(done.err.count("\n"), 12, done.err)
        t.matches(done.err, r"\bfailure\b")
        t.assertIn(url, done.err)
        t.assertIn("actions/runs/77/jobs", logged(t))
        t.matches(done.err, r"\b3\b")
        t.matches(done.err, r"\b4\b")
        named = [job for job in JOBS if re.search(rf"\b{job}\b", done.err)]
        t.assertEqual(len(named), 10, done.err)


def head(t: Fixture, *options: str) -> str:
    """Return the branch HEAD names, empty if detached."""
    done = t.call("git", "symbolic-ref", "-q", *options, "HEAD", cwd=t.proj)
    return done.out.removesuffix("\n")


def commit_of(t: Fixture) -> str:
    """Return HEAD's commit, empty if none."""
    done = t.call("git", "rev-parse", "-q", "--verify", "HEAD", cwd=t.proj)
    return done.out.removesuffix("\n")


# A title whose branch is cut mid-word (start) or just after a word (next).
TITLES = {
    "start": (
        '[Fix] the PDF/A-3 writer\'s "XMP" packet -- keep its metadata stream & dates!',
        "40-fix-the-pdf-a-3-writer-s-xmp-packet-keep-its-metadata-str",
    ),
    "next": (
        "Keep the outline when a document is split into several (as before)",
        "5-keep-the-outline-when-a-document-is-split-into-several-as",
    ),
}


# Origin's main moved; an untracked and an ignored file.
@case("start, next: switch to a new branch at the fetched origin/main")
def _(t: Fixture) -> None:
    for mode, (title, branch) in TITLES.items():
        begin(t, mode)
        _, last = moved(t)
        t.write(t.tmp / "gh.title", f"{title}\n")
        t.write("untracked", "u\n")
        t.write("scratch/ignored", "i\n")
        t.append(".git/info/exclude", "scratch/\n")
        passed(t, mode, call(t, mode))
        t.assertEqual(head(t, "--short"), branch)
        t.assertEqual(commit_of(t), last)
        upstream = ("for-each-ref", "--format=%(upstream)", f"refs/heads/{branch}")
        t.assertEqual(t.git(*upstream), "")
        t.assertIn("main", lines(read(t.proj / "README")))
        t.assertIn("u", lines(read(t.proj / "untracked")))
        t.assertIn("i", lines(read(t.proj / "scratch" / "ignored")))
        status = lines(t.git("status", "--porcelain", "--ignored"))
        t.assertIn("?? untracked", status)
        t.assertIn("!! scratch/", status)


def look(t: Fixture) -> tuple[object, ...]:
    """Return what start and next leave as it was when they refuse or resume."""
    return (
        t.git("for-each-ref", "refs/heads"),
        head(t),
        commit_of(t),
        build_files(t),
        t.git("status", "--porcelain", "--ignored"),
        t.git("diff"),
    )


def unclaimed(t: Fixture) -> None:
    """Assert that nothing was labelled and next's lock is free."""
    t.assertNotIn("--add-label", logged(t))
    t.assertFalse((t.proj / ".git" / "build-next").is_symlink())


def refused(t: Fixture, mode: str, word: str) -> None:
    """Assert that the call fails naming `word` on stderr and changes nothing."""
    before = look(t)
    done = call(t, mode)
    t.assertNotEqual(done.code, 0, done.text)
    t.assertIn(word, done.err)
    unclaimed(t)
    t.equal(look(t), before)


def on_main(t: Fixture, mode: str) -> int:
    """Begin with origin's main moved and proj's holding t.txt and the same README."""
    issue = begin(t, mode)
    moved(t)
    t.write("t.txt", "a\n")
    t.write("README", "main\n")
    t.git("add", "t.txt", "README")
    t.git("commit", "-qm", "t")
    return issue


def push(t: Fixture, *branches: str) -> None:
    """Make `branches` on proj's origin, at its main."""
    refs = [f"HEAD:refs/heads/{branch}" for branch in branches]
    t.git("push", "-q", str(t.tmp / "moved.git"), *refs, cwd=t.tmp / "m")


# A tracked change (git switch would carry over README's, unstaged or staged), a local
# or an origin branch of the issue refuses; N1- and x/N- branches do not.
@case("start, next: tracked changes or an issue's branch refuse and change nothing")
def _(t: Fixture) -> None:
    for mode in MODES:
        on_main(t, mode)
        t.write("t.txt", "b\n")
        refused(t, mode, "t.txt")
        for staged in (False, True):
            on_main(t, mode)
            t.write("README", "b\n")
            if staged:
                t.git("add", "README")
            refused(t, mode, "README")
        issue = on_main(t, mode)
        t.git("branch", f"{issue}-old")
        refused(t, mode, f"{issue}-old")
        on_main(t, mode)
        push(t, f"{issue}-remote")
        refused(t, mode, f"{issue}-remote")
        on_main(t, mode)
        t.git("branch", f"{issue}1-x")
        t.git("branch", f"x/{issue}-y")
        push(t, f"{issue}1-z", f"x/{issue}-w")
        passed(t, mode, call(t, mode))


def old_skill(t: Fixture) -> None:
    """Write a build skill that is not origin's."""
    t.write(SKILL_FILE, "old skill\n")


# Origin's main holds another build skill than proj: an older one committed (start) or
# none (next). The call refuses on stderr, labels nothing, keeps the branches and leaves
# HEAD detached at origin's main, whose skill a second call runs on. An ignored file at
# a path that main tracks keeps its content; stderr still names the skill.
@case("start, next: a stale build skill refuses at origin/main's commit")
def _(t: Fixture) -> None:
    for mode in MODES:
        begin(t, mode)
        _, last = moved(t, "main skill")
        if mode == "start":
            old_skill(t)
            t.git("add", SKILL_FILE)
            t.git("commit", "-qm", "old")
        before = t.git("for-each-ref", "refs/heads")
        done = call(t, mode)
        t.assertNotEqual(done.code, 0, done.text)
        t.assertNotEqual(done.err, "")
        unclaimed(t)
        t.assertEqual(head(t), "")
        t.assertEqual(commit_of(t), last)
        t.assertIn("main skill", lines(read(t.proj / SKILL_FILE)))
        t.assertEqual(t.git("for-each-ref", "refs/heads"), before)
        passed(t, mode, call(t, mode))
        begin(t, mode)
        moved(t, "main skill")
        t.write("README", "i\n")
        t.append(".git/info/exclude", "README\n")
        done = call(t, mode)
        t.assertNotEqual(done.code, 0, done.text)
        t.assertIn(SKILL_FILE, done.err)
        t.assertIn("i", lines(read(t.proj / "README")))
        t.assertNotIn("--add-label", logged(t))


def resumed(t: Fixture, issue: int, label: str) -> Run:
    """Run `start 7` on issue 7's branch, which must stay as it is.

    The branch, 7-x, is a commit past its main, with a tracked change and an untracked
    file; origin's main moved on and holds another build skill; the state names `issue`;
    the label query prints `label`.
    """
    t.reset(f"status: working\nissue: {issue} t\n")
    t.gh_says(f"{label}\n", 0, "")
    moved(t, "main skill")
    old_skill(t)
    t.write("f", "a\n")
    t.git("add", "f", SKILL_FILE)
    t.git("commit", "-qm", "a")
    t.git("switch", "-q", "-c", "7-x")
    t.write("f", "b\n")
    t.git("commit", "-qam", "b")
    t.write("f", "c\n")
    t.write("u", "u\n")
    before = look(t)
    done = t.hook("start", "7")
    t.equal(look(t), before)
    return done


# The same worktree under a state naming 77, not 7, is no resume: its branch and tracked
# change refuse.
@case("start: resuming a build leaves its branch and files")
def _(t: Fixture) -> None:
    done = resumed(t, 7, "true")
    t.assertEqual(done.code, 0, done.text)
    done = resumed(t, 77, "false")
    t.assertNotEqual(done.code, 0, done.text)
