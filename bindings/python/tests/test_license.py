"""Checks the installed distribution's license metadata (PEP 639)."""

import importlib.metadata
import json
import pathlib
import re
import subprocess
import unittest
from typing import cast

ROOT = pathlib.Path(__file__).resolve().parents[3]
LICENSE = ROOT / "LICENSE"
NOTICES = "THIRD-PARTY-NOTICES.txt"
# The notices of the data the core bundles.
DATA = ROOT / "core" / NOTICES
# Apache License 2.0, the heading of its terms.
APACHE = "TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION"
# Apache-2.0 and each license the notices use (#239).
EXPRESSION = (
    "Apache-2.0 AND Apache-2.0 WITH LLVM-exception AND Unicode-3.0 AND BSD-3-Clause"
)


def crates() -> set[tuple[str, str]]:
    """Return the name and version of each crate built into the wheel, but our own."""
    metadata = cast(
        "dict[str, list[dict[str, str]]]",
        json.loads(
            subprocess.run(
                ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
                cwd=ROOT,
                check=True,
                capture_output=True,
            ).stdout
        ),
    )
    own = {package["name"] for package in metadata["packages"]}
    tree = subprocess.run(
        [
            "cargo",
            "tree",
            "--locked",
            "-e",
            "normal,no-proc-macro",
            "--prefix",
            "none",
            "-p",
            "starlightpdf-python",
        ],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    # Each line: `name vversion`, then the source if not crates.io.
    lines = (line.split(" ") for line in tree.splitlines())
    return {(p[0], p[1].removeprefix("v")) for p in lines if p[0] not in own}


class License(unittest.TestCase):
    """The installed distribution's license metadata."""

    def test_metadata(self) -> None:
        """PEP 639, "Add `License-Expression` field" and "Add `License-File` field"."""
        metadata = importlib.metadata.metadata("starlightpdf")
        self.assertEqual(metadata["Metadata-Version"], "2.4")
        for name, expected in (
            ("License-Expression", [EXPRESSION]),
            ("License-File", ["LICENSE", NOTICES]),
        ):
            self.assertEqual(cast("list[str] | None", metadata.get_all(name)), expected)

    def test_license_file(self) -> None:
        """PEP 639, "License files in project formats"."""
        dist = importlib.metadata.distribution("starlightpdf")
        path = f"starlightpdf-{dist.version}.dist-info/licenses/LICENSE"
        recorded = [file for file in dist.files or [] if file.as_posix() == path]
        self.assertEqual(len(recorded), 1, f"RECORD lacks {path}")
        self.assertEqual(recorded[0].read_binary(), LICENSE.read_bytes())

    def test_third_party_notices(self) -> None:
        """Each crate, the standard library and the data, with Apache-2.0 text."""
        text = importlib.metadata.distribution("starlightpdf").read_text(
            f"licenses/{NOTICES}"
        )
        if text is None:
            self.fail(f"the dist-info lacks licenses/{NOTICES}")
        expected = crates()
        self.assertTrue(expected, "cargo tree lists no crate")
        rustc = subprocess.run(
            ["rustc", "--version"], cwd=ROOT, check=True, capture_output=True, text=True
        ).stdout
        std = ("Rust standard library", rustc.split()[1])
        missing = [
            f"{name} {version}"
            for name, version in sorted(expected | {std})
            if not re.search(
                rf"^{re.escape(name)} {re.escape(version)}: ", text, re.MULTILINE
            )
        ]
        self.assertEqual(missing, list[str]())
        self.assertIn(APACHE, text)
        self.assertIn(DATA.read_text(encoding="utf-8"), text)

    def test_third_party_notices_declared(self) -> None:
        """PEP 639, "License files in project formats"."""
        dist = importlib.metadata.distribution("starlightpdf")
        path = f"starlightpdf-{dist.version}.dist-info/licenses/{NOTICES}"
        recorded = [file for file in dist.files or [] if file.as_posix() == path]
        self.assertEqual(len(recorded), 1, f"RECORD lacks {path}")
