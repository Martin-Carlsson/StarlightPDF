"""Runs `ci/notices.py` on a fixture crate whose dependency has a NOTICE file.

Apache License 2.0, section 4(d): a NOTICE file's text is passed on.
"""

import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
NOTICE = "The dep fixture, notice line 4d."


def write(path: pathlib.Path, text: str) -> None:
    """Write `text` to `path`, making its directory."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def manifest(name: str, extra: str) -> str:
    """Return the Cargo.toml of an Apache-2.0 crate `name` 0.1.0."""
    return (
        f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2024"\n'
        f'license = "Apache-2.0"\n{extra}'
    )


class Notices(unittest.TestCase):
    """The generator on a fixture crate."""

    def test_crate_notice_included(self) -> None:
        """A dependency's entry holds its NOTICE text."""
        with tempfile.TemporaryDirectory() as tmp:
            app, dep = pathlib.Path(tmp) / "app", pathlib.Path(tmp) / "dep"
            # A workspace of its own; dep, a sibling, is not a member.
            write(
                app / "Cargo.toml",
                manifest("app", '\n[dependencies]\ndep = { path = "../dep" }\n')
                + "\n[workspace]\n",
            )
            write(app / "src/lib.rs", "")
            write(dep / "Cargo.toml", manifest("dep", ""))
            write(dep / "src/lib.rs", "")
            write(dep / "NOTICE", f"{NOTICE}\n")
            out = pathlib.Path(tmp) / "THIRD-PARTY-NOTICES.txt"
            rustc = subprocess.run(
                ["rustc", "-vV"], cwd=ROOT, check=True, capture_output=True, text=True
            ).stdout
            host = rustc.split("host: ")[1].split()[0]
            result = subprocess.run(
                [
                    "sh",
                    "-c",
                    (
                        'exec "${PY}" ci/notices.py --manifest-path "${APP}"'
                        ' --package app --target "${HOST}" --output "${OUT}"'
                    ),
                ],
                cwd=ROOT,
                env={
                    **os.environ,
                    "PY": sys.executable,
                    "APP": str(app / "Cargo.toml"),
                    "HOST": host,
                    "OUT": str(out),
                },
                check=False,
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            text = out.read_text(encoding="utf-8")
        entry = rf"^dep 0\.1\.0: .*\n\nNOTICE:\n{re.escape(NOTICE)}\n"
        self.assertRegex(text, re.compile(entry, re.MULTILINE))


if __name__ == "__main__":
    unittest.main()
