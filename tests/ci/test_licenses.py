"""Runs `sh ci/licenses.sh` on copies of the repository.

REUSE 3.3, "License Files" and "REUSE.toml".
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest
import zlib
from collections.abc import Callable

ROOT = pathlib.Path(__file__).resolve().parents[2]
ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
ANNOTATION = (
    '\n[[annotations]]\npath = "README.md"\n'
    'SPDX-FileCopyrightText = "Copyright 2026 Martin Carlsson"\n'
    'SPDX-License-Identifier = "Apache-2.0"\n'
)


def edit(path: pathlib.Path, old: str, new: str) -> None:
    """Replace the first `old` in `path` with `new`."""
    text = path.read_text()
    if old not in text:
        msg = f"{old!r} not in {path}"
        raise AssertionError(msg)
    path.write_text(text.replace(old, new, 1))


def append(path: pathlib.Path, text: str) -> None:
    """Append `text` to `path`."""
    path.write_text(path.read_text() + text)


def disallowed(root: pathlib.Path) -> None:
    """Add a file under a license outside the allow list."""
    (root / "x.txt").write_text("x\n")
    (root / "LICENSES/GPL-3.0-only.txt").write_text("GNU GPL\n")
    append(
        root / "REUSE.toml",
        ANNOTATION.replace("README.md", "x.txt").replace(
            '"Apache-2.0"', '"GPL-3.0-only"'
        ),
    )


CASES: dict[str, Callable[[pathlib.Path], object]] = {
    "license id outside the allow list": disallowed,
    "crate license lacking a license its notices use": lambda r: edit(
        r / "core/Cargo.toml", ' AND BSD-3-Clause"', '"'
    ),
    "scoped license id elsewhere": lambda r: edit(
        r / "REUSE.toml",
        'path = "supply-chain/imports.lock"',
        'path = "supply-chain/**"',
    ),
    "MPL-2.0 outside supply-chain/imports.lock": lambda r: append(
        r / "REUSE.toml", ANNOTATION.replace('"Apache-2.0"', '"MPL-2.0"')
    ),
    "whitespace-only text": lambda r: (r / "LICENSES/MPL-2.0.txt").write_text(
        " \n\t\n"
    ),
    "no REUSE.toml": lambda r: (r / "REUSE.toml").unlink(),
    "invalid TOML": lambda r: append(r / "REUSE.toml", "[[annotations\n"),
    "version other than 1": lambda r: edit(
        r / "REUSE.toml", "version = 1", "version = 2"
    ),
    "annotation without path": lambda r: append(
        r / "REUSE.toml", ANNOTATION.replace('path = "README.md"\n', "")
    ),
    "annotation with unknown key": lambda r: append(
        r / "REUSE.toml", ANNOTATION + 'license = "Apache-2.0"\n'
    ),
    "undefined precedence": lambda r: edit(
        r / "REUSE.toml", 'precedence = "override"', 'precedence = "nearest"'
    ),
    "file no annotation covers": lambda r: edit(
        r / "REUSE.toml", 'path = "**"', 'path = "*"'
    ),
    "annotation without copyright": lambda r: edit(
        r / "REUSE.toml",
        'SPDX-FileCopyrightText = "Copyright 2026 Martin Carlsson"\n',
        "",
    ),
    "annotation without license": lambda r: edit(
        r / "REUSE.toml", 'SPDX-License-Identifier = "Apache-2.0"\n', ""
    ),
    "license without its text": lambda r: (r / "LICENSES/BSD-3-Clause.txt").unlink(),
    "text no file uses": lambda r: edit(
        r / "REUSE.toml", "BSD-3-Clause AND MPL-2.0 AND", "BSD-3-Clause AND"
    ),
    "empty text": lambda r: (r / "LICENSES/MPL-2.0.txt").write_text(""),
}


# The SPDX id of Adobe's AFM licence, split so that no file names it.
LICENSE = "APA" + "FML"
OWNER = "Adobe"
NOTICE = f"Copyright 1990-2019 {OWNER}. All rights reserved."
TABLE = "| Name | License | Links | What and why |\n| --- | --- | --- | --- |\n"
CMAPS = ANNOTATION.replace("README.md", "core/data/cmaps/**").replace(
    "2026 Martin Carlsson", f"1990-2023 {OWNER}"
)
WIDTHS = ANNOTATION.replace("README.md", "core/data/widths.txt").replace(
    '"Apache-2.0"', f'"{LICENSE}"'
)


def put(root: pathlib.Path, name: str, data: bytes) -> None:
    """Write `data` to `name` under `root`, making its folders."""
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


FROM_ADOBE: dict[str, Callable[[pathlib.Path], object]] = {
    "copyright in REUSE.toml": lambda r: append(r / "REUSE.toml", CMAPS),
    "license id in REUSE.toml": lambda r: append(r / "REUSE.toml", WIDTHS),
    "copyright in LICENSES/": lambda r: append(
        r / "LICENSES/BSD-3-Clause.txt", f"{NOTICE}\n"
    ),
    "license id in LICENSES/": lambda r: append(r / "LICENSES/MIT.txt", f"{LICENSE}\n"),
    "copyright in deny.toml": lambda r: append(r / "deny.toml", f"# {NOTICE}\n"),
    "license id in deny.toml": lambda r: edit(
        r / "deny.toml", '"MIT",', f'"MIT", "{LICENSE}",'
    ),
    "copyright in the README's dependency table": lambda r: edit(
        r / "README.md", TABLE, f"{TABLE}| CMaps | BSD-3-Clause | | {NOTICE} |\n"
    ),
    "license id in the README's dependency table": lambda r: edit(
        r / "README.md", TABLE, f"{TABLE}| AFM files | {LICENSE} | | Widths. |\n"
    ),
    "copyright in a THIRD-PARTY-NOTICES.txt": lambda r: append(
        r / "core/THIRD-PARTY-NOTICES.txt", f"{NOTICE}\n"
    ),
    "license id in another package's THIRD-PARTY-NOTICES.txt": lambda r: put(
        r, "bindings/python/THIRD-PARTY-NOTICES.txt", f"{LICENSE}\n".encode()
    ),
    "copyright in core/data/": lambda r: put(
        r, "core/data/widths.txt", f"{NOTICE}\n".encode()
    ),
    "license id in core/data/": lambda r: put(
        r, "core/data/widths.txt", f"{LICENSE}\n".encode()
    ),
    "copyright in core/data/, zlib": lambda r: put(
        r, "core/data/cmaps/H", zlib.compress(f"%%Copyright: {NOTICE}\n".encode(), 9)
    ),
    "license id in core/data/, zlib": lambda r: put(
        r, "core/data/cmaps/H", zlib.compress(f"{LICENSE}\n".encode(), 9)
    ),
}


def check(mutate: Callable[[pathlib.Path], object] | None = None) -> int:
    """Return the exit code of ci/licenses.sh on a copy changed by `mutate`."""
    files = (
        subprocess.run(
            ["git", "ls-files", "-z", "-co", "--exclude-standard"],
            cwd=ROOT,
            env=ENV,
            check=True,
            capture_output=True,
        )
        .stdout.decode()
        .split("\0")
    )
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        for name in filter(None, files):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, root / name, follow_symlinks=False)
        subprocess.run(["git", "init", "-q"], cwd=root, env=ENV, check=True)
        if mutate:
            mutate(root)
        return subprocess.run(
            ["sh", "ci/licenses.sh"],
            cwd=root,
            env={**ENV, "PY": sys.executable},
            capture_output=True,
            check=False,
        ).returncode


class Licenses(unittest.TestCase):
    """The repository passes and each mistake fails."""

    def test_repository_passes(self) -> None:
        """The repository passes."""
        self.assertEqual(check(), 0)

    def test_each_mistake_fails(self) -> None:
        """Each mistake fails."""
        for name, mutate in CASES.items():
            with self.subTest(name):
                self.assertNotEqual(check(mutate), 0)

    def test_nothing_from_adobe(self) -> None:
        """Adobe's AFM licence id or an Adobe copyright line fails (#233)."""
        for name, mutate in FROM_ADOBE.items():
            with self.subTest(name):
                self.assertNotEqual(check(mutate), 0)


if __name__ == "__main__":
    unittest.main()
