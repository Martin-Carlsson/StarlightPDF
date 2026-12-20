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
ENV.pop("BASE", None)
ENV.pop("SEED", None)
# libFuzzer's lines when given files, per seed; a fuzzing run loads the seeds in
# its directories, reporting one of 5 s or more, then prints its arguments.
CARGO = """#!/bin/sh
case " $* " in
  *" fuzz run "*) ;;
  *) exit 0 ;;
esac
while [ "$1" != run ]; do shift; done
shift 2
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
# Run in the repository: main, pushed to $REMOTE if origin, then branch work.
MAIN_SH = """set -eu
git init -q -b main
git add .
git commit -q -m main
if [ "${REMOTE}" = origin ]; then
  git init -q --bare -b main ../origin.git
  git remote add origin ../origin.git
  git push -q origin main
  git fetch -q origin
fi
git switch -q -c work
"""
WORK_SH = "set -eu\ngit add .\ngit commit -q --allow-empty -m work\n"
# Content is the replay time in ms; each differs, so no two seeds share a blob.
MAIN = {
    "tests/corpus/alpha/kept": "37",
    "tests/corpus/alpha/slow": "1600",
    "tests/corpus/beta/edited": "412",
}
TABLE = "# os: linux\narea * target 10\n"
BINS = '[package]\nname = "fuzzing"\n\n[[bin]]\nname = "target"\npath = "t.rs"\n'


def write(root: pathlib.Path, files: dict[str, str]) -> None:
    """Write `files` under `root`."""
    for name, text in files.items():
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        (root / name).write_text(text)


def fuzz(
    branch: dict[str, str],
    *,
    remote: str = "origin",
    env: dict[str, str] | None = None,
    area: str = "area",
) -> tuple[int, str, dict[str, str]]:
    """Run ci/fuzz.sh `area` on a branch adding `branch` to MAIN's corpus.

    `branch` may also replace ci/fuzz-areas.txt and fuzz/Cargo.toml. Without
    `remote` "origin", main is local only, as in CI's checkout. Return the
    exit code, output and the corpus replayed.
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
        write(root, {**MAIN, "ci/fuzz-areas.txt": TABLE, "fuzz/Cargo.toml": BINS})
        subprocess.run(
            ["sh", "../main.sh"],
            cwd=root,
            env={**ENV, "REMOTE": remote},
            check=True,
            capture_output=True,
        )
        write(root, branch)
        subprocess.run(
            ["sh", "../work.sh"], cwd=root, env=ENV, check=True, capture_output=True
        )
        run = subprocess.run(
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
    """Seeds run once; new or changed ones take up to 1 s, all up to 5 s."""

    def assert_named(self, out: str, name: str, ms: str) -> None:
        """Assert some line of `out` names corpus file `name` and `ms`."""
        lines = out.splitlines()
        self.assertTrue(any(name in line and ms in line for line in lines), out)

    def test_new_seeds_replay_alone(self) -> None:
        """Only new or changed seeds run alone, each named with its time.

        Every seed, an unchanged one past 1 s too, runs once in the fuzzing run.
        """
        code, out, _ = fuzz({"tests/corpus/gamma/added": "905"})
        self.assertEqual(code, 0, out)
        self.assert_named(out, "tests/corpus/gamma/added", "905")
        alone = [line for line in out.splitlines() if line.endswith(" ms")]
        self.assertEqual(1, len(alone), out)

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

    def test_slow_new_or_changed_file_fails(self) -> None:
        """A new or changed file replaying over 1 s fails, naming it and its time."""
        cases = {
            "new": ("tests/corpus/gamma/added", "1500"),
            "changed": ("tests/corpus/beta/edited", "1700"),
            "spaced": ("tests/corpus/gamma/an added", "1500"),
        }
        for case, (name, ms) in cases.items():
            with self.subTest(case):
                code, out, _ = fuzz({name: ms})
                self.assertNotEqual(code, 0, out)
                self.assert_named(out, name, ms)

    def test_ci_checks_against_base(self) -> None:
        """Without origin, as in CI, BASE names the commit new seeds are told by."""
        new = {"tests/corpus/gamma/added": "1500"}
        code, out, _ = fuzz(new, remote="", env={"BASE": "HEAD^"})
        self.assertNotEqual(code, 0, out)
        self.assert_named(out, "tests/corpus/gamma/added", "1500")
        fast = {"tests/corpus/gamma/added": "905"}
        code, out, _ = fuzz(fast, remote="", env={"BASE": "HEAD^"})
        self.assertEqual(code, 0, out)

    def test_no_base_fails(self) -> None:
        """Without origin/main or BASE, new seeds cannot be told, which fails."""
        code, out, _ = fuzz({"tests/corpus/gamma/added": "1500"}, remote="")
        self.assertNotEqual(code, 0, out)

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
            # By size: kept 2, edited 3, slow 4 bytes; shard 2 of 2 has the second.
            "*:2/2": ["beta/edited"],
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
