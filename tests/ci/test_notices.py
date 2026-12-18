"""Runs `ci/notices.py` on a fixture crate with a NOTICE dependency and a data member.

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
DATA = "The data fixture's bundled data: BSD-3-Clause"


def write(path: pathlib.Path, text: str) -> None:
    """Write `text` to `path`, making its directory."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


# The licenses the app's notices use: the standard library's, dep's and data's.
LICENSE = (
    "Apache-2.0 AND Apache-2.0 WITH LLVM-exception AND Unicode-3.0"
    " AND MIT AND BSD-3-Clause"
)


def manifest(name: str, license_: str, extra: str) -> str:
    """Return the Cargo.toml of a crate `name` 0.1.0 under `license_`."""
    return (
        f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2024"\n'
        f'license = "{license_}"\n{extra}'
    )


def notices(
    tmp: pathlib.Path, license_: str
) -> tuple[subprocess.CompletedProcess[str], pathlib.Path]:
    """Run the generator on `app`, using `dep` and `data`, under `license_`."""
    app, dep = tmp / "app", tmp / "dep"
    # A workspace of its own; dep, a sibling, is not a member; data, inside, is.
    write(
        app / "Cargo.toml",
        manifest(
            "app",
            license_,
            '\n[dependencies]\ndep = { path = "../dep" }\ndata = { path = "data" }\n',
        )
        + "\n[workspace]\n",
    )
    write(app / "src/lib.rs", "")
    write(app / "data/Cargo.toml", manifest("data", "BSD-3-Clause", ""))
    write(app / "data/src/lib.rs", "")
    write(app / "data/THIRD-PARTY-NOTICES.txt", f"{DATA}\n")
    write(dep / "Cargo.toml", manifest("dep", "MIT", ""))
    write(dep / "src/lib.rs", "")
    write(dep / "NOTICE", f"{NOTICE}\n")
    out = tmp / "THIRD-PARTY-NOTICES.txt"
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
    return result, out


class Notices(unittest.TestCase):
    """The generator on a fixture crate."""

    def test_notices_included(self) -> None:
        """A dependency's entry holds its NOTICE text; a member's notices follow."""
        with tempfile.TemporaryDirectory() as tmp:
            result, out = notices(pathlib.Path(tmp), LICENSE)
            self.assertEqual(result.returncode, 0, result.stderr)
            text = out.read_text(encoding="utf-8")
        entry = rf"^dep 0\.1\.0: .*\n\nNOTICE:\n{re.escape(NOTICE)}\n"
        self.assertRegex(text, re.compile(entry, re.MULTILINE))
        self.assertIn(f"\n{DATA}\n", text)

    def test_package_license_lacking_a_notices_license_fails(self) -> None:
        """Each license std, a dependency or a member's notices add is needed (#239)."""
        for lacking in ("Unicode-3.0", "MIT", "BSD-3-Clause"):
            with self.subTest(lacking), tempfile.TemporaryDirectory() as tmp:
                result, _ = notices(
                    pathlib.Path(tmp), LICENSE.replace(f" AND {lacking}", "")
                )
                self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
