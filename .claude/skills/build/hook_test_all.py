"""`check`'s time limit and signals, `check all` and `reviewed`."""

import pathlib

from hook_test_base import Fixture, alive, case, kill, kill_group, lines, read
from hook_test_check import lists

CREATE = "gh pr create --fill"


# A command still running after CHECK_LIMIT seconds is ended with every process it
# started, fails and is named on stderr.


def slow(t: Fixture, name: str) -> str:
    """Return shell code that runs 4 seconds, after starting a 30-second child.

    It records the child in NAME.child and itself in NAME.pid.
    """
    path = t.tmp / name
    return f'sleep 30 &\necho $! >"{path}.child"\necho $$ >"{path}.pid"\nsleep 4\n'


def until_written(t: Fixture, path: pathlib.Path) -> None:
    """Wait until `path` has text."""
    t.until(lambda: path.exists() and bool(read(path)), str(path))


def until_gone(t: Fixture, pid: int) -> None:
    """Assert that process `pid` ends within 2 seconds."""
    t.until(lambda: not alive(pid), f"the end of {pid}", 2)


def ended(t: Fixture, *names: str) -> None:
    """Assert that every process those names recorded ends within 2 seconds."""
    pids = [int(read(t.tmp / f"{n}.{end}")) for n in names for end in ("pid", "child")]
    try:
        for pid in pids:
            until_gone(t, pid)
    finally:
        for pid in filter(alive, pids):
            kill(pid, "KILL")


@case(
    "check: ends a check or shared suite over its limit with its processes and fails"
    " naming it",
    alone=True,
)
def _(t: Fixture) -> None:
    suite = f"sh {t.tmp}/suite.sh"
    t.write(t.tmp / "cmd.sh", slow(t, "cmd"))
    # The suite prints a before the limit, yet its check fails too.
    t.write(t.tmp / "suite.sh", f"echo a\n{slow(t, 'suite')}echo b\n")
    ending = (f"sh {t.tmp}/cmd.sh", f"{suite} | grep -qx a", f"{suite} | grep -qx b")
    checks = "".join(f"check: {line}\n" for line in ("true", *ending))
    t.reset(f"status: working\n{checks}")
    done = t.hook("check", env={"CHECK_LIMIT": "1"})
    t.assertNotEqual(done.code, 0)
    lists(t, "pass true")
    for line in ending:
        lists(t, f"fail {line}")
    t.assertIn(f"{t.tmp}/cmd.sh", done.err)
    t.assertIn(f"{t.tmp}/suite.sh", done.err)
    ended(t, "cmd", "suite")


# TERM to check's process group, as an outer limit sends it, ends them at once even when
# they ignore TERM (deaf).
@case("check: a signal ending it ends the running command's processes")
def _(t: Fixture) -> None:
    for name, before in (("term", ""), ("deaf", "trap '' TERM\n")):
        script = t.tmp / f"{name}.sh"
        t.write(script, before + slow(t, name))
        t.reset(f"status: working\ncheck: sh {script}\n")
        running = t.start_hook("check", group=True)
        until_written(t, t.tmp / f"{name}.pid")
        kill_group(running.pid, "TERM")
        running.wait()
        ended(t, name)


# ci/setup.sh is over its limit with slow-setup, area slow with slow-area, area late
# without; neither file is on the merge base. slow and late fail otherwise: an area
# ended at the limit is not rerun, and a rerun ended there fails.
@case(
    "check all: ends ci/setup.sh or an area over its limit and fails naming it",
    alone=True,
)
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("ci/areas.sh", "grep -q . && echo quick && echo slow && echo late\n")
    t.write("ci/setup.sh", f"if [ -f slow-setup ]; then\n{slow(t, 'setup')}fi\n")
    t.write(
        "ci/check.sh",
        """if [ "$1" = --list ]; then printf '%s linux\\n' quick slow late; exit 0; fi
if [ "$1" = slow ]; then
if [ -f slow-area ]; then
"""
        + slow(t, "area")
        + """fi
exit 1
fi
if [ "$1" = late ]; then
if [ ! -f slow-area ]; then
"""
        + slow(t, "late")
        + "fi\nexit 1\nfi\n",
    )
    t.commit("areas")
    t.publish()
    t.write("slow-setup", "")
    t.write("slow-area", "")
    t.commit("slow")
    done = t.hook("check", "all", env={"CHECK_LIMIT": "1"})
    t.assertNotEqual(done.code, 0)
    t.matches(read(t.results), r"^fail .*ci/setup\.sh")
    lists(t, "fail sh ci/check.sh slow")
    lists(t, "pass sh ci/check.sh quick")
    lists(t, "fail sh ci/check.sh late")
    t.assertNotIn("also fails on main", done.out)
    t.assertIn("ci/setup.sh", done.err)
    t.assertIn("ci/check.sh slow", done.err)
    ended(t, "setup", "area", "late")


# A failing area runs once more on the merge base's files. side.txt is main there and
# build in the working tree.


def area_base(t: Fixture, areas: str, check: str) -> None:
    """Do as `pr_base`, main also holding those stubs of ci/ and side.txt.

    The build changes side.txt.
    """
    t.pr_base()
    t.write("ci/areas.sh", f"{areas}\n")
    t.write("ci/setup.sh", ":\n")
    t.write("ci/check.sh", f"{check}\n")
    t.write("side.txt", "main\n")
    t.commit("areas")
    t.publish()
    t.write("side.txt", "build\n")
    (t.tmp / "area.log").unlink(missing_ok=True)


def stub(t: Fixture, name: str, rest: str) -> str:
    """Return a ci/check.sh that lists area `name` alone and logs "AREA SIDE"."""
    return f"""if [ "$1" = --list ]; then echo '{name} linux'; exit 0; fi
printf '%s %s\\n' "$1" "$(cat side.txt)" >>'{t.tmp}/area.log'
{rest}"""


def main_fails(t: Fixture) -> None:
    """Do as `area_base` with an area, broken, that fails on any files.

    On main's side.txt it lists git ls-files in base.ls and prints two ignored files to
    base.ignored.
    """
    rest = f"""if [ "$(cat side.txt)" = main ]; then
  git ls-files >'{t.tmp}/base.ls'
  cat target/bin/tool web/node_modules/x >'{t.tmp}/base.ignored'
fi
exit 1"""
    area_base(t, "grep -q . && echo broken", stub(t, "broken", rest))


@case(
    "check all: reruns a failing area once on the merge base and prints also fails on"
    " main",
)
def _(t: Fixture) -> None:
    main_fails(t)
    # Ignored files, one in a directory main lacks, and a file new in the build.
    t.append(".gitignore", "target/\nnode_modules/\n")
    t.write("target/bin/tool", "tool\n")
    t.write("web/node_modules/x", "x\n")
    t.write("web/a.js", "a\n")
    done = t.hook("check", "all")
    t.assertEqual(done.code, 0, done.text)
    t.assertEqual(read(t.tmp / "area.log"), "broken build\nbroken main\n")
    tracked = t.git("ls-tree", "-r", "--name-only", "origin/main")
    t.assertEqual(read(t.tmp / "base.ls"), f"{tracked}\n")
    t.assertEqual(read(t.tmp / "base.ignored"), "tool\nx\n")
    t.matches(done.text, r"^(?=.*also fails on main).*\bbroken\b")
    for text in (done.text, read(t.results)):
        t.lacks(text, r"^fail .*\bbroken\b")


# old passes on main's side.txt; new, though selected, is not in main's list.
@case("check all: an area that passes on the merge base or is new there still fails")
def _(t: Fixture) -> None:
    check = stub(t, "old", '[ "$(cat side.txt)" = main ]')
    area_base(t, "grep -q . && echo old && echo new", check)
    done = t.hook("check", "all")
    t.assertNotEqual(done.code, 0)
    logged = sorted(lines(read(t.tmp / "area.log")))
    t.equal(logged, ["new build", "old build", "old main"])
    lists(t, "fail sh ci/check.sh old")
    lists(t, "fail sh ci/check.sh new")
    t.assertNotIn("also fails on main", done.text)
    # With no merge base, nothing reruns.
    main_fails(t)
    t.git("checkout", "-q", "--orphan", "alone")
    t.commit("alone")
    t.hook("check", "all")
    lists(t, "fail sh ci/check.sh broken")


# It is CI's to judge on the pull request: the gate and stop move on to the review.
@case(
    "tool, stop: an area that also fails on main blocks neither a pull request nor a"
    " stop",
)
def _(t: Fixture) -> None:
    main_fails(t)
    t.hook("check", "all")
    t.bash(0, "", CREATE)
    t.lacks(t.stop(2, "review the current files").text, "not passing")


# Area scripts: the same failing tests, one in each output format (the last with another
# reason), or with none the same failing line (continued, starting with a variable),
# also fail on main; another line (in a loop, under an EXIT trap, with the same text)
# fails, as does the same line where only main fails a test.
SCRIPTS = {
    "same-tests": """echo 'test core::same_case ... FAILED'
echo '    not ok 3 - node same case'
echo 'FAIL: test_same (tests.test_x.T.test_same)' >&2
echo "FAIL hook same case: exit 1, stderr: $(cat side.txt)"
exit 1
""",
    "same-step": """g=grep
grep -q . side.txt
"${g}" -q never \\
  side.txt
""",
    "other-step": """trap : EXIT
for f in side.txt; do
  grep -q main "${f}"
  grep -q build "${f}"
done
""",
    "base-tests": """if grep -q main side.txt; then echo 'test base_only ... FAILED'; fi
grep -q never side.txt
""",
    "same-text": """if grep -q build side.txt; then
  echo build
  exit 1
fi
if grep -q main side.txt; then
  echo main
  exit 1
fi
""",
}
# A test the branch fails and the merge base does not, though that fails another.
NEW_TEST = """echo 'test case_x ... FAILED'
if grep -q build side.txt; then
  echo 'test case_y ... FAILED'
else
  echo 'test case_z ... FAILED'
fi
exit 1
"""


def script_base(t: Fixture, scripts: dict[str, str]) -> None:
    """Do as `pr_base`, main also holding those area scripts, each always selected.

    The build changes side.txt, which main holds too.
    """
    t.pr_base()
    for name, text in scripts.items():
        head = "#!/bin/sh\n# os: linux macos\nset -eu\n"
        t.write(f"ci/check/{name}.sh", head + text)
    areas = " ".join(scripts)
    t.write("ci/areas.sh", f"grep -q . && printf '%s\\n' {areas}\n")
    t.write("ci/setup.sh", ":\n")
    t.write(
        "ci/check.sh",
        f"if [ \"$1\" = --list ]; then printf '%s linux\\n' {areas}; exit 0; fi\n"
        'exec sh "ci/check/$1.sh"\n',
    )
    t.write("side.txt", "main\n")
    t.commit("areas")
    t.publish()
    t.write("side.txt", "build\n")


def verdict(t: Fixture, result: str, area: str) -> str:
    """Return the line of the results that gives `area` that result."""
    start = f"{result} sh ci/check.sh {area}"
    found = [
        line
        for line in lines(read(t.results))
        if line == start or line.startswith(f"{start}: ")
    ]
    t.assertEqual(len(found), 1, read(t.results))
    return found[0]


@case(
    "check all: also fails on main only for the same tests or step, and names them",
)
def _(t: Fixture) -> None:
    script_base(t, SCRIPTS)
    done = t.hook("check", "all")
    t.assertNotEqual(done.code, 0)
    same = verdict(t, "also fails on main:", "same-tests")
    for name in ("core::same_case", "node same case", "test_same", "hook same case"):
        t.assertIn(name, same)
    step = verdict(t, "also fails on main:", "same-step")
    t.assertIn("-q never side.txt", step)
    for area in ("other-step", "base-tests", "same-text"):
        verdict(t, "fail", area)
        excused = f"also fails on main: sh ci/check.sh {area}"
        t.assertNotIn(excused, done.out)
        t.assertNotIn(excused, read(t.results))


@case("check all: a test failing only on the branch fails the area and is named")
def _(t: Fixture) -> None:
    script_base(t, {"new-test": NEW_TEST})
    done = t.hook("check", "all")
    t.assertNotEqual(done.code, 0)
    t.assertIn("case_y", verdict(t, "fail", "new-test"))
    t.assertNotIn("also fails on main", done.out)
    t.assertNotIn("also fails on main", read(t.results))


# A failed check, with and without declared inputs, and a failed area, once something
# outside the tree fixes them.
@case("check: a check or area that did not pass runs again with no file changed")
def _(t: Fixture) -> None:
    check = stub(t, "again", f"[ -f '{t.tmp}/again.ok' ]")
    area_base(t, "grep -q . && echo again", check)
    line = f"test -f {t.tmp}/again.flag"
    t.append(t.state, f"check: {line}\ncheck: {line} # inputs: in.txt\n")
    t.write("in.txt", "a\n")
    t.assertNotEqual(t.hook("check").code, 0)
    t.write(t.tmp / "again.flag", "")
    t.check(0)
    lists(t, f"pass {line}")
    lists(t, f"pass {line} # inputs: in.txt")
    t.hook("check", "all")
    t.assertNotIn("pass sh ci/check.sh again", lines(read(t.results)))
    t.write(t.tmp / "again.ok", "")
    t.says(0, "", "check", "all")
    lists(t, "pass sh ci/check.sh again")


AREAS = """while IFS= read -r p; do
  case ${p} in
    a/*) echo a ;;
    b/*) echo b ;;
    *.sh) echo shell ;;
    *) printf 'a\\nb\\n' ;;
  esac
done | sort -u
"""


# An area that passed is not run or set up again, nor its script as a lint, while no
# file changed since selects it; its pass counts.
@case(
    "check all: keeps the pass of an area no changed file selects and allows the pull"
    " request",
)
def _(t: Fixture) -> None:
    t.pr_base()
    log = t.tmp / "area.log"
    t.write("ci/areas.sh", AREAS)
    t.write("ci/setup.sh", f"echo \"setup $*\" >>'{log}'\n")
    t.write(
        "ci/check.sh",
        "if [ \"$1\" = --list ]; then printf '%s linux\\n' a b shell; exit 0; fi\n"
        f"echo \"$1\" >>'{log}'\n",
    )
    t.write("ci/check/shell.sh", f"echo shell >>'{log}'\n")
    t.commit("areas")
    t.publish()
    t.write("a/f", "1\n")
    t.write("b/f", "1\n")
    t.write("s/x.sh", ":\n")
    t.says(0, "", "check", "all")
    t.assertIn("a", lines(read(log)))
    t.assertIn("shell", lines(read(log)))
    t.append("b/f", "2\n")
    log.unlink()
    t.says(0, "", "check", "all")
    t.lacks(read(log), r"\ba\b")
    t.assertIn("b", lines(read(log)))
    t.assertNotIn("shell", lines(read(log)))
    lists(t, "pass sh ci/check.sh a")
    lists(t, "pass sh ci/check.sh b")
    lists(t, "pass sh ci/check/shell.sh")
    t.bash(0, "", CREATE)


# After a plain check, with a code line `unneeded` would try and never ran on.
@case(
    "reviewed: after start, records the current files with no check all or unneeded"
    " run",
)
def _(t: Fixture) -> None:
    t.pr_base()
    t.gh_says("false\n", 0, "")
    t.says(0, "", "start", "82")
    t.write("lib.txt", "v=1\n")
    t.check(0)
    t.says(0, "", "reviewed")
    t.assertEqual(t.hook("tree").out, read(t.dir / "reviewed"))
