"""Runs `sh ci/fuzz.sh` in a git repository whose `origin/main` holds a corpus.

A `cargo` stub replays each seed as libFuzzer does, taking the milliseconds the
seed's content names.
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
# libFuzzer's lines when given files, per seed; fuzzing runs report their count.
CARGO = """#!/bin/sh
case " $* " in
  *" fuzz run "*) ;;
  *) exit 0 ;;
esac
while [ "$1" != run ]; do shift; done
shift 2
for arg in "$@"; do
  case ${arg} in
    -runs=*) echo "Done ${arg#-runs=} runs in 1 second(s)" >&2 && exit 0 ;;
  esac
done
for arg in "$@"; do
  [ "${arg}" = -- ] && break
  echo "Running: ${arg}" >&2
  echo "Executed ${arg} in $(cat "${arg}") ms" >&2
done
"""
# Run in the repository: main, pushed to origin, then branch work.
MAIN_SH = """set -eu
git init -q --bare -b main ../origin.git
git init -q -b main
git add .
git commit -q -m main
git remote add origin ../origin.git
git push -q origin main
git fetch -q origin
git switch -q -c work
"""
WORK_SH = "set -eu\ngit add .\ngit commit -q -m work\n"
# Content is the replay time in ms; each differs, so no two seeds share a blob.
MAIN = {
    "tests/corpus/alpha/kept": "37",
    "tests/corpus/alpha/slow": "1600",
    "tests/corpus/beta/edited": "412",
}


def write(root: pathlib.Path, files: dict[str, str]) -> None:
    """Write `files` under `root`."""
    for name, text in files.items():
        (root / name).parent.mkdir(parents=True, exist_ok=True)
        (root / name).write_text(text)


def fuzz(branch: dict[str, str]) -> tuple[int, str, dict[str, str]]:
    """Run ci/fuzz.sh on a branch adding `branch` to MAIN's corpus.

    Return its exit code, output and the corpus replayed.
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
        for name, text in {"cargo": CARGO, "rustup": "#!/bin/sh\n"}.items():
            (bin_dir / name).write_text(text)
            (bin_dir / name).chmod(0o755)
        write(pathlib.Path(tmp), {"main.sh": MAIN_SH, "work.sh": WORK_SH})
        root = pathlib.Path(tmp) / "repo"
        for name in filter(None, ci):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, root / name, follow_symlinks=False)
        write(root, MAIN)
        subprocess.run(
            ["sh", "../main.sh"], cwd=root, env=ENV, check=True, capture_output=True
        )
        write(root, branch)
        subprocess.run(
            ["sh", "../work.sh"], cwd=root, env=ENV, check=True, capture_output=True
        )
        run = subprocess.run(
            ["sh", "ci/fuzz.sh", "tests/corpus", "target", "10"],
            cwd=root,
            env={**ENV, "PATH": f"{bin_dir}{os.pathsep}{ENV['PATH']}"},
            capture_output=True,
            text=True,
            check=False,
        )
        return run.returncode, run.stdout + run.stderr, {**MAIN, **branch}


class Fuzz(unittest.TestCase):
    """Replay times per seed and the 1 s limit on new or changed corpus files."""

    def assert_named(self, out: str, name: str, ms: str) -> None:
        """Assert some line of `out` names corpus file `name` and `ms`."""
        lines = out.splitlines()
        self.assertTrue(any(name in line and ms in line for line in lines), out)

    def test_replay_prints_each_seed_time(self) -> None:
        """Each seed's replay time is printed with its name."""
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
        }
        for case, (name, ms) in cases.items():
            with self.subTest(case):
                code, out, _ = fuzz({name: ms})
                self.assertNotEqual(code, 0, out)
                self.assert_named(out, name, ms)

    def test_slow_unchanged_file_passes(self) -> None:
        """A corpus file unchanged from origin/main may replay over 1 s."""
        code, out, _ = fuzz({"tests/corpus/gamma/added": "905"})
        self.assertEqual(code, 0, out)
        self.assert_named(out, "tests/corpus/alpha/slow", "1600")


if __name__ == "__main__":
    unittest.main()
