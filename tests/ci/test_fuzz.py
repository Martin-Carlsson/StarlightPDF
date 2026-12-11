"""Runs `sh ci/fuzz.sh AREA` in a git repository whose `main` holds a corpus.

A `cargo` stub replays each seed as libFuzzer does, taking the milliseconds the
seed's content names, and prints the arguments of a fuzzing run.
"""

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
# libFuzzer's lines when given files, per seed; fuzzing runs print their arguments.
CARGO = """#!/bin/sh
case " $* " in
  *" fuzz run "*) ;;
  *) exit 0 ;;
esac
while [ "$1" != run ]; do shift; done
shift 2
for arg in "$@"; do
  case ${arg} in
    -runs=*) echo "Fuzzing: $*" >&2 && exit 0 ;;
  esac
done
for arg in "$@"; do
  [ "${arg}" = -- ] && break
  echo "Running: ${arg}" >&2
  echo "Executed ${arg} in $(cat "${arg}") ms" >&2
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
TABLE = "# os: linux\narea all target 10\n"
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


def fuzzing_runs(out: str) -> list[str]:
    """Return the arguments of each fuzzing run in `out`."""
    return [
        line.removeprefix("Fuzzing: ").split()
        for line in out.splitlines()
        if line.startswith("Fuzzing: ")
    ]


class Fuzz(unittest.TestCase):
    """Replay times per seed and the 1 s limit on new or changed corpus files."""

    def assert_named(self, out: str, name: str, ms: str) -> None:
        """Assert some line of `out` names corpus file `name` and `ms`."""
        lines = out.splitlines()
        self.assertTrue(any(name in line and ms in line for line in lines), out)

    def test_replay_prints_each_seed_time(self) -> None:
        """Each seed's replay time is printed; an unchanged file may exceed 1 s."""
        code, out, corpus = fuzz({"tests/corpus/gamma/added": "905"})
        self.assertEqual(code, 0, out)
        for name, ms in corpus.items():
            with self.subTest(name):
                self.assert_named(out, name, ms)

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
            "area runs no target": {
                "ci/fuzz-areas.txt": f"{TABLE}other all missing 5\n"
            },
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
        shard = {"ci/fuzz-areas.txt": "# os: linux\narea save-4 target 10\n"}
        code, out, _ = fuzz(shard)
        self.assertNotEqual(code, 0, out)
        self.assertIn("no seeds", out)


if __name__ == "__main__":
    unittest.main()
