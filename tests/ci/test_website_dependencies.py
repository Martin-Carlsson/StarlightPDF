"""Runs `ci/setup.py website-dependencies`, then its check, on a small fixture.

A `curl` stub serves each package's license; neither uses the network.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest
from collections.abc import Callable
from functools import partial

ROOT = pathlib.Path(__file__).resolve().parents[2]
ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
ALLOW = ["MIT", "Apache-2.0", "BSD-3-Clause", "ISC"]
DIRECT = {
    "svelte": "5.1.0",
    "vite": "npm:rolldown-vite@7.0.1-beta.4",
    "@scope/pkg": "1.0.0",
}
INDIRECT = {
    "dual": ("1.0.0", "GPL-3.0-only OR (ISC AND MIT)"),
    "both": ("1.0.0", "MIT AND BSD-3-Clause"),
    "lightningcss": ("1.2.3", "MPL-2.0"),
    "lightningcss-darwin-arm64": ("1.2.3", "MPL-2.0"),
    "lightningcss-linux-x64-gnu": ("1.2.3", "MPL-2.0"),
    "@img/sharp-darwin-arm64": ("0.3.0", "Apache-2.0 AND LGPL-3.0-or-later"),
    "@img/sharp-libvips-darwin-arm64": ("1.0.0", "LGPL-3.0-or-later"),
    "graceful-fs": ("4.2.11", "BlueOak-1.0.0"),
    "@speed-highlight/core": ("1.2.7", "CC0-1.0"),
}
LICENSES = {
    "svelte": "MIT",
    "rolldown-vite": "MIT",
    "@scope/pkg": "Apache-2.0",
    **{n: lic for n, (_, lic) in INDIRECT.items()},
}
VERSIONS = {
    "svelte": "5.1.0",
    "rolldown-vite": "7.0.1-beta.4",
    "@scope/pkg": "1.0.0",
    **{n: v for n, (v, _) in INDIRECT.items()},
}
STUB = """#!/bin/sh
for url; do :; done
name=${url#https://registry.npmjs.org/}
name=$(printf '%s' "${name%/*}" | sed 's/%2[fF]/\\//')
file=$(dirname "$0")/registry/$(printf '%s' "$name" | tr / _)
[ -f "$file" ] || exit 22
cat "$file"
"""
# Exits with a connection error FAILURES times, then answers.
FLAKY = """#!/bin/sh
echo run >>"$0.runs"
[ "$(grep -c run "$0.runs")" -gt "${FAILURES}" ] || exit 35
echo '{"license": "MIT"}'
"""
README = """### Dependencies

| Name | License | Links | What and why |
| --- | --- | --- | --- |
| svelte | MIT | [npm](https://www.npmjs.com/package/svelte) | UI |
| rolldown-vite | MIT | [npm](https://www.npmjs.com/package/rolldown-vite) | Bundler |
| @scope/pkg | Apache-2.0 | [npm](https://www.npmjs.com/package/@scope/pkg) | Scoped |
"""


def lock(names: list[str], versions: dict[str, str]) -> str:
    """Return a lockfile document listing `names`."""
    body = "".join(
        f"  '{n}@{versions[n]}':\n    resolution: {{}}\n"
        if n.startswith("@")
        else f"  {n}@{versions[n]}:\n    resolution: {{}}\n"
        for n in names
    )
    return f"lockfileVersion: '9.0'\n\npackages:\n\n{body}"


def lockfile(versions: dict[str, str]) -> str:
    """Return a two-document lockfile of every package."""
    names = sorted(versions)
    return lock(names[:4], versions) + "\n---\n" + lock(names[4:], versions)


def run(change: Callable[[pathlib.Path], object] | None = None) -> tuple[int, str]:
    """Return the exit status and output of the check on a changed fixture."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        root = base / "repo"
        shutil.copytree(ROOT / "ci", root / "ci")
        (root / "website").mkdir()
        (root / "deny.toml").write_text(f"[licenses]\nallow = {json.dumps(ALLOW)}\n")
        (root / "README.md").write_text(README)
        package = {"dependencies": DIRECT}
        (root / "website/package.json").write_text(json.dumps(package))
        (root / "website/pnpm-lock.yaml").write_text(lockfile(VERSIONS))
        (base / "bin").mkdir()
        (base / "bin/registry").mkdir()
        (base / "bin/curl").write_text(STUB)
        (base / "bin/curl").chmod(0o755)
        for name, lic in LICENSES.items():
            reply: dict[str, str] = {"license": lic}
            (base / "bin/registry" / name.replace("/", "_")).write_text(
                json.dumps(reply)
            )
        if change:
            change(root)
        path = f"{base / 'bin'}{os.pathsep}{ENV['PATH']}"
        status, output = 0, ""
        for script in ("ci/setup.py", "ci/check.py"):
            done = subprocess.run(  # noqa: S603 arguments are this test's
                [sys.executable, script, "website-dependencies"],
                cwd=root,
                env={**ENV, "PATH": path},
                capture_output=True,
                text=True,
                check=False,
            )
            status, output = done.returncode, output + done.stdout + done.stderr
        return status, output


def fetch(failures: int) -> tuple[int, str, str, int]:
    """Return the status, output, saved licenses and `curl` runs of a flaky fetch."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        root = base / "repo"
        (root / "ci").mkdir(parents=True)
        for name in ("lib.py", "website-dependencies.py"):
            shutil.copy2(ROOT / "ci" / name, root / "ci")
        (root / "deny.toml").write_text('[licenses]\nallow = ["MIT"]\n')
        (root / "website").mkdir()
        (root / "website/package.json").write_text("{}")
        (root / "website/pnpm-lock.yaml").write_text(lock(["@scope/pkg"], VERSIONS))
        (base / "bin").mkdir()
        (base / "bin/curl").write_text(FLAKY, newline="\n")
        (base / "bin/curl").chmod(0o755)
        path = f"{base / 'bin'}{os.pathsep}{os.environ['PATH']}"
        env = {"PATH": path, "PY": sys.executable, "FAILURES": str(failures)}
        done = subprocess.run(
            ["sh", "-c", 'exec "${PY}" -I ci/website-dependencies.py fetch'],
            cwd=root,
            env={**os.environ, **env},
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )
        saved = root / "target/website-dependencies.json"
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


def serve(root: pathlib.Path, name: str, lic: str) -> None:
    """Make the `curl` stub answer with license `lic` for `name`."""
    reply: dict[str, str] = {"license": lic}
    (root.parent / "bin/registry" / name.replace("/", "_")).write_text(
        json.dumps(reply)
    )


def add_package(name: str, lic: str, doc: int) -> Callable[[pathlib.Path], None]:
    """Return a change adding an indirect package to lockfile document `doc`."""

    def change(root: pathlib.Path) -> None:
        path = root / "website/pnpm-lock.yaml"
        docs = path.read_text().split("\n---\n")
        docs[doc] += f"  {name}@9.9.9:\n    resolution: {{}}\n"
        path.write_text("\n---\n".join(docs))
        serve(root, name, lic)

    return change


class WebsiteDependencies(unittest.TestCase):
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
        """A range or tag instead of an exact version fails."""
        for bad in ("^5.1.0", "~5.1.0", ">=5.1.0", "5.x", "latest", "next", "npm:x@^1"):
            with self.subTest(bad):
                change = edit("website/package.json", "5.1.0", bad)
                self.fails("svelte", "is not exact", change)

    def test_readme_row_missing(self) -> None:
        """A direct dependency without a README row fails."""
        self.fails(
            "svelte",
            "no row",
            edit("README.md", "npmjs.com/package/svelte", "example.invalid/s"),
        )
        for old, new in (("| UI |", "|  |"), ("svelte) | UI |", "svelte) |")):
            with self.subTest(new):
                self.fails("svelte", "no row", edit("README.md", old, new))

    def test_readme_license_differs(self) -> None:
        """A README license differing from the package's fails."""
        change = edit("README.md", "| Apache-2.0 |", "| MIT |")
        self.fails("@scope/pkg", "row has", change)

    def test_license_off_the_list(self) -> None:
        """An indirect package off the allow list fails."""
        off = "is off the allow list"
        self.fails("indirect", off, add_package("indirect", "GPL-3.0-only", 0))
        self.fails("other", off, add_package("other", "GPL-3.0-only", 1))
        self.fails(
            "graceful-fs",
            "no license from the registry",
            lambda root: (root.parent / "bin/registry/graceful-fs").unlink(),
        )

    def test_exceptions_are_by_name(self) -> None:
        """Exceptions hold by package name and license."""
        off = "is off the allow list"
        for name in ("some-mpl", "lightningcss-plugin", "lightningcss-linux-evil"):
            with self.subTest(name):
                self.fails(name, off, add_package(name, "MPL-2.0", 0))
        for name in ("graceful-fs", "lightningcss"):
            with self.subTest(name):
                self.fails(name, off, partial(serve, name=name, lic="GPL-3.0-only"))

    def test_lookup_retries_connection_error(self) -> None:
        """A lookup that fails once with a connection error is tried again."""
        status, output, saved, _ = fetch(failures=1)
        self.assertEqual(status, 0, output)
        licenses: dict[str, str | None] = json.loads(saved)
        self.assertEqual(licenses.get("@scope/pkg@1.0.0"), "MIT", output)

    def test_lookup_gives_up(self) -> None:
        """Connection errors end it after at most 3 tries, naming URL and error."""
        status, output, _, tries = fetch(failures=99)
        self.assertNotEqual(status, 0, output)
        self.assertIn("https://registry.npmjs.org/@scope%2Fpkg/1.0.0", output)
        self.assertRegex(output, r"\b35\b")
        self.assertLessEqual(tries, 3, output)


if __name__ == "__main__":
    unittest.main()
