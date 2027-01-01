"""Runs `ci/python-dependencies.py fetch`, then its check, on a small fixture.

A `curl` stub serves each package's PyPI metadata; neither uses the network.
"""

import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from collections.abc import Callable
from functools import partial

ROOT = pathlib.Path(__file__).resolve().parents[2]
MPL = "License :: OSI Approved :: Mozilla Public License 2.0 (MPL 2.0)"
# Each package's version, license expression and classifiers.
PACKAGES = {
    "mypy": ("2.4.1", "MIT", []),
    "Ast_Serialize": ("0.13.1", "MIT OR GPL-3.0-only", []),
    "typing-extensions": ("4.16.0", "PSF-2.0", []),
    "pathspec": ("1.1.1", None, [MPL]),
}
REQUIREMENTS = "# mypy (MIT): the type checker.\n" + "".join(
    f"{n}=={v} \\\n    --hash=sha256:{'0' * 64}\n" for n, (v, _, _) in PACKAGES.items()
)
README = """### Dependencies

| Name | License | Links | What and why |
| --- | --- | --- | --- |
| mypy | [MIT](https://x.invalid/l) | [PyPI](https://pypi.org/project/mypy/) | Needs \
ast.serialize (MIT OR GPL-3.0-only), typing_extensions (PSF-2.0) and \
pathspec (MPL-2.0). |
"""
STUB = """#!/bin/sh
for url; do :; done
url=${url#https://pypi.org/pypi/}
file=$(dirname "$0")/pypi/$(printf '%s' "${url%/json}" | tr / _)
[ -f "$file" ] || exit 22
cat "$file"
"""
# Exits with a connection error FAILURES times, then answers.
FLAKY = """#!/bin/sh
echo run >>"$0.runs"
[ "$(grep -c run "$0.runs")" -gt "${FAILURES}" ] || exit 35
echo '{"info": {"license_expression": "MIT"}}'
"""


def serve(
    root: pathlib.Path, name: str, expression: str | None, classifiers: list[str]
) -> None:
    """Make the `curl` stub answer for `name` at its fixture version."""
    info = {"license_expression": expression, "classifiers": classifiers}
    # PEP 503, normalized names.
    key = re.sub(r"[-_.]+", "-", name).lower()
    path = root.parent / "bin/pypi" / f"{key}_{PACKAGES[name][0]}"
    reply: dict[str, object] = {"info": info}
    path.write_text(json.dumps(reply))


def run(change: Callable[[pathlib.Path], object] | None = None) -> tuple[int, str]:
    """Return the exit status and output of fetch and check on a changed fixture."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        root = base / "repo"
        (root / "ci").mkdir(parents=True)
        shutil.copy2(ROOT / "ci/python-dependencies.py", root / "ci")
        shutil.copy2(ROOT / "ci/lib.py", root / "ci")
        (root / "bindings/python").mkdir(parents=True)
        (root / "bindings/python/requirements-dev.txt").write_text(REQUIREMENTS)
        (root / "deny.toml").write_text('[licenses]\nallow = ["MIT", "ISC"]\n')
        (root / "README.md").write_text(README)
        (base / "bin/pypi").mkdir(parents=True)
        (base / "bin/curl").write_text(STUB)
        (base / "bin/curl").chmod(0o755)
        for name, (_, expression, classifiers) in PACKAGES.items():
            serve(root, name, expression, classifiers)
        if change:
            change(root)
        path = f"{base / 'bin'}{os.pathsep}{os.environ['PATH']}"
        done = subprocess.run(
            [
                "sh",
                "-c",
                '"${PY}" -I "$0" fetch; exec "${PY}" -I "$0"',
                "ci/python-dependencies.py",
            ],
            cwd=root,
            env={**os.environ, "PATH": path, "PY": sys.executable},
            capture_output=True,
            text=True,
            check=False,
        )
        return done.returncode, done.stdout + done.stderr


def fetch(failures: int) -> tuple[int, str, str, int]:
    """Return the status, output, saved licenses and `curl` runs of a flaky fetch."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        root = base / "repo"
        (root / "ci").mkdir(parents=True)
        for name in ("lib.py", "python-dependencies.py"):
            shutil.copy2(ROOT / "ci" / name, root / "ci")
        (root / "deny.toml").write_text('[licenses]\nallow = ["MIT"]\n')
        (root / "bindings/python").mkdir(parents=True)
        (root / "bindings/python/requirements-dev.txt").write_text("mypy==2.4.1\n")
        (base / "bin").mkdir()
        (base / "bin/curl").write_text(FLAKY, newline="\n")
        (base / "bin/curl").chmod(0o755)
        path = f"{base / 'bin'}{os.pathsep}{os.environ['PATH']}"
        env = {"PATH": path, "PY": sys.executable, "FAILURES": str(failures)}
        done = subprocess.run(
            ["sh", "-c", 'exec "${PY}" -I ci/python-dependencies.py fetch'],
            cwd=root,
            env={**os.environ, **env},
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )
        saved = root / "target/python-dependencies.json"
        return (
            done.returncode,
            done.stdout + done.stderr,
            saved.read_text() if saved.exists() else "{}",
            len((base / "bin/curl.runs").read_text().splitlines()),
        )


def edit(path: str, old: str, new: str) -> Callable[[pathlib.Path], None]:
    """Return a change replacing `old` with `new` in `path`."""

    def change(root: pathlib.Path) -> None:
        text = (root / path).read_text()
        if old not in text:
            msg = f"{old!r} not in {path}"
            raise AssertionError(msg)
        (root / path).write_text(text.replace(old, new))

    return change


class PythonDependencies(unittest.TestCase):
    """The fixture passes and each mistake fails."""

    def fails(
        self, name: str, reason: str, change: Callable[[pathlib.Path], object]
    ) -> None:
        """Assert the change fails and the output names `name` and `reason`."""
        status, output = run(change)
        self.assertNotEqual(status, 0, output)
        self.assertIn(name, output)
        self.assertIn(reason, output)

    def test_passes(self) -> None:
        """The valid fixture passes."""
        status, output = run()
        self.assertEqual(status, 0, output)

    def test_inexact_version(self) -> None:
        """PEP 440, version specifiers: anything but `==` fails."""
        req = "bindings/python/requirements-dev.txt"
        for bad in (">=2.4.1", "~=2.4.1", "===2.4.1", "==2.4.1; python_version>'3'"):
            with self.subTest(bad):
                self.fails("mypy", "is not exact", edit(req, "==2.4.1", bad))

    def test_readme(self) -> None:
        """A package the README does not name with its license fails."""
        for old, new in (
            ("ast.serialize (", "ast ("),
            ("pathspec (MPL-2.0)", "pathspec"),
            ("(PSF-2.0)", "(MIT)"),
            ("[MIT](https://x.invalid/l)", "ISC"),
            ("pypi.org/project/mypy/", "pypi.org/project/mypyc/"),
        ):
            with self.subTest(new):
                self.fails("README.md", "no PyPI row", edit("README.md", old, new))

    def test_license_off_the_list(self) -> None:
        """A license off the allow list fails, and exceptions hold by name."""
        off = "is off the allow list"
        for name, expression in (
            ("mypy", "GPL-3.0-only"),
            ("mypy", "MIT AND GPL-3.0-only"),
            ("mypy", "MPL-2.0"),
            ("pathspec", "PSF-2.0"),
            ("typing-extensions", "MPL-2.0"),
        ):
            with self.subTest((name, expression)):
                change = partial(
                    serve, name=name, expression=expression, classifiers=list[str]()
                )
                self.fails(name, off, change)

    def test_no_license(self) -> None:
        """No expression and no single known classifier fails."""
        bsd = "License :: OSI Approved :: BSD License"
        for classifiers in ([], [bsd], [MPL, MPL.replace("2.0", "1.1")]):
            with self.subTest(classifiers):
                self.fails(
                    "pathspec",
                    "no license",
                    partial(
                        serve, name="pathspec", expression=None, classifiers=classifiers
                    ),
                )
        self.fails(
            "mypy",
            "no license",
            lambda r: (r.parent / "bin/pypi/mypy_2.4.1").unlink(),
        )

    def test_lookup_retries_connection_error(self) -> None:
        """A lookup that fails once with a connection error is tried again."""
        status, output, saved, _ = fetch(failures=1)
        self.assertEqual(status, 0, output)
        licenses: dict[str, str | None] = json.loads(saved)
        self.assertEqual(licenses.get("mypy==2.4.1"), "MIT", output)

    def test_lookup_gives_up(self) -> None:
        """Connection errors end it after at most 3 tries, naming URL and error."""
        status, output, _, tries = fetch(failures=99)
        self.assertNotEqual(status, 0, output)
        self.assertIn("https://pypi.org/pypi/mypy/2.4.1/json", output)
        self.assertRegex(output, r"\b35\b")
        self.assertLessEqual(tries, 3, output)


if __name__ == "__main__":
    unittest.main()
