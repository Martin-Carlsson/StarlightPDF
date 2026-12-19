"""Runs `ci/unit.py` on a generated unittest file, as the Python areas do."""

import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Methods run in alphabetical order, as unittest's loader sorts them.
SUITE = '''import sys
import unittest


class Sample(unittest.TestCase):
    def test_a_docstring(self):
        """A docstring unittest's verbose runner would print."""

    def test_b_stderr(self):
        sys.stderr.write("test half a line ... ")
        sys.stderr.flush()

    def test_c_fails(self):
        self.fail("fails")

    def test_d_subtest(self):
        for n in (1, 2):
            with self.subTest(n):
                self.assertEqual(n, 1)

    @unittest.skip("a reason")
    def test_e_skipped(self):
        pass

    def test_f_stdout(self):
        print("half a line", end="")
'''
LINES = (
    b"test test_sample.Sample.test_a_docstring ... ok\n"
    b"test test_sample.Sample.test_b_stderr ... ok\n"
    b"test test_sample.Sample.test_c_fails ... FAILED\n"
    b"test test_sample.Sample.test_d_subtest ... FAILED\n"
    b"test test_sample.Sample.test_e_skipped ... ignored\n"
    b"test test_sample.Sample.test_f_stdout ... ok\n"
)


class Unit(unittest.TestCase):
    """The runner's standard output and exit status."""

    def test_one_line_per_test(self) -> None:
        """Each test gives one whole result line; a failure fails the run."""
        with tempfile.TemporaryDirectory() as tmp:
            (pathlib.Path(tmp) / "test_sample.py").write_text(SUITE, encoding="utf-8")
            done = subprocess.run(
                [
                    "sh",
                    "-c",
                    (
                        'exec "${PY}" -W error -X dev -bb ci/unit.py'
                        ' -s "${DIR}" -p test_sample.py'
                    ),
                ],
                cwd=ROOT,
                env={**os.environ, "PY": sys.executable, "DIR": tmp},
                capture_output=True,
                check=False,
            )
        err = done.stderr.decode(errors="replace")
        self.assertEqual(done.stdout, LINES, err)
        self.assertNotEqual(done.returncode, 0, err)


if __name__ == "__main__":
    unittest.main()
