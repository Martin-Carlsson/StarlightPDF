"""Runs `ci/digests.py` on downloaded digest lists, one directory per artifact."""

import hashlib
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest
from collections.abc import Sequence

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Case key and options text of each save.
CASES = {
    "save.tsv:3": "saved/plain.pdf",
    "save.tsv:7": "saved/plain.pdf optimizations=Deduplicate",
    "save.tsv:12": "saved/plain.pdf color_space=Gray",
}
LISTS = ("digests-core-linux", "digests-core-windows", "digests-javascript-node-macos")


def digest(text: str) -> str:
    """Return a fake SHA-256 hex digest of `text`."""
    return hashlib.sha256(text.encode()).hexdigest()


def lines(digests: dict[str, str]) -> list[str]:
    """Return the list lines of `digests`, case key to digest."""
    return [f"{key}\t{CASES[key]}\t{value}\n" for key, value in digests.items()]


SAME = {key: digest(key) for key in CASES}


def run(lists: dict[str, list[str]] | None, names: Sequence[str]) -> tuple[int, str]:
    """Return the status and output on `lists` (None: no DIR), expecting `names`."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp) / "digests"
        if lists is not None:
            base.mkdir()
            for artifact, text in lists.items():
                (base / artifact).mkdir()
                (base / artifact / "list.txt").write_text("".join(text))
        done = subprocess.run(
            ["sh", "-c", 'exec "${PY}" -I "${SCRIPT}" "${DIR}" ${NAMES}'],
            cwd=tmp,
            env={
                **os.environ,
                "PY": sys.executable,
                "SCRIPT": str(ROOT / "ci" / "digests.py"),
                "DIR": str(base),
                "NAMES": " ".join(names),
            },
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            check=False,
        )
        return done.returncode, done.stdout + done.stderr


class DigestsTest(unittest.TestCase):
    """Saves compared across platforms and builds."""

    def test_same(self) -> None:
        """Lists with the same digest for each case pass, in any line order."""
        lists = {artifact: lines(SAME) for artifact in LISTS}
        lists[LISTS[1]].reverse()
        code, out = run(lists, LISTS)
        self.assertEqual(0, code, out)

    def test_none(self) -> None:
        """No list, none expected, passes."""
        empty: dict[str, list[str]] = {}
        for lists in (None, empty):
            with self.subTest(lists=lists):
                code, out = run(lists, ())
                self.assertEqual(0, code, out)

    def test_differs(self) -> None:
        """A differing digest fails, naming the case and the lists."""
        lists = {artifact: lines(SAME) for artifact in LISTS}
        lists[LISTS[2]] = lines({**SAME, "save.tsv:7": digest("other")})
        code, out = run(lists, LISTS)
        self.assertEqual(1, code, out)
        self.assertIn("save.tsv:7", out)
        self.assertIn(LISTS[2], out)

    def test_missing(self) -> None:
        """A case missing from one list fails, naming the case and that list."""
        lists = {artifact: lines(SAME) for artifact in LISTS}
        lists[LISTS[1]] = lines({k: v for k, v in SAME.items() if k != "save.tsv:12"})
        code, out = run(lists, LISTS)
        self.assertEqual(1, code, out)
        self.assertIn("save.tsv:12", out)
        self.assertIn(LISTS[1], out)

    def test_absent(self) -> None:
        """An expected list absent fails, naming it, also with no list or no DIR."""
        some = {artifact: lines(SAME) for artifact in LISTS}
        del some[LISTS[2]]
        empty: dict[str, list[str]] = {}
        for lists in (some, empty, None):
            with self.subTest(lists=lists):
                code, out = run(lists, LISTS)
                self.assertEqual(1, code, out)
                self.assertIn(LISTS[2], out)


if __name__ == "__main__":
    unittest.main()
