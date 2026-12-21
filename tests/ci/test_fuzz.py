"""Runs `sh ci/fuzz.sh AREA` in a git repository whose `main` holds a corpus.

A `cargo` stub runs each seed as libFuzzer does, taking the milliseconds the
seed's content names, or panicking on one that reads `crash`, and prints the
arguments of a fuzzing run, which, given `CRASH`, writes it as a crash file and
panics; given `SLOW`, writes it as a slow unit past the seeds; and given
`LOADED`, the content of a seed, writes that seed as a slow unit while loading.
"""

import base64
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
ENV = {
    **os.environ,
    "GIT_CONFIG_GLOBAL": os.devnull,
    "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "t",
    "GIT_AUTHOR_EMAIL": "t@example.invalid",
    "GIT_COMMITTER_NAME": "t",
    "GIT_COMMITTER_EMAIL": "t@example.invalid",
}
ENV.pop("SEED", None)
# libFuzzer's lines when given files, per seed; a fuzzing run loads the seeds in
# its directories, reporting one of 5 s or more, then prints its arguments.
CARGO = """#!/bin/sh
case " $* " in
  *" fuzz run "*) ;;
  *) exit 0 ;;
esac
while [ "$1" != run ]; do shift; done
shift 3
for arg in "$@"; do
  case ${arg} in
    -runs=*)
      seeds=$(mktemp)
      for dir in "$@"; do
        [ "${dir}" = -- ] && break
        [ ! -d "${dir}" ] || find "${dir}" -type f -exec awk 1 {} + >>"${seeds}"
      done
      if grep -qx crash "${seeds}"; then
        echo "==1== ERROR: libFuzzer: deadly signal" >&2
        exit 1
      fi
      awk '$1 >= 5000 { print "Slowest unit: 5 s:" }' "${seeds}" >&2
      dir=fuzz/artifacts/target/
      mkdir -p "${dir}"
      if command -v sha1sum >/dev/null 2>&1; then sha=sha1sum; else sha=shasum; fi
      for unit in "${LOADED-}" INITED "${SLOW-}"; do
        if [ "${unit}" = INITED ]; then
          echo "#3 INITED" >&2
        elif [ -n "${unit}" ]; then
          name=slow-unit-$(printf '%s' "${unit}" | "${sha}" | cut -d ' ' -f 1)
          printf '%s' "${unit}" >"${dir}${name}"
          echo "Slowest unit: 6 s:" >&2
          echo "artifact_prefix='${dir}'; Test unit written to ${dir}${name}" >&2
        fi
      done
      echo "Fuzzing: $*" >&2
      if [ -n "${CRASH-}" ]; then
        printf '%s' "${CRASH}" >"${dir}crash-1"
        printf '%s\n' "thread 'x' panicked at t.rs:" "read 9876543 bytes" >&2
        echo "==1== ERROR: libFuzzer: deadly signal" >&2
        echo "artifact_prefix='${dir}'; Test unit written to ${dir}crash-1" >&2
        exit 1
      fi
      exit 0
      ;;
  esac
done
for arg in "$@"; do
  [ "${arg}" = -- ] && break
  echo "Running: ${arg}" >&2
  ms=$(cat "${arg}")
  if [ "${ms}" = crash ]; then
    printf '%s\n' "thread 'x' panicked at t.rs:" "read 9876543 bytes" >&2
    echo "==1== ERROR: libFuzzer: deadly signal" >&2
    exit 1
  fi
  if [ "${ms}" -gt 5000 ]; then
    echo "==1== ERROR: libFuzzer: timeout after 5 seconds" >&2
    exit 1
  fi
  echo "Executed ${arg} in ${ms} ms" >&2
done
"""
# Run in the repository: main, then branch work.
MAIN_SH = """set -eu
git init -q -b main
git add .
git commit -q -m main
git switch -q -c work
"""
WORK_SH = "set -eu\ngit add .\ngit commit -q --allow-empty -m work\n"
# Content is the replay time in ms; each differs, so no two seeds share a blob.
MAIN = {
    "tests/corpus/alpha/fast": "8",
    "tests/corpus/alpha/kept": "37",
    "tests/corpus/beta/edited": "412",
}
TABLE = "# os: linux\narea * target 10\n"
BINS = '[package]\nname = "fuzzing"\n\n[[bin]]\nname = "target"\npath = "t.rs"\n'


def write(root: pathlib.Path, files: dict[str, str]) -> None:
    """Write `files` under `root`."""
    for name, text in files.items():
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        (root / name).write_text(text)


def run_area(
    branch: dict[str, str],
    *,
    main: dict[str, str] = MAIN,
    env: dict[str, str] | None = None,
    area: str = "area",
) -> subprocess.CompletedProcess[str]:
    """Run ci/fuzz.sh `area` on a branch adding `branch` to `main`'s corpus.

    `branch` may also replace ci/fuzz-areas.txt and fuzz/Cargo.toml.
    """
    ci = (
        subprocess.run(
            ["git", "ls-files", "-z", "ci"],
            cwd=ROOT,
            env=ENV,
            check=True,
            capture_output=True,
        )
        .stdout.decode()
        .split("\0")
    )
    with tempfile.TemporaryDirectory() as tmp:
        bin_dir = pathlib.Path(tmp) / "bin"
        bin_dir.mkdir()
        (bin_dir / "cargo").write_text(CARGO)
        (bin_dir / "cargo").chmod(0o755)
        write(pathlib.Path(tmp), {"main.sh": MAIN_SH, "work.sh": WORK_SH})
        root = pathlib.Path(tmp) / "repo"
        for name in filter(None, ci):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, root / name, follow_symlinks=False)
        write(root, {**main, "ci/fuzz-areas.txt": TABLE, "fuzz/Cargo.toml": BINS})
        subprocess.run(
            ["sh", "../main.sh"], cwd=root, env=ENV, check=True, capture_output=True
        )
        write(root, branch)
        subprocess.run(
            ["sh", "../work.sh"], cwd=root, env=ENV, check=True, capture_output=True
        )
        return subprocess.run(
            ["sh", "-c", 'exec sh ci/fuzz.sh "${AREA}"'],
            cwd=root,
            env={
                **ENV,
                **(env or {}),
                "AREA": area,
                "PATH": f"{bin_dir}{os.pathsep}{ENV['PATH']}",
            },
            capture_output=True,
            text=True,
            check=False,
        )


def fuzz(
    branch: dict[str, str],
    *,
    env: dict[str, str] | None = None,
    area: str = "area",
) -> tuple[int, str, dict[str, str]]:
    """Return run_area's exit code, output and the corpus replayed."""
    run = run_area(branch, env=env, area=area)
    corpus = {k: v for k, v in {**MAIN, **branch}.items() if "corpus" in k}
    return run.returncode, run.stdout + run.stderr, corpus


def fuzzing_runs(out: str) -> list[list[str]]:
    """Return the arguments of each fuzzing run in `out`."""
    return [
        line.removeprefix("Fuzzing: ").split()
        for line in out.splitlines()
        if line.startswith("Fuzzing: ")
    ]


class Fuzz(unittest.TestCase):
    """Each seed takes up to 1 s alone in each target, and 5 s in the run."""

    def assert_named(self, out: str, name: str, ms: str) -> None:
        """Assert some line of `out` names corpus file `name` and `ms`."""
        lines = out.splitlines()
        self.assertTrue(any(name in line and ms in line for line in lines), out)

    def test_every_seed_past_1_s_fails(self) -> None:
        """A seed of 1 s or more alone fails, changed since main or not.

        The error names it, its target and time, and no seed under 1 s.
        libFuzzer truncates to whole ms, so 1000 ms is 1 s or more.
        """
        table = {
            "ci/fuzz-areas.txt": "# os: linux\narea * pages 10\n",
            "fuzz/Cargo.toml": BINS.replace('"target"', '"pages"'),
        }
        cases = {
            "unchanged": ("tests/corpus/alpha/slow", "1600", True),
            "changed": ("tests/corpus/beta/edited", "1700", False),
            "new, spaced": ("tests/corpus/gamma/an added", "1500", False),
            "at 1 s": ("tests/corpus/alpha/slow", "1000", True),
        }
        under = {"tests/corpus/alpha/under": "999"}
        for case, (name, ms, on_main) in cases.items():
            with self.subTest(case):
                seed = {name: ms}
                main = {**MAIN, **under, **(seed if on_main else {})}
                run = run_area({**table, **({} if on_main else seed)}, main=main)
                self.assertNotEqual(run.returncode, 0, run.stderr)
                lines = run.stderr.splitlines()
                named = (name in x and "pages" in x and ms in x for x in lines)
                self.assertTrue(any(named), run.stderr)
                fast = "tests/corpus/alpha/kept"
                self.assertFalse(any(fast in x for x in lines), run.stderr)
                self.assertNotIn("tests/corpus/alpha/under", run.stderr)

    def test_failing_seed_named(self) -> None:
        """A seed that fails, or takes 5 s, in the fuzzing run fails it, named.

        A panic's message is on the line naming it.
        """
        cases = {
            "crashes": ("tests/corpus/alpha/kept", "crash"),
            "slow": ("tests/corpus/alpha/kept", "5400"),
        }
        for case, (name, ms) in cases.items():
            with self.subTest(case):
                code, out, _ = fuzz({name: ms})
                self.assertNotEqual(code, 0, out)
                self.assertIn(f"seed {name}", out)
                if case == "crashes":
                    self.assert_named(out, f"seed {name}", "read 9876543 bytes")

    def test_slow_unit_named(self) -> None:
        """A unit over 5 s in the fuzzing run fails it.

        A seed slow only there is named; any other input is printed.
        """
        code, out, _ = fuzz({}, env={"LOADED": MAIN["tests/corpus/alpha/kept"]})
        self.assertNotEqual(code, 0, out)
        self.assertIn("seed tests/corpus/alpha/kept takes over 5 s in the run", out)
        slow = "slow mutated input"
        code, out, _ = fuzz({}, env={"SLOW": slow})
        self.assertNotEqual(code, 0, out)
        self.assertIn(base64.b64encode(slow.encode()).decode(), out)

    def test_mutations_past_the_seeds(self) -> None:
        """The -runs count is seeds plus mutations, as libFuzzer counts seeds.

        The seed, from the commit, is never 0, which libFuzzer takes as random.
        """
        code, out, corpus = fuzz({"tests/corpus/gamma/added": "905"})
        self.assertEqual(code, 0, out)
        (run,) = fuzzing_runs(out)
        self.assertIn(f"-runs={len(corpus) + 10}", run)
        seeds = [a for a in run if a.startswith("-seed=")]
        self.assertEqual(1, len(seeds), run)
        self.assertNotEqual("-seed=0", seeds[0])
        self.assertRegex(seeds[0], r"^-seed=[1-9][0-9]*$")

    def test_every_target_runs(self) -> None:
        """Each target of fuzz/Cargo.toml runs in some area, and only those."""
        extra = BINS + '\n[[bin]]\nname = "forgotten"\npath = "f.rs"\n'
        cases = {
            "target in no area": {"fuzz/Cargo.toml": extra},
            "area runs no target": {"ci/fuzz-areas.txt": f"{TABLE}other * missing 5\n"},
        }
        for case, files in cases.items():
            with self.subTest(case):
                code, out, _ = fuzz(files)
                self.assertNotEqual(code, 0, out)
                self.assertTrue("forgotten" in out or "missing" in out, out)

    def test_seeds_wanted(self) -> None:
        """An unknown area, or a seed set without files, fails."""
        code, out, _ = fuzz({}, area="nowhere")
        self.assertNotEqual(code, 0, out)
        # Three files: shard 4, every fourth by size from the fourth, has none.
        rows = "".join(f"other *:{k}/4 target 10\n" for k in (1, 2, 3))
        shard = {"ci/fuzz-areas.txt": f"# os: linux\n{rows}area *:4/4 target 10\n"}
        code, out, _ = fuzz(shard)
        self.assertNotEqual(code, 0, out)
        self.assertIn("no seeds", out)

    def test_seeds_by_glob_and_shard(self) -> None:
        """A row's globs and shard choose its seeds, by size."""
        rows = {
            "beta/*,*/kept": ["alpha/kept", "beta/edited"],
            # By size: fast 1, kept 2, edited 3 bytes; shard 2 of 2 has the second.
            "*:2/2": ["alpha/kept"],
        }
        for seeds, names in rows.items():
            with self.subTest(seeds):
                first = "other *:1/2 target 10\n" if seeds == "*:2/2" else ""
                text = f"# os: linux\n{first}area {seeds} target 10\n"
                table = {"ci/fuzz-areas.txt": text}
                code, out, _ = fuzz(table)
                self.assertEqual(code, 0, out)
                (run,) = fuzzing_runs(out)
                self.assertIn(f"-runs={len(names) + 10}", run)

    def test_shards_cover_their_seeds(self) -> None:
        """A seed set's shards for a target are K = 1 to N, each once."""
        cases = {
            "complete": ("1/2", "2/2", True),
            "repeated": ("1/2", "1/2", False),
            "past N": ("1/2", "3/2", False),
            "differing N": ("1/2", "2/3", False),
        }
        for case, (first, second, passes) in cases.items():
            with self.subTest(case):
                rows = f"area */*:{first} target 10\nother */*:{second} target 10\n"
                table = {"ci/fuzz-areas.txt": f"# os: linux\n{rows}"}
                code, out, _ = fuzz(table)
                self.assertEqual(passes, code == 0, out)
        missing = {"ci/fuzz-areas.txt": "# os: linux\narea *:1/2 target 10\n"}
        code, out, _ = fuzz(missing)
        self.assertNotEqual(code, 0, out)

    def test_run_reproducible(self) -> None:
        """SEED sets libFuzzer's seed; each run prints it and HEAD.

        A crash prints its file as base64, to rebuild it from the log, and its
        panic's message on the line naming it.
        """
        code, out, _ = fuzz({}, env={"SEED": "42"})
        self.assertEqual(code, 0, out)
        (run,) = fuzzing_runs(out)
        self.assertIn("-seed=42", run)
        self.assertRegex(out, r"HEAD [0-9a-f]{40}\b.*SEED=42")
        for seed in ("0", "x"):
            with self.subTest(seed=seed):
                code, out, _ = fuzz({}, env={"SEED": seed})
                self.assertNotEqual(code, 0, out)
        crash = "mutated input"
        code, out, _ = fuzz({}, env={"CRASH": crash})
        self.assertNotEqual(code, 0, out)
        self.assertIn(base64.b64encode(crash.encode()).decode(), out)
        self.assert_named(out, "input crash-1", "read 9876543 bytes")


if __name__ == "__main__":
    unittest.main()
