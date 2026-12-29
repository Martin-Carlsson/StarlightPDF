"""`results`: corpus files' results at the merge base and in the working tree."""

import pathlib
import shutil

from hook_test_base import IDENTITY, Fixture, Run, case, lines, read

# Logs its arguments to cargo.log and its directory to cargo.dir and "builds" a binary
# that logs each run's file to driver.log, prints "open: CORE FILE", CORE the library
# and FILE the content of the file it is given, and exits 77 where FILE is crash. Like
# cargo, it fails where the example's source is missing and rebuilds the library from
# core/src/lib.rs only where a file of core/src is newer than the library it last wrote
# in that target dir; the library takes its source's time. With cargo.missing it exits
# 1, as rustup's cargo does where the toolchain is missing. With cargo.stuck it leaves a
# read-only directory stuck holding a file in its directory and exits 101.
CARGO = r"""#!/bin/sh
t=$(dirname "$0")/..
echo "$*" >>"$t/cargo.log"
pwd >>"$t/cargo.dir"
[ ! -f "$t/cargo.missing" ] || { echo "error: toolchain is not installed" >&2; exit 1; }
[ ! -f "$t/cargo.stuck" ] || { mkdir stuck && : >stuck/f && chmod a-w stuck; exit 101; }
while [ "$1" != --example ]; do shift; done
[ -f "core/examples/$2.rs" ] || {
  echo "error: no example target named $2" >&2
  exit 101
}
r=${CARGO_TARGET_DIR:-target}/release
mkdir -p "$r/examples"
if [ ! -f "$r/lib" ] || [ -n "$(find core/src -type f -newer "$r/lib")" ]; then
  cp core/src/lib.rs "$r/lib"
  touch -r core/src/lib.rs "$r/lib"
fi
cat >"$r/examples/$2" <<END
#!/bin/sh
echo "run \$1" >>"$t/driver.log"
echo "open: $(cat "$r/lib") \$(cat "\$1")"
[ "\$(cat "\$1")" != crash ] || exit 77
END
chmod +x "$r/examples/$2"
"""
A = "tests/corpus/a.pdf"
B = "tests/corpus/b.pdf"
LIBRARY = "core/src/lib.rs"


def commit_at(t: Fixture, date: str, message: str) -> None:
    """Commit every file at `date`, the time git archive gives each file."""
    t.git("add", "-A")
    env = {"GIT_COMMITTER_DATE": date}
    line = ("git", *IDENTITY, "commit", "-qm", message)
    done = t.call(*line, cwd=t.proj, env=env)
    t.assertEqual(done.code, 0, done.text)


def results_base(t: Fixture, *, driver: bool = True) -> None:
    """Start a branch on a main that also holds a crate, committed in 2020.

    Its core/src/lib.rs is main and tests/corpus/a.pdf old; target/ is ignored; without
    `driver`, only the working tree has core/examples.
    """
    t.script(t.bin / "cargo", CARGO)
    t.pr_base()
    t.append(".gitignore", "target/\n")
    for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
        t.write(name, f"{name}\n")
    if driver:
        t.write("core/examples/results.rs", "driver\n")
    t.write(LIBRARY, "main\n")
    t.write(A, "old\n")
    commit_at(t, "2020-01-01T00:00:00Z", "results")
    t.publish()
    t.write("core/examples/results.rs", "driver\n")


def results(t: Fixture, *files: str) -> Run:
    """Run `results` from the repository root."""
    return t.hook("results", *files, cwd=t.proj)


def built_in(t: Fixture) -> list[pathlib.Path]:
    """Return the directories cargo ran in."""
    return [pathlib.Path(line) for line in lines(read(t.tmp / "cargo.dir"))]


@case("results prints both sides where the branch differs and exits 1")
def _(t: Fixture) -> None:
    results_base(t, driver=False)
    t.write(LIBRARY, "branch\n")
    done = results(t, A)
    t.assertEqual(done.code, 1, done.text)
    t.matches(done.out, "main old")
    t.matches(done.out, "branch old")
    built = built_in(t)
    t.assertTrue(built)
    for path in built:
        t.assertFalse(path.exists(), str(path))
    # diff failing itself (stdout closed) is no difference.
    done = t.hook("results", A, cwd=t.proj, closed="1")
    t.assertGreater(done.code, 2, done.text)


# The working tree's side is built last; main then moves to a commit older than that
# build.
@case("results builds the merge base from its own code after the working tree")
def _(t: Fixture) -> None:
    results_base(t)
    t.write(LIBRARY, "branch\n")
    results(t, A)
    t.write(LIBRARY, "next\n")
    commit_at(t, "2021-01-01T00:00:00Z", "next")
    t.publish()
    t.write(LIBRARY, "branch\n")
    done = results(t, A)
    t.assertEqual(done.code, 1, done.text)
    t.matches(done.out, "next old")


@case("results runs nothing again where no code or file changed")
def _(t: Fixture) -> None:
    results_base(t)
    t.write(LIBRARY, "branch\n")
    first = results(t, A)
    log = t.tmp / "driver.log"
    log.unlink(missing_ok=True)
    again = results(t, A)
    t.assertEqual((again.code, again.out), (first.code, first.out), again.err)
    t.assertFalse(log.exists())
    t.write(A, "new\n")
    results(t, A)
    t.assertTrue(read(log))


@case("results exits 0 on main with no build in progress")
def _(t: Fixture) -> None:
    results_base(t)
    shutil.rmtree(t.dir)
    t.git("checkout", "-q", "-B", "main", "origin/main")
    t.write(B, "two\n")
    done = results(t, A, B)
    t.assertEqual(done.code, 0, done.text)
    # Each result follows its own file's path.
    want = "-"
    count = 0
    for line in lines(done.out):
        if "a.pdf" in line:
            want = "main old"
        if "b.pdf" in line:
            want = "main two"
        if line.endswith((" old", " two")):
            t.assertIn(want, line)
            count += 1
    t.assertEqual(count, 2, done.out)


@case("results reads a changed file on both sides")
def _(t: Fixture) -> None:
    results_base(t)
    t.write(LIBRARY, "branch\n")
    t.write(A, "new\n")
    out = results(t, A).out
    t.matches(out, "main new")
    t.matches(out, "branch new")
    t.lacks(out, "main old|branch old")


@case("results gives a failed driver's status and runs it again")
def _(t: Fixture) -> None:
    results_base(t)
    t.write(B, "crash\n")
    t.assertRegex(results(t, A, B).out, r"b\.pdf[\s\S]*77")
    log = t.tmp / "driver.log"
    log.unlink(missing_ok=True)
    results(t, A, B)
    t.matches(read(log), r"b\.pdf")
    t.lacks(read(log), r"a\.pdf")
    # Nothing of the failed run stays in the cache.
    for path in (t.proj / "target" / "results").rglob("*"):
        if path.is_file():
            t.assertNotIn("main crash", read(path), str(path))


@case("results names a path that is no file and builds nothing")
def _(t: Fixture) -> None:
    results_base(t)
    t.write(LIBRARY, "branch\n")
    done = results(t, A, "tests/corpus/none.pdf")
    t.assertEqual(done.code, 2, done.text)
    t.matches(done.err, r"none\.pdf")
    t.assertFalse((t.tmp / "cargo.log").exists())


# 1 means the sides differ; any other failure exits over 2.
@case("results exits over 2 where a side fails with status 1")
def _(t: Fixture) -> None:
    results_base(t)
    missing, stuck = t.tmp / "cargo.missing", t.tmp / "cargo.stuck"
    t.write(missing, "")
    done = results(t, A)
    t.assertGreater(done.code, 2, done.text)
    # The extraction's removal failing keeps the status.
    missing.unlink()
    (t.tmp / "cargo.dir").unlink()
    t.write(stuck, "")
    done = results(t, A)
    for path in built_in(t):
        if (path / "stuck").exists():
            (path / "stuck").chmod(0o700)
    t.assertGreater(done.code, 2, done.text)
    stuck.unlink()
    # With no merge base, a t from the environment is no extraction.
    t.git("checkout", "-q", "--orphan", "alone")
    t.write(t.tmp / "kept" / "f", "")
    t.hook("results", A, cwd=t.proj, env={"t": str(t.tmp / "kept")})
    t.assertTrue((t.tmp / "kept" / "f").is_file())
