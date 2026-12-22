"""Runs `ci/docs.py generate` on the documentation pages and a copy of the core."""

import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]


def generate(core: pathlib.Path, out: pathlib.Path) -> subprocess.CompletedProcess[str]:
    """Return the run that checks the Rust declarations against `core`."""
    return subprocess.run(  # noqa: S603 arguments are this test's
        [sys.executable, "ci/docs.py", "generate", "rust", str(out), str(core)],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=False,
    )


class DocsTest(unittest.TestCase):
    """Declarations the pages list."""

    def test_renamed_method_fails(self) -> None:
        """A method renamed in the core fails its declaration, and only that one."""
        with tempfile.TemporaryDirectory() as tmp:
            core = pathlib.Path(tmp) / "src"
            shutil.copytree(ROOT / "core" / "src", core)
            self.assertEqual(0, generate(core, pathlib.Path(tmp) / "out").returncode)
            document = core / "document.rs"
            text = document.read_text(encoding="utf-8")
            old = "pub fn page_count(&self)"
            self.assertEqual(1, text.count(old))
            document.write_text(text.replace(old, "pub fn pages_count(&self)"))
            done = generate(core, pathlib.Path(tmp) / "out")
            self.assertEqual(1, done.returncode)
            self.assertEqual(1, len(done.stderr.splitlines()), done.stderr)
            self.assertIn("pages.md:", done.stderr)
            self.assertIn("page_count", done.stderr)


if __name__ == "__main__":
    unittest.main()
