"""Runs `python3 ci/check.py corpus` in a git repository with a fake generator.

The generator writes GENERATED; the corpus holds it, HAND_MADE and
.gitattributes; tests/corpus-generators/hand-made.txt lists HAND_MADE.
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
# The check requires generators for optimize/gray-mesh-* and gray-fn-*.
GENERATED = {"optimize/gray-fn-a.pdf": "fn", "optimize/gray-mesh-a.pdf": "mesh"}
HAND_MADE = "hand/made.pdf"
GENERATE = f"""import pathlib
import sys

for name, text in {GENERATED!r}.items():
    path = pathlib.Path(sys.argv[1]) / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
"""


def check(extra: dict[str, str], listed: list[str]) -> tuple[int, str]:
    """Run the check with `extra` corpus files and `listed` hand-made files.

    Return the exit code and output.
    """
    ci = subprocess.run(
        ["git", "ls-files", "-z", "ci"],
        cwd=ROOT,
        env=ENV,
        check=True,
        capture_output=True,
    ).stdout.decode()
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        for name in filter(None, ci.split("\0")):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, root / name, follow_symlinks=False)
        corpus = {
            **GENERATED,
            HAND_MADE: "hand",
            ".gitattributes": "* -text\n",
            **extra,
        }
        files = {
            "ci/mypy.py": "",
            "tests/corpus-generators/generate.py": GENERATE,
            "tests/corpus-generators/hand-made.txt": "".join(
                f"{name}\n" for name in sorted(listed)
            ),
            **{f"tests/corpus/{name}": text for name, text in corpus.items()},
        }
        for name, text in files.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_text(text)
        subprocess.run(
            ["git", "init", "-q"], cwd=root, env=ENV, check=True, capture_output=True
        )
        run = subprocess.run(
            [sys.executable, "ci/check.py", "corpus"],
            cwd=root,
            env=ENV,
            capture_output=True,
            text=True,
            check=False,
        )
        return run.returncode, run.stdout + run.stderr


class Corpus(unittest.TestCase):
    """Each corpus file is generated or listed as hand-made, never both."""

    def assert_fails_naming(self, code: int, out: str, name: str) -> None:
        """Assert the check failed and `out` names tests/corpus/`name`."""
        self.assertNotEqual(code, 0, out)
        self.assertIn(f"tests/corpus/{name}", out)

    def test_unlisted_file_fails(self) -> None:
        """A file neither generated nor listed fails."""
        code, out = check({"stray/new.pdf": "new"}, [HAND_MADE])
        self.assert_fails_naming(code, out, "stray/new.pdf")

    def test_listed_generated_file_fails(self) -> None:
        """A listed file that a generator writes fails."""
        name = next(iter(GENERATED))
        code, out = check({}, [HAND_MADE, name])
        self.assert_fails_naming(code, out, name)

    def test_listed_missing_file_fails(self) -> None:
        """A listed file that does not exist fails."""
        code, out = check({}, [HAND_MADE, "gone/missing.pdf"])
        self.assert_fails_naming(code, out, "gone/missing.pdf")

    def test_gitattributes_needs_no_entry(self) -> None:
        """.gitattributes, neither generated nor listed, passes."""
        code, out = check({}, [HAND_MADE])
        self.assertEqual(code, 0, out)


if __name__ == "__main__":
    unittest.main()
