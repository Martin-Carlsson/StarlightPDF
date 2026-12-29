"""Runs `ci/check.py tool-dependencies` on a copy of its files.

A `cargo` stub logs each `cargo deny` run and the config it is given, and fails
one whose manifest path holds `FAIL`; each crate ci/setup.py installs is set up
as a crate archive.
"""

import io
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from collections.abc import Callable

ROOT = pathlib.Path(__file__).resolve().parents[2]
CARGO = """#!/bin/sh
echo "$*" >>"${LOG}"
all="$*"
while [ "$#" -gt 1 ]; do
  if [ "$1" = --config ]; then
    cat "$2" >>"${LOG}.config"
    echo '%%' >>"${LOG}.config"
  fi
  shift
done
case "${all}" in
  *"${FAIL-none}"*) exit 1 ;;
  *) exit 0 ;;
esac
"""
# "fetch" or "build", name and version of each crate ci/setup.py installs.
CRATES: list[tuple[str, str, str]] = re.findall(
    r'^ *(fetch|build)\(\s*"([^ "@]+)@([^ "\n]+)"',
    (ROOT / "ci" / "setup.py").read_text(),
    re.MULTILINE,
)
FETCHED = next(name for how, name, _ in CRATES if how == "fetch")
BUILT = next(name for how, name, _ in CRATES if how == "build")


def archive(path: pathlib.Path, top: str, lock: bytes) -> None:
    """Write a gzipped crate archive of `top`/Cargo.toml and `top`/Cargo.lock."""
    with tarfile.open(path, "w:gz") as tar:
        for name, data in (("Cargo.toml", b"[package]\n"), ("Cargo.lock", lock)):
            info = tarfile.TarInfo(f"{top}/{name}")
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))


def setup(root: pathlib.Path) -> None:
    """Unpack each crate as ci/setup.py does; a built one ships another lockfile."""
    for how, name, version in CRATES:
        top = f"{name}-{version}"
        lock = (root / "ci" / "tools" / name / "Cargo.lock").read_bytes()
        packaged = lock if how == "fetch" else b"packaged\n"
        archive(root / "target" / "tools" / f"{top}.crate", top, packaged)
        (root / "target" / "tools" / top).mkdir()
        (root / "target" / "tools" / top / "Cargo.lock").write_bytes(packaged)


def run(
    mutate: Callable[[pathlib.Path], object] | None = None,
) -> tuple[int, str, list[str]]:
    """Return the exit code, cargo log and configs of the check on a changed copy.

    `mutate` changes the copy.
    """
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp) / "repo"
        for name in (
            "ci/check.py",
            "ci/check/tool-dependencies.py",
            "ci/fuzz-areas.txt",
            "ci/lib.py",
            "ci/setup.py",
            "deny.toml",
        ):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, root / name)
        shutil.copytree(ROOT / "ci" / "tools", root / "ci" / "tools")
        (root / "target" / "tools").mkdir(parents=True)
        setup(root)
        stubs = pathlib.Path(tmp) / "bin"
        stubs.mkdir()
        for stub in ("cargo", "cargo-deny"):
            (stubs / stub).write_text(CARGO)
            (stubs / stub).chmod(0o755)
        log = pathlib.Path(tmp) / "log"
        log.touch()
        configs = pathlib.Path(f"{log}.config")
        configs.touch()
        env = {
            **os.environ,
            "PATH": f"{stubs}{os.pathsep}{os.environ['PATH']}",
            "LOG": str(log),
        }
        if mutate:
            mutate(root)
        if (root / "FAIL").exists():
            env["FAIL"] = (root / "FAIL").read_text()
        code = subprocess.run(
            [sys.executable, "ci/check.py", "tool-dependencies"],
            cwd=root,
            env=env,
            capture_output=True,
            check=False,
        ).returncode
        for how, name, version in CRATES:
            used = root / "target" / "tools" / f"{name}-{version}" / "Cargo.lock"
            if (
                code == 0
                and used.read_bytes()
                != (root / "ci" / "tools" / name / "Cargo.lock").read_bytes()
            ):
                msg = f"{how} {name}: checked another lockfile than ci/tools'"
                raise AssertionError(msg)
        return code, log.read_text(), configs.read_text().split("%%\n")[:-1]


def edit(path: pathlib.Path, text: str) -> None:
    """Append `text` to `path`."""
    with path.open("a") as f:
        f.write(text)


class ToolDependencies(unittest.TestCase):
    """Each tool crate's lockfile is checked; each mistake fails."""

    def test_checks_each_lockfile(self) -> None:
        """cargo-deny checks each tool's lockfile against deny.toml and its exceptions.

        A release archive's tree may keep what an update would fix.
        """
        code, log, configs = run()
        self.assertEqual(code, 0)
        runs = log.splitlines()
        self.assertEqual(len(runs), len(CRATES))
        policy = (ROOT / "deny.toml").read_text()
        for (how, name, version), line, config in zip(
            CRATES, runs, configs, strict=True
        ):
            with self.subTest(name):
                self.assertIn(
                    f"--manifest-path target/tools/{name}-{version}/Cargo.toml", line
                )
                self.assertTrue(line.endswith(" check -D warnings licenses advisories"))
                exceptions = ROOT / "ci" / "tools" / name / "exceptions.toml"
                own = exceptions.read_text() if exceptions.exists() else ""
                base = policy
                if how == "fetch":
                    base = policy.replace(
                        "[advisories]\n", '[advisories]\npatched = "allow"\n', 1
                    )
                self.assertEqual(config, base + own)

    def test_each_mistake_fails(self) -> None:
        """Each mistake fails."""
        cases: dict[str, Callable[[pathlib.Path], object]] = {
            "fetched lockfile differs from its crate's": lambda r: edit(
                r / "ci" / "tools" / FETCHED / "Cargo.lock", "\n"
            ),
            "lockfile missing": lambda r: shutil.rmtree(r / "ci" / "tools" / BUILT),
            "lockfile of no tool": lambda r: shutil.copytree(
                r / "ci" / "tools" / BUILT, r / "ci" / "tools" / "other"
            ),
            "crate not set up": lambda r: shutil.rmtree(r / "target" / "tools"),
            "cargo deny fails": lambda r: (r / "FAIL").write_text(f"/{BUILT}-"),
            "stray file": lambda r: (r / "ci" / "tools" / BUILT / "deny.toml").touch(),
            "ignore without a reason": lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '[[advisories.ignore]]\nid = "RUSTSEC-2020-0001"\n',
            ),
            "ignore of nothing": lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '[[advisories.ignore]]\nreason = "Why."\n',
            ),
            "exception without why": lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '[[licenses.exceptions]]\ncrate = "a@1.0.0"\nallow = ["MPL-2.0"]\n',
            ),
            "exception of two licenses": lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '# Why.\n[[licenses.exceptions]]\ncrate = "a@1.0.0"\n'
                'allow = ["MPL-2.0", "GPL-3.0"]\n',
            ),
            "exception of every version": lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '# Why.\n[[licenses.exceptions]]\ncrate = "a"\nallow = ["MPL-2.0"]\n',
            ),
            "a setting": lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '[[advisories.ignore]]\nid = "RUSTSEC-2020-0001"\nreason = "Why."\n'
                'yanked = "allow"\n',
            ),
            "a table": lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '[licenses]\nallow = ["GPL-3.0"]\n',
            ),
        }
        for name, mutate in cases.items():
            with self.subTest(name):
                self.assertNotEqual(run(mutate)[0], 0)

    def test_reasoned_exceptions_pass(self) -> None:
        """An ignore with its reason and a license exception after its why pass."""
        code = run(
            lambda r: edit(
                r / "ci" / "tools" / BUILT / "exceptions.toml",
                '[[advisories.ignore]]\nid = "RUSTSEC-2020-0001"\nreason = "Why."\n\n'
                '[[advisories.ignore]]\ncrate = "a@1.0.0"\nreason = "Why."\n\n'
                '# Why.\n[[licenses.exceptions]]\ncrate = "a@1.0.0"\n'
                'allow = ["MPL-2.0"]\n',
            )
        )[0]
        self.assertEqual(code, 0)


if __name__ == "__main__":
    unittest.main()
