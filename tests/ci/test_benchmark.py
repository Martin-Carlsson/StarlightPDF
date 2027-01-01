"""Runs the benchmark area in a repository of two commits with a `cargo` stub.

No clock: a case's stub program prints fixed nanoseconds.
"""

import dataclasses
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
# The cases of issue 443.
CASES = (
    "save",
    "pages",
    "content",
    "text",
    "fills",
    "shapes",
    "strokes",
    "text-render",
    "image-stored",
    "image-flate",
    "image-paeth",
    "inflate",
)
PARTS = ("1/2", "2/2")
ENV = {
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "a",
    "GIT_AUTHOR_EMAIL": "a@example.invalid",
    "GIT_AUTHOR_DATE": "2026-12-01T00:00:00Z",
    "GIT_COMMITTER_NAME": "a",
    "GIT_COMMITTER_EMAIL": "a@example.invalid",
    "GIT_COMMITTER_DATE": "2026-12-01T00:00:00Z",
}
# Builds core/src/BIN of the tree it runs in, an sh script, if there; records each
# build and each run of a case with the bytes of its input. With a pipe `meet`, a tree's
# build of `save` fails unless the other tree's runs at the same time.
CARGO = r"""#!/bin/sh
set -eu
if [ "$1" != build ]; then
  echo "cargo stub: no $1" >&2
  exit 1
fi
bin='' profile=debug last=''
for arg; do
  if [ "${last}" = --bin ]; then bin=${arg}; fi
  if [ "${arg}" = --release ]; then profile=release; fi
  last=${arg}
done
tree=$(pwd -P)
# In one write, as builds run at the same time.
printf '%s\t%s\t%s\t%s\t%s\t%s\n' "${tree}" "${bin}" "$(cat Cargo.lock)" \
  "$(cat Cargo.toml)" "$(cat benchmark/Cargo.toml)" "$*" >>"${STUB_DIR}/builds"
if [ "${bin}" = save ] && [ -p "${STUB_DIR}/meet" ]; then
  case $(cat Cargo.lock) in
    *head) timeout 60 cat "${STUB_DIR}/meet" ;;
    *) timeout 60 tee "${STUB_DIR}/meet" </dev/null ;;
  esac
fi
if [ ! -f "core/src/${bin}" ]; then
  echo "error: could not compile \`benchmark\` (bin \"${bin}\")" >&2
  exit 101
fi
out=${CARGO_TARGET_DIR:-target}/${profile}
mkdir -p "${out}"
cp "core/src/${bin}" "${out}/${bin}.sh"
echo "${tree}" >"${out}/${bin}.tree"
ln -f "${STUB_DIR}/program" "${out}/${bin}"
"""
# Every binary: a hard link, as macOS is slow to start a new file.
PROGRAM = r"""#!/bin/sh
if [ "${0##*/}" != inputs ]; then
  input=$(cat "$1") || exit 1
  printf '%s\t%s\t%s\n' "${0##*/}" "$(cat "$0.tree")" "${input}" >>"${STUB_DIR}/runs"
fi
. "$0.sh"
"""
# Writes other bytes each time it runs.
INPUTS = f"""set -eu
echo >>"${{STUB_DIR}}/inputs"
for case in {" ".join(CASES)}; do
  echo "${{case}}" $(wc -l <"${{STUB_DIR}}/inputs") >"$1/${{case}}.pdf"
done
"""
UNIT = 1_000_000  # Nanoseconds.
BROKEN = "exit 1"
# The sh script of each case; None: it does not build.
Programs = dict[str, str | None]


@dataclasses.dataclass(frozen=True)
class Build:
    """A build: its tree, binary, that tree's files and the arguments."""

    tree: str
    binary: str
    lock: str
    manifest: str
    benchmark: str
    args: str


@dataclasses.dataclass(frozen=True)
class Run:
    """A case's run: the tree that built it and its input."""

    case: str
    tree: str
    content: str


@dataclasses.dataclass(frozen=True)
class Done:
    """The area's run in the repository at `root`."""

    root: str
    status: int
    output: str
    builds: list[Build]
    runs: list[Run]

    def numbers(self, case: str) -> list[str]:
        """Return the decimal numbers of each line naming `case`, a space between."""
        return [decimals(line) for line in self.lines(case)]

    def lines(self, case: str) -> list[str]:
        """Return the output's lines naming `case`."""
        name = re.compile(rf"(?<![\w./-]){case}(?![\w./-]*\w)")
        return [line for line in self.output.splitlines() if name.search(line)]


def decimals(line: str) -> str:
    """Return the decimal numbers of `line`, a space between."""
    words = re.sub(r"[^\d.]", " ", line).split()
    return " ".join(word for word in words if re.fullmatch(r"\d+\.\d+", word))


def prints(nanoseconds: int) -> str:
    """Return a program that prints `nanoseconds`."""
    return f"echo {nanoseconds}"


def rounds(side: str, tenths: str) -> str:
    """Return a program that prints each of `tenths` of UNIT in turn."""
    count = f'"${{STUB_DIR}}/{side}"'
    return f"""echo >>{count}
set -- {tenths}
shift $((($(wc -l <{count}) - 1) % $#))
echo "${{1}}00000\""""


SAME: Programs = {case: prints(UNIT) for case in CASES}


def rows(path: pathlib.Path) -> list[list[str]]:
    """Return the tab-separated rows of `path`, none if it is not there."""
    text = path.read_text(encoding="utf-8") if path.exists() else ""
    return [line.split("\t") for line in text.splitlines()]


def commit(root: pathlib.Path, name: str, programs: Programs) -> None:
    """Commit `programs`, and `name` in the files the trees are told apart by."""
    source = root / "core" / "src"
    shutil.rmtree(source, ignore_errors=True)
    source.mkdir(parents=True)
    (root / "benchmark").mkdir(exist_ok=True)
    for file in ("Cargo.lock", "Cargo.toml", "benchmark/Cargo.toml"):
        (root / file).write_text(f"# {name}\n", encoding="utf-8")
    for case, program in programs.items():
        if program is not None:
            (source / case).write_text(f"{program}\n", encoding="utf-8")
    for command in (["add", "-A"], ["commit", "-q", "-m", name]):
        subprocess.run(  # noqa: S603 arguments are this test's
            ["git", *command], cwd=root, env={**os.environ, **ENV}, check=True
        )


def benchmark(
    base: Programs,
    head: Programs,
    revision: str = "HEAD^",
    *part: str,
    meet: bool = False,
) -> Done:
    """Run the area on commit `head`, whose parent is `base`, with BASE `revision`."""
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp).resolve() / "work"
        shutil.copytree(ROOT / "ci", root / "ci")
        stub = root.parent / "stub"
        stub.mkdir()
        for name, script in (("cargo", CARGO), ("program", PROGRAM)):
            (stub / name).write_text(script, encoding="utf-8")
            (stub / name).chmod(0o755)
        if meet:
            subprocess.run(["mkfifo", "meet"], cwd=stub, check=True)
        env = {**os.environ, **ENV}
        subprocess.run(["git", "init", "-q"], cwd=root, env=env, check=True)
        commit(root, "base", base)
        commit(root, "head", {**head, "inputs": INPUTS})
        done = subprocess.run(  # noqa: S603 arguments are this test's
            [sys.executable, "ci/check.py", "benchmark", *part],
            cwd=root,
            env={
                **env,
                "PATH": f"{stub}{os.pathsep}{os.environ['PATH']}",
                "STUB_DIR": str(stub),
                "BASE": revision,
            },
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            check=False,
        )
        return Done(
            str(root),
            done.returncode,
            done.stdout,
            [Build(*row) for row in rows(stub / "builds")],
            [Run(*row) for row in rows(stub / "runs")],
        )


class BenchmarkTest(unittest.TestCase):
    """Each case's time on a pull request against its base commit's."""

    def test_builds_each_commit_locked_in_release(self) -> None:
        """Each case is built from each commit's own files, but one benchmark/."""
        done = benchmark(SAME, SAME)
        self.assertEqual(0, done.status, done.output)
        built = {(build.binary, build.lock) for build in done.builds}
        each = {(case, f"# {name}") for case in CASES for name in ("base", "head")}
        self.assertLessEqual(each, built)
        for build in done.builds:
            with self.subTest(build=build):
                self.assertEqual(build.lock, build.manifest)
                self.assertEqual("# head", build.benchmark)
                self.assertEqual(build.lock == "# head", build.tree == done.root)
                self.assertLessEqual({"--release", "--locked"}, {*build.args.split()})

    def test_builds_base_outside_working_tree(self) -> None:
        """Cargo merges the .cargo/config.toml of each parent of where it runs."""
        done = benchmark(SAME, SAME)
        trees = {build.tree for build in done.builds if build.lock == "# base"}
        self.assertTrue(trees, done.output)
        for tree in trees:
            self.assertFalse(pathlib.Path(tree).is_relative_to(done.root), tree)

    def test_builds_trees_concurrently(self) -> None:
        """Each tree's first build waits for the other's."""
        done = benchmark(SAME, SAME, meet=True)
        self.assertEqual(0, done.status, done.output)
        self.assertNotIn("new", done.output)

    def test_each_case_in_one_part(self) -> None:
        """A part builds, runs and prints its cases only; the parts share out all."""
        shared: list[str] = []
        for part in PARTS:
            with self.subTest(part=part):
                done = benchmark(SAME, SAME, "HEAD^", part)
                self.assertEqual(0, done.status, done.output)
                printed = [case for case in CASES if done.lines(f"{case}:")]
                ran = sorted({run.case for run in done.runs})
                self.assertEqual(" ".join(sorted(printed)), " ".join(ran))
                built = sorted(build.binary for build in done.builds)
                expected = sorted(["inputs", *printed, *printed])
                self.assertEqual(" ".join(expected), " ".join(built))
                shared += printed
        self.assertEqual(" ".join(sorted(CASES)), " ".join(sorted(shared)))

    def test_same_input_bytes(self) -> None:
        """Both commits' builds of a case read the same bytes, each case its own."""
        done = benchmark(SAME, SAME)
        inputs: set[str] = set()
        for case in CASES:
            with self.subTest(case=case):
                runs = [run for run in done.runs if run.case == case]
                trees = {run.tree for run in runs}
                self.assertEqual(2, len(trees), done.output)
                contents = {run.content for run in runs}
                self.assertEqual(1, len(contents))
                inputs |= contents
        self.assertEqual(len(CASES), len(inputs))

    def test_prints_each_case(self) -> None:
        """Each case has a line of its name, both times in ms and their ratio."""
        base: Programs = {}
        head: Programs = {}
        expected = {}
        for number, case in enumerate(CASES, 1):
            percent = 85 + 5 * number
            # In microseconds: PERCENT % of the base's is a whole number.
            times = 1100 * number, 11 * number * percent
            base[case], head[case] = (prints(1000 * time) for time in times)
            both = " ".join(f"{time // 1000}.{time % 1000:03}" for time in times)
            expected[case] = f"{both} {percent // 100}.{percent % 100:02}"
        done = benchmark(base, head)
        self.assertEqual(0, done.status, done.output)
        for case, numbers in expected.items():
            with self.subTest(case=case):
                self.assertIn(numbers, done.numbers(case))

    def test_slow_case_fails(self) -> None:
        """A ratio above 1.5 fails, named besides the case's own line; 1.5 passes."""
        for time, ratio in (
            (2 * UNIT, "2.00"),
            (UNIT * 3 // 2 + 1, "1.50"),
            (UNIT * 3 // 2, None),
        ):
            with self.subTest(time=time):
                done = benchmark(SAME, {**SAME, "save": prints(time)})
                self.assertEqual(ratio is None, done.status == 0, done.output)
                if ratio:
                    found = [line.split() for line in done.numbers("save")]
                    named = [numbers for numbers in found if ratio in numbers]
                    self.assertGreaterEqual(len(named), 2, done.output)

    def test_outlier_round_passes(self) -> None:
        """Each side's time is its fastest round."""
        base: Programs = {**SAME, "save": rounds("base", "13 10 12 11 14")}
        head: Programs = {**SAME, "save": rounds("head", "12 30 10 13 11")}
        done = benchmark(base, head)
        self.assertEqual(0, done.status, done.output)
        self.assertIn("1.000 1.000 1.00", done.numbers("save"))

    def test_new_case_passes(self) -> None:
        """A case the base cannot build or run is new: it has no ratio."""
        head = {**SAME, "pages": prints(2 * UNIT), "fills": prints(3 * UNIT)}
        done = benchmark({**SAME, "pages": None, "fills": BROKEN}, head)
        self.assertEqual(0, done.status, done.output)
        for case, time in {"pages": "2.000", "fills": "3.000"}.items():
            with self.subTest(case=case):
                new = [x for x in done.lines(case) if re.search(r"\bnew\b", x)]
                self.assertEqual(time, decimals("\n".join(new)), done.output)

    def test_broken_case_fails(self) -> None:
        """A case the pull request cannot build or run fails, new or not."""
        for base, head in (
            (prints(UNIT), BROKEN),
            (None, BROKEN),
            (prints(UNIT), None),
        ):
            with self.subTest(base=base, head=head):
                done = benchmark({**SAME, "fills": base}, {**SAME, "fills": head})
                self.assertNotEqual(0, done.status, done.output)
                self.assertTrue(done.lines("fills"), done.output)

    def test_no_pull_request_runs_each_case_once(self) -> None:
        """With this commit as the base, only it is built and each case runs once."""
        done = benchmark(SAME, SAME, "HEAD~0")
        self.assertEqual(0, done.status, done.output)
        ran = sorted(run.case for run in done.runs)
        self.assertEqual(" ".join(sorted(CASES)), " ".join(ran))
        trees = {build.tree for build in done.builds}
        self.assertEqual(done.root, " ".join(trees))
        for case in CASES:
            with self.subTest(case=case):
                self.assertIn("1.000", done.numbers(case))


if __name__ == "__main__":
    unittest.main()
