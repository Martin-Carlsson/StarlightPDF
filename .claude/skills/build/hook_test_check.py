"""`check`: results, declared inputs, overlapping runs, the type-check and the lints."""

import os
import re
import shutil
from collections.abc import Mapping

from hook_test_base import (
    BASE,
    ROOT,
    TYPECHECK,
    URL,
    Fixture,
    Run,
    case,
    kill,
    lines,
    read,
)


def lists(t: Fixture, line: str) -> None:
    """Assert that `line` is one of the results."""
    t.assertIn(line, lines(read(t.results)))


@case("check: records every result")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\ncheck: false\ncheck: test -f marker\n")
    t.write("marker", "")
    t.check(1, "fail false")
    t.equal(t.recorded(), ["pass true", "fail false", "pass test -f marker"])
    t.assertFalse(t.refusals.exists())


@case("check: records a backslash intact")
def _(t: Fixture) -> None:
    line = r"printf 'a\n' | grep -qx a"
    t.reset(f"status: working\ncheck: {line}\n")
    t.assertIn(f"pass {line}", lines(t.check(0).text))
    lists(t, f"pass {line}")
    t.reviewed()
    t.stop(2, "pr:")


# The main session learns which check failed, never its output.
@case("check: hides a failing check's output")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: cat secret; false\n")
    t.write("secret", "leaked-output\n")
    done = t.check(1, "fail cat secret; false")
    t.assertNotIn("leaked-output", done.text)


@case("check: commands get no stdin")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: read x\n")
    t.check(1, "fail read x", stdin="a line\n")


@case("check: no state fails")
def _(t: Fixture) -> None:
    t.reset()
    t.check(1, "no build")


# Checks on named tests of one suite run the suite once; each check is its own.
SUITE = """echo run >>"$(dirname "$0")/suite.count"
for t in p01 p02 p03 p04 p05 p06 p07 p08 p09; do echo "test $t ... ok"; done
for t in f01 f02 f03 f04; do echo "test $t ... FAILED"; done
exit 1
"""
# p01 f01 p02 p03 f02 p04 p05 p06 f03 p07 p08 f04 p09
ORDER = (
    *(("pass", 1), ("fail", 1), ("pass", 2), ("pass", 3), ("fail", 2)),
    *(("pass", 4), ("pass", 5), ("pass", 6), ("fail", 3)),
    *(("pass", 7), ("pass", 8), ("fail", 4), ("pass", 9)),
)


@case("one suite run serves many checks", "results list every check")
def _(t: Fixture) -> None:
    suite = t.tmp / "suite.sh"
    t.write(suite, SUITE)
    want = [
        f"{result} sh {suite} 2>&1 | grep -q '{result[0]}{number:02} ... ok'"
        for result, number in ORDER
    ]
    want += [f"fail false && sh {suite} | wc -{option}" for option in "lc"]
    checks = [f"check: {line[len('pass ') :]}\n" for line in want]
    t.reset("status: working\n" + "".join(checks))
    t.check(1)
    t.has_lines(t.tmp / "suite.count", 1)
    t.equal(t.recorded(), want)


@case("check fetches main from origin")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    moved = t.tmp / "moved.git"
    shutil.copytree(BASE / "origin.git", moved)
    t.git("remote", "set-url", "origin", str(moved))
    more = t.git("commit-tree", "-m", "more", "-p", "main", "main^{tree}", cwd=moved)
    t.git("update-ref", "refs/heads/main", more, cwd=moved)
    t.hook("check")
    t.assertEqual(t.git("rev-parse", "origin/main"), more)


@case("check fails when the fetch fails")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    t.git("remote", "set-url", "origin", str(t.tmp / "missing.git"))
    done = t.hook("check")
    t.assertNotEqual(done.code, 0)
    t.matches(done.text, "(?i)fetch")


# A check ending "# inputs: PATHS" reruns only once those paths change; one without,
# once any file does.


@case("check: unchanged declared inputs are not rerun and still listed")
def _(t: Fixture) -> None:
    ran = t.tmp / "in"
    line = f"echo >>{ran}; test -f in.txt # inputs: in.txt"
    t.reset(f"status: working\ncheck: {line}\n")
    t.write("in.txt", "a\n")
    t.check(0)
    t.write("other.txt", "b\n")
    t.check(0)
    t.has_lines(ran, 1)
    lists(t, f"pass {line}")
    t.write("in.txt", "b\n")
    t.check(0)
    t.has_lines(ran, 2)
    t.append(t.state, f"check: echo >>{t.tmp}/none # inputs: none.txt\n")
    t.check(0)
    t.check(0)
    t.has_lines(t.tmp / "none", 2)
    group_reruns(t)
    # A failed check stays a failure.
    line = "test -f nope.txt # inputs: in.txt"
    t.append(t.state, f"check: {line}\n")
    t.assertNotEqual(t.hook("check").code, 0)
    t.assertNotEqual(t.hook("check").code, 0)
    lists(t, f"fail {line}")


def group_reruns(t: Fixture) -> None:
    """Assert that a group reruns whole when one of its checks is stale."""
    suite = t.tmp / "s.sh"
    t.write(suite, "echo x\n")
    t.write("two.txt", "a\n")
    for name, path in (("g1", "in.txt"), ("g2", "two.txt")):
        line = f"check: sh {suite} | cat >>{t.tmp}/{name} # inputs: {path}\n"
        t.append(t.state, line)
    t.check(0)
    t.check(0)
    t.has_lines(t.tmp / "g1", 1)
    t.write("two.txt", "b\n")
    t.check(0)
    t.has_lines(t.tmp / "g1", 2)
    t.has_lines(t.tmp / "g2", 2)


@case("check: a check without declared inputs reruns on any change")
def _(t: Fixture) -> None:
    ran = t.tmp / "any"
    t.reset(f"status: working\ncheck: echo >>{ran}\n")
    t.check(0)
    t.check(0)
    t.has_lines(ran, 1)
    t.write("other.txt", "b\n")
    t.check(0)
    t.has_lines(ran, 2)
    lists(t, f"pass echo >>{ran}")


# Logs its PID to b/runs, then waits for b/go.N, N its run number.
BLOCK = """b=$(dirname "$0")/b
echo "$$" >>"$b/runs"
n=$(($(wc -l <"$b/runs")))
w=0
while [ ! -e "$b/go.$n" ] && [ "$w" -lt 600 ]; do
  sleep 0.1
  w=$((w + 1))
done
"""


def blocking(t: Fixture) -> None:
    """Start a build whose second check blocks; it has no runs yet."""
    t.reset(f"status: working\ncheck: true\ncheck: sh {t.tmp}/block.sh\n")
    t.write(t.tmp / "block.sh", BLOCK)
    t.write(t.tmp / "b" / "runs", "")


@case("overlapping check refuses", "overlapped check ends whole")
def _(t: Fixture) -> None:
    blocking(t)
    runs = t.tmp / "b" / "runs"
    first = t.start_hook("check")
    t.until(lambda: bool(read(runs)), "the first run")
    second = t.start_hook("check")
    t.until(
        lambda: second.process.poll() is not None or read(runs).count("\n") > 1,
        "the second check's end or run",
    )
    t.assertNotEqual(t.hook("check").code, 0)
    t.write(runs.parent / "go.1", "")
    whole = first.wait()
    t.write(runs.parent / "go.2", "")
    refused = second.wait()
    t.assertNotEqual(refused.code, 0)
    t.matches(refused.text, "(?i)progress")
    t.has_lines(runs, 1)
    want = ["pass true", f"pass sh {t.tmp}/block.sh"]
    t.assertEqual(whole.code, 0)
    t.assertEqual(whole.text, "".join(f"{line}\n" for line in want))
    t.equal(t.recorded(), want)
    trees = [x for x in lines(read(t.results)) if re.match("tree [0-9a-f]", x)]
    t.assertEqual(len(trees), 1)


@case("check after killed run goes ahead")
def _(t: Fixture) -> None:
    blocking(t)
    runs = t.tmp / "b" / "runs"
    killed = t.start_hook("check")
    t.until(lambda: read(runs).endswith("\n"), "the first run")
    kill(killed.pid, "KILL")
    kill(int(lines(read(runs))[0]), "KILL")
    killed.wait()
    t.write(runs.parent / "go.2", "")
    t.check(0)


# The cap counts refusals since the checks last ran.
@case("check: resets the refusal count")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: false\n")
    t.write(t.refusals, "29\n")
    t.check(1, "fail false")
    t.assertFalse(t.refusals.exists())


@case("check: finds the repository root from a subdirectory")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: test -f marker\n")
    t.write("marker", "")
    sub = t.proj / "sub"
    sub.mkdir()
    done = t.check(0, unset="CLAUDE_PROJECT_DIR", cwd=sub)
    t.assertIn("pass test -f marker", lines(done.out))


# A file created since the last check is there for the checks of the next one.
@case("check: git ls-files lists a new file that git does not ignore")
def _(t: Fixture) -> None:
    listed = t.tmp / "listed"
    t.reset(f"status: working\ncheck: git ls-files >{listed}\n")
    t.write("new.txt", "n\n")
    t.check(0)
    t.assertIn("new.txt", lines(read(listed)))


# Beside a new file, an unstaged change and an unstaged deletion.
@case("check: leaves ignored files untracked and git diff --cached unchanged")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true\n")
    t.append(".gitignore", "ignored.txt\n")
    t.write("t.txt", "a\n")
    t.write("gone.txt", "g\n")
    t.commit("base")
    t.write("ignored.txt", "i\n")
    t.write("new.txt", "n\n")
    t.write("t.txt", "b\n")
    t.git("add", "t.txt")
    t.write("t.txt", "c\n")
    (t.proj / "gone.txt").unlink()
    before = t.git("diff", "--cached")
    t.check(0)
    t.assertEqual(t.git("diff", "--cached"), before)
    tracked = ("ls-files", "--error-unmatch", "ignored.txt")
    t.assertNotEqual(t.call("git", *tracked, cwd=t.proj).code, 0)


# A build that changes .claude/mods fails while the type-check fails.


def mods_base(t: Fixture, state: str) -> None:
    """Start a build on an origin of its own whose main has a failing type-check."""
    t.reset(state)
    t.typecheck(1)
    t.commit("base")
    origin = str(t.tmp / "mods.git")
    t.git("init", "-q", "--bare", "-b", "main", origin, cwd=t.tmp)
    t.git("remote", "set-url", "origin", origin)
    t.publish()


@case(
    "check: failing type-check fails a mods change",
    "stop refuses while the type-check fails",
)
def _(t: Fixture) -> None:
    mods_base(t, f"status: working\ncheck: true\npr: {URL}\ncomment: {URL}#c\n")
    t.write(".claude/mods/new.ts", "x\n")
    t.check(1)
    t.stop(2, f"not passing: {re.escape(TYPECHECK)}")


@case("check: failing type-check fails with its own check line")
def _(t: Fixture) -> None:
    mods_base(t, f"status: working\ncheck: true\ncheck: {TYPECHECK}\n")
    t.write(".claude/mods/new.ts", "x\n")
    t.check(1)


@case("check: type-check skipped when mods are unchanged")
def _(t: Fixture) -> None:
    mods_base(t, "status: working\ncheck: true\n")
    t.write("other", "x\n")
    t.check(0, "pass true")


# Files both the build and main changed since their merge base fail the check.


@case("check: names files changed on both sides")
def _(t: Fixture) -> None:
    t.pr_base()
    t.append("README.md", "branch\n")
    t.commit("branch")
    t.append("tests/b.txt", "branch\n")
    t.main_changes("README.md", "tests/b.txt", "core/tests/a.rs")
    done = t.check(1, "README.md")
    t.assertIn("tests/b.txt", done.out)
    t.assertNotIn("core/tests/a.rs", done.out)
    t.assertNotEqual(t.hook("check", "all").code, 0)
    t.bash(2, r"hook\.py check", "gh pr create --fill")
    t.lacks(t.stop(2).text, r"hook\.py merge")
    t.commit("y")
    t.git("fetch", "-q", "origin", "main")
    t.git("merge", "-q", "-X", "ours", "--no-edit", "origin/main")
    t.check(0, "pass true")
    t.reviewed()
    t.stop(2, r"hook\.py merge")
    t.append("README.md", "more\n")
    t.check(0, "pass true")


@case("check: passes when main shares no file or is merged")
def _(t: Fixture) -> None:
    t.pr_base()
    t.append("README.md", "branch\n")
    t.commit("branch")
    t.main_changes("tests/b.txt")
    t.check(0, "pass true")


# A changed file's lint or type error fails plain `check`, naming the tool and the file,
# with the real tools.

LINTING = (
    *("ci", "tests/ci", "ruff.toml", "bindings/python/requirements-dev.txt"),
    *("bindings/javascript/.prettierrc.json", ".claude/mods/.prettierrc.json"),
)


def lint_base(t: Fixture) -> None:
    """Do as `pr_base`, main also holding this repository's ci/ and lint configs."""
    t.pr_base()
    for name in LINTING:
        source, target = ROOT / name, t.proj / name
        target.parent.mkdir(parents=True, exist_ok=True)
        if source.is_dir():
            shutil.copytree(source, target, symlinks=True)
        else:
            shutil.copy(source, target)
    t.append(".gitignore", "/target\n__pycache__/\n")
    # Without a finding, as an area lints every file.
    t.write(".claude/mods/typecheck.py", '"""Doc."""\n')
    (t.proj / "target").symlink_to(ROOT / "target")
    t.commit("lint-base")
    t.publish()


def linted(
    t: Fixture,
    path: str,
    text: str,
    *,
    commit: bool = False,
    env: Mapping[str, str] | None = None,
) -> Run:
    """Run `check` where the build adds `path`, committed if asked."""
    lint_base(t)
    t.write(path, text)
    if commit:
        t.commit("lint")
    return t.hook("check", env=env or {})


def names(t: Fixture, done: Run, tool: str, *found: str) -> None:
    """Assert that `check` failed naming `tool` and printing each of `found`."""
    t.assertNotEqual(done.code, 0)
    t.assertIn(tool, done.text.lower())
    for text in found:
        t.assertIn(text, done.text)


# Each error only its tool reports; `found` holds the diagnostic as that tool prints it.


@case("check: names ruff and the changed file with a ruff error")
def _(t: Fixture) -> None:
    path = "tools/unused.py"
    done = linted(t, path, '"""Doc."""\n\nimport os\n', commit=True)
    names(t, done, "ruff", path, "F401", f"--> {path}:3:8")


@case("check: names ruff format and the changed file it would reformat")
def _(t: Fixture) -> None:
    path = "tools/spacing.py"
    done = linted(t, path, '"""Doc."""\n\nX = [1,2]\n')
    names(t, done, "ruff format", path, "unformatted:", f"--> {path}:3:")


@case("check: names mypy and the changed file with a type error")
def _(t: Fixture) -> None:
    path = "ci/typed.py"
    done = linted(t, path, '"""Doc."""\n\nX: int = "a"\n', commit=True)
    names(t, done, "mypy", path, f"{path}:3: error:")
    # The other two groups, in one run without mypy itself, so each fails at once.
    lint_base(t)
    (t.proj / "ci" / "mypy.sh").unlink()
    t.write("tests/corpus-generators/g.py", '"""Doc."""\n')
    t.write("bindings/python/tests/test_g.py", '"""Doc."""\n')
    t.hook("check")
    lists(t, "fail sh ci/mypy.sh - tests/corpus-generators")
    t.matches(read(t.results), r"^fail sh ci/mypy\.sh - .* bindings/python/tests ")


@case("check: names shellcheck and the changed file with a shellcheck error")
def _(t: Fixture) -> None:
    path = "tools/unquoted.sh"
    done = linted(t, path, "#!/bin/sh\necho $1\n")
    names(t, done, "shellcheck", path, f"In {path} line 2:", "SC2086")


# Where CI is set, Prettier colors its output unless told not to.
@case("check: names Prettier and the changed file it would reformat")
def _(t: Fixture) -> None:
    path = "bindings/javascript/spacing.js"
    done = linted(t, path, "const a = {b:1}\n", env={"CI": "true"})
    names(t, done, "prettier", path, f"[warn] {path}")


# As in the shell area; ci/licenses.sh unchanged, ruff.sh does not run.
@case("check: passes a changed shell file sourcing an unchanged one")
def _(t: Fixture) -> None:
    text = "#!/bin/sh\n# shellcheck source=ci/lib.sh\n. ci/lib.sh\n"
    done = linted(t, "tools/sources.sh", text)
    t.assertEqual(done.code, 0, done.text)
    t.assertNotIn("ci/check/ruff.sh", read(t.results))


# As the ruff area checks it: an import not at the top (E402).
@case("check: names ruff and the Python of a changed ci/licenses.sh")
def _(t: Fixture) -> None:
    lint_base(t)
    path = t.proj / "ci" / "licenses.sh"
    text = read(path)
    t.matches(text, "^PY$")
    t.write(path, re.sub("(?m)^PY$", "import os\nPY", text))
    done = t.hook("check")
    t.assertNotEqual(done.code, 0)
    t.assertIn("ci/licenses.py", done.text)


# Rust lints, with a stub cargo: it logs its arguments to cargo.log and, where each line
# of cargo.fail is a word of them, prints "finding of SUBCOMMAND" and exits 1.
CARGO = """#!/bin/sh
t=$(dirname "$0")/..
echo "$*" >>"$t/cargo.log"
[ -f "$t/cargo.fail" ] || exit 0
while IFS= read -r w; do
  case " $* " in
    *" $w "*) ;;
    *) exit 0 ;;
  esac
done <"$t/cargo.fail"
echo "finding of $1"
exit 1
"""


def rust_base(t: Fixture) -> None:
    """Do as `lint_base`, main also holding a workspace of two crates."""
    lint_base(t)
    t.script(t.tmp / "cargo" / "cargo", CARGO)
    t.write("Cargo.toml", '[workspace]\nmembers = ["core", "bindings/javascript"]\n')
    t.write("core/Cargo.toml", '[package]\nname = "starlightpdf"\n')
    package = '[package]\nname = "starlightpdf-javascript"\n'
    t.write("bindings/javascript/Cargo.toml", package)
    t.commit("crates")
    t.publish()


def rust_check(t: Fixture) -> Run:
    """Run `check` with the stub cargo."""
    path = f"{t.tmp / 'cargo'}{os.pathsep}{t.env['PATH']}"
    return t.hook("check", env={"PATH": path})


@case(
    "check: a crate cargo fmt would reformat fails with the command and output on"
    " stderr",
)
def _(t: Fixture) -> None:
    rust_base(t)
    t.write("core/src/x.rs", "fn a() {}\n")
    t.write(t.tmp / "cargo.fail", "fmt\n")
    done = rust_check(t)
    t.assertNotEqual(done.code, 0)
    t.matches(done.err, "cargo fmt .*-p starlightpdf( |$)")
    t.assertIn("finding of fmt", done.err)


def clippy_finds(t: Fixture, path: str, word: str, crate: str) -> None:
    """Assert that `check` names clippy and `crate` where clippy fails with `word`."""
    t.append(path, f"// {word}\n")
    t.write(t.tmp / "cargo.fail", f"clippy\n{word}\n")
    done = rust_check(t)
    t.assertNotEqual(done.code, 0)
    t.matches(done.text, f"clippy.*{crate}([^-]|$)")


# Each of core's feature sets and the binding's wasm target.
@case(
    "check: a clippy finding under any feature set or target of the area fails naming"
    " clippy and the crate",
)
def _(t: Fixture) -> None:
    rust_base(t)
    core = "core/src/x.rs"
    t.write(core, "fn a() {}\n")
    t.assertEqual(rust_check(t).code, 0)
    clippy_finds(t, core, "--no-default-features", "starlightpdf")
    clippy_finds(t, core, "work-count", "starlightpdf")
    binding = "bindings/javascript/src/x.rs"
    clippy_finds(t, binding, "wasm32-unknown-unknown", "starlightpdf-javascript")


@case("check: no changed .rs file of a linted crate runs no Rust lint")
def _(t: Fixture) -> None:
    rust_base(t)
    t.append("README.md", "more\n")
    t.write("unlinted/Cargo.toml", '[package]\nname = "unlinted"\n')
    t.write("unlinted/src/a.rs", "fn a() {}\n")
    done = rust_check(t)
    t.assertEqual(done.code, 0, done.text)
    t.assertFalse((t.tmp / "cargo.log").exists())
