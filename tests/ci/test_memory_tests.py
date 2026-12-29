"""Runs `python3 ci/memory-tests.py --runner BIN`, as cargo does, on a stub."""

import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Lists tests a and b; b fails.
BIN = """#!/bin/sh
case $* in
  "--list --format terse") printf 'a: test\\nb: test\\n' ;;
  "--exact a") echo 'a ran' ;;
  *) echo 'b ran'; exit 1 ;;
esac
"""


class Runner(unittest.TestCase):
    """The runner reports every test."""

    def test_failing_test(self) -> None:
        """One failing test fails the run, and both tests' output is printed."""
        with tempfile.TemporaryDirectory() as tmp:
            bin_path = pathlib.Path(tmp) / "bin"
            bin_path.write_text(BIN)
            bin_path.chmod(0o755)
            done = subprocess.run(
                [sys.executable, "ci/memory-tests.py", "--runner", "bin"],
                cwd=ROOT,
                env={**os.environ, "PATH": f"{tmp}{os.pathsep}{os.environ['PATH']}"},
                capture_output=True,
                text=True,
                check=False,
            )
        self.assertNotEqual(done.returncode, 0, done.stderr)
        self.assertEqual("a ran\nb ran\n", done.stdout)


if __name__ == "__main__":
    unittest.main()
