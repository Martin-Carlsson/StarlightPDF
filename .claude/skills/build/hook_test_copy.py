"""`copy`, `copy done` and when the copies go."""

import os
import pathlib
import shlex
import shutil
import sys
import zipfile

from hook_test_base import Fixture, case, command, kill_group, lines, read


def copied(t: Fixture) -> pathlib.Path:
    """Run `copy`, which must print a directory's path alone; return it."""
    done = t.hook("copy")
    t.assertEqual(done.code, 0, done.text)
    t.assertRegex(done.out, r"\A[^\n]+\n?\Z")
    copy = pathlib.Path(done.out.removesuffix("\n"))
    t.assertTrue(copy.is_dir(), done.out)
    return copy


def outside(t: Fixture, copy: pathlib.Path) -> None:
    """Assert that `copy` lies outside the working tree."""
    t.assertFalse(copy.resolve().is_relative_to(t.proj.resolve()), str(copy))


def holding(paths: set[pathlib.Path], text: str) -> list[pathlib.Path]:
    """Return the files that are or lie in `paths` and hold `text`."""
    found = (file for path in paths for file in (path, *path.rglob("*")))
    return [f for f in found if f.is_file() and text.encode() in f.read_bytes()]


# The working tree's current files, uncommitted and untracked included, outside it;
# changing them changes nothing here. It prints that path alone, even with the 72-hour
# clock run out, and leaves no temporary file holding u.txt.
@case("copy: a planted fault leaves git status unchanged")
def _(t: Fixture) -> None:
    t.pr_base()
    t.write("lib.txt", "a\n")
    t.commit("lib")
    t.append("lib.txt", "b\n")
    t.write("u.txt", f"{t.tmp}\n")
    before = t.worktree()
    t.write(t.clock, "0\n")
    there = set(t.tmp.iterdir())
    copy = copied(t)
    t.assertEqual(copy.parent.resolve(), t.tmp.resolve())
    t.equal(holding(set(t.tmp.iterdir()) - there - {copy}, str(t.tmp)), [])
    outside(t, copy)
    for name in ("lib.txt", "u.txt", "README.md", "core/tests/a.rs"):
        t.assertEqual(read(copy / name), read(t.proj / name))
    t.assertFalse((copy / ".claude/build/state").exists())
    t.append(copy / "lib.txt", "fault\n")
    t.equal(t.worktree(), before)


# A same-size rewrite with the old mtime, as old as the index: only git's racy check
# sees it, and it is copied.
@case("copy: holds a rewrite only git's racy check sees")
def _(t: Fixture) -> None:
    t.pr_base()
    t.git("config", "core.trustctime", "false")
    path = t.proj / "lib.txt"
    old = (1_577_836_800, 1_577_836_800)
    t.write(path, "a\n")
    os.utime(path, old)
    t.commit("lib")
    t.write(path, "b\n")
    os.utime(path, old)
    os.utime(t.proj / ".git" / "index", old)
    t.assertEqual(read(copied(t) / "lib.txt"), "b\n")


WHEEL = "demo-1.0-py3-none-any.whl"
RECORD = "demo-1.0.dist-info/RECORD"
WHEEL_FILES = {
    "demo/__init__.py": "",
    "demo-1.0.dist-info/METADATA": (
        "Metadata-Version: 2.1\nName: demo\nVersion: 1.0\n"
    ),
    "demo-1.0.dist-info/WHEEL": (
        "Wheel-Version: 1.0\nGenerator: t\nRoot-Is-Purelib: true\nTag: py3-none-any\n"
    ),
}


def wheel_base(t: Fixture) -> str:
    """Start a branch with a wheel to install; return the pip command that does.

    target/ is ignored on main; the working tree's target/python holds a pure-Python
    wheel, target/bin a demo tool; a commit, a modified, a staged and an untracked file.
    """
    t.pr_base()
    t.append(".gitignore", "target/\n")
    t.write("lib.txt", "a\n")
    t.write("mod.txt", "m\n")
    t.commit("lib")
    t.publish()
    t.append("mod.txt", "b\n")
    t.write("staged.txt", "s\n")
    t.git("add", "staged.txt")
    t.write("u.txt", "u\n")
    wheels = t.proj / "target" / "python"
    wheels.mkdir(parents=True)
    with zipfile.ZipFile(wheels / WHEEL, "w") as wheel:
        for name, text in WHEEL_FILES.items():
            wheel.writestr(name, text)
        wheel.writestr(RECORD, "".join(f"{n},,\n" for n in [*WHEEL_FILES, RECORD]))
    t.script(t.proj / "target" / "bin" / "demo", "#!/bin/sh\necho demo\n")
    venv = t.tmp / "venv"
    done = t.call(sys.executable, "-m", "venv", str(venv))
    t.assertEqual(done.code, 0, done.text)
    return (
        f"{venv}/bin/python -m pip install -q --disable-pip-version-check --no-index"
        " -f target/python"
    )


def repository(t: Fixture) -> tuple[str, ...]:
    """Return the working tree's git status, index, refs and HEAD."""
    return (
        t.git("status", "--porcelain"),
        t.git("ls-files", "-s"),
        t.git("for-each-ref"),
        t.git("symbolic-ref", "HEAD"),
        t.git("rev-parse", "HEAD"),
    )


@case(
    "copy: lists the files git ls-files lists, installs the wheels and leaves the"
    " repository unchanged",
)
def _(t: Fixture) -> None:
    pip = wheel_base(t)
    listed = t.git("ls-files")
    before = repository(t)
    copy = copied(t)
    outside(t, copy)
    t.assertEqual(t.git("ls-files", cwd=copy), listed)
    into = t.tmp / "site"
    line = f'{pip} --target "$1" demo'
    done = t.call("sh", "-c", line, "_", str(into), cwd=copy)
    t.assertEqual(done.code, 0, done.text)
    t.assertTrue((into / "demo" / "__init__.py").is_file())
    done = t.call("sh", "-c", "target/bin/demo", cwd=copy)
    t.assertEqual((done.code, done.out), (0, "demo\n"), done.err)
    t.append(copy / "lib.txt", "fault\n")
    t.call("git", "status", cwd=copy)
    t.equal(repository(t), before)


# The test command records git ls-files, each install's status and the tool's output
# from inside unneeded's copy.
@case(
    "unneeded: its copy lists the files git ls-files lists and installs the wheels",
)
def _(t: Fixture) -> None:
    pip = wheel_base(t)
    listed = t.git("ls-files")
    line = (
        f'git ls-files >"{t.tmp}/got"; {pip} --target "{t.tmp}/site$$" demo'
        f' >/dev/null 2>&1; echo $? >>"{t.tmp}/pip";'
        f' target/bin/demo >>"{t.tmp}/demo"'
    )
    t.hook("unneeded", line)
    t.assertEqual(read(t.tmp / "got"), f"{listed}\n")
    t.equal(set(lines(read(t.tmp / "pip"))), {"0"})
    t.equal(set(lines(read(t.tmp / "demo"))), {"demo"})


Copies = tuple[pathlib.Path, pathlib.Path]


def two(t: Fixture) -> Copies:
    """Make two copies."""
    return copied(t), copied(t)


def kept(t: Fixture, copies: Copies) -> None:
    """Assert that both copies still hold README.md."""
    for copy in copies:
        t.assertTrue((copy / "README.md").is_file(), str(copy))


def gone(t: Fixture, copies: Copies) -> None:
    """Assert that neither the copies nor their record exist."""
    for path in (*copies, t.dir / "copies"):
        t.assertFalse(path.exists(), str(path))


# It refuses, removing nothing, any other path, the same copy spelled otherwise
# included.
@case("copy done: removes a printed copy and no other path")
def _(t: Fixture) -> None:
    t.pr_base()
    first, second = two(t)
    foreign = t.tmp / "foreign"
    foreign.mkdir()
    t.git("init", "-q", cwd=foreign)
    for given in (
        [str(foreign)],
        [f"{first}/"],
        [f"{first}/."],
        [str(t.proj)],
        [],
    ):
        done = t.hook("copy", "done", *given)
        t.assertNotEqual(done.code, 0, f"{given}")
        t.assertTrue(done.err, f"{given}")
    kept(t, (first, second))
    t.assertTrue((foreign / ".git").is_dir())
    t.assertTrue((t.proj / "README.md").is_file())
    t.says(0, "", "copy", "done", str(first))
    t.assertFalse(first.exists())
    t.assertTrue((second / "README.md").is_file())
    # With no .claude/build yet.
    shutil.rmtree(t.dir)
    copy = copied(t)
    t.says(0, "", "copy", "done", str(copy))
    t.assertFalse(copy.exists())


# Gone once check exits, and once a signal ends it (signals at their default action in
# a process group of its own, as an outer limit sends them). The check line records the
# copy's path in copy.WHY.
@case("check: a copy its command makes is gone when it exits")
def _(t: Fixture) -> None:
    make = shlex.join(command(("copy",), ""))
    for why in ("exit", "HUP", "INT", "TERM"):
        path = t.tmp / f"copy.{why}"
        then = f"xargs test -d <{path}" if why == "exit" else "sleep 30"
        line = f"{make} >{path}.new && mv {path}.new {path} && {then}"
        t.reset(f"status: working\ncheck: {line}\n")
        t.write("README.md", "a\n")
        t.commit("a")
        if why == "exit":
            t.check(0)
        else:
            running = t.start_hook("check", signals="HUP INT TERM", group=True)
            t.until_file(path)
            kill_group(running.pid, why)
            running.wait()
        copy = read(path).removesuffix("\n")
        t.assertTrue(copy, why)
        t.assertFalse(pathlib.Path(copy).exists(), why)


def merges(t: Fixture, head: str) -> None:
    """Assert that `merge` labels, then squash-merges exactly `head`."""
    t.gh_log.unlink(missing_ok=True)
    t.says(0, "", "merge")
    calls = [
        line
        for line in lines(read(t.gh_log))
        if line.startswith("pr merge ") or "-label auto-merged" in line
    ]
    t.assertEqual(len(calls), 2, f"{calls}")
    t.assertIn("--add-label auto-merged", calls[0])
    t.matches(calls[1], "^pr merge .*--squash")
    t.matches(calls[1], f"^pr merge .*--match-head-commit {head}")


def beside(t: Fixture, says: str, state: str | None = None) -> Copies:
    """Make two copies in a new repository whose gh prints `says`."""
    t.reset(state)
    t.gh_says(says, 0, "")
    t.write(t.tmp / "gh.title", "Copies go\n")
    t.write("README.md", "a\n")
    t.commit("a")
    return two(t)


# Kept by a refusing stop and gone once the stop ending the build passes; gone once next
# exits, 0 or not, or start N exits with the state naming another build; kept by start N
# with the state naming N.
@case("copies: none left once a build ends or the next starts")
def _(t: Fixture) -> None:
    t.pr_base()
    t.append("README.md", "more\n")
    head = t.pr_ready()
    copies = two(t)
    t.stop(2, r"hook\.py merge")
    kept(t, copies)
    merges(t, head)
    t.stop(0)
    t.assertEqual(read(t.dir / "done"), read(t.state))
    gone(t, copies)
    for code, says in ((0, "5 false\n"), (1, "2 true\n")):
        copies = beside(t, says)
        t.says(code, "", "next")
        gone(t, copies)
    copies = beside(t, "false\n", "status: working\nissue: 7 t\n")
    t.says(0, "", "start", "40")
    gone(t, copies)
    copies = beside(t, "true\n", "status: working\nissue: 40 t\n")
    t.says(0, "", "start", "40")
    kept(t, copies)
