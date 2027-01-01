"""Runs `ci/setup.py` where `node` has no npm beside it and where a download fails.

Stubs stand in for every tool that could download; none uses the network.
"""

import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from hashlib import sha256

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Each says it ran and fails, so nothing downloads; npm and npx sit apart from node.
OFFLINE = ("cargo", "curl", "npm", "npx", "rustup", "wget")
RAN = "offline stub ran"
LIMIT = "DOWNLOAD_SECONDS = 30"
# Logs its arguments; then $n is the number of this run and $2 the file to write.
CURL = """#!/bin/sh
echo "$*" >> '{base}/calls'
n=$(wc -l < '{base}/calls')
until [ "$1" = -o ]; do shift || exit 2; done
"""
DOWNLOAD = "cp '{base}/archive' \"$2\""


def run(base: pathlib.Path, area: str) -> subprocess.CompletedProcess[str]:
    """Run setup for `area` in `base`/repo, with the stubs of `base` on the PATH."""
    (base / "home").mkdir()
    (base / "tmp").mkdir()
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("GITHUB_", "RUNNER_", "CARGO", "RUSTUP", "NPM_"))
    }
    env |= {
        "PATH": os.pathsep.join(
            (
                str(base / "node"),
                str(base / "offline"),
                "/usr/bin",
                "/bin",
            )
        ),
        "HOME": str(base / "home"),
        "CARGO_HOME": str(base / "home/.cargo"),
        "RUSTUP_HOME": str(base / "home/.rustup"),
        "TMPDIR": str(base / "tmp"),
    }
    return subprocess.run(  # noqa: S603 arguments are this test's
        [sys.executable, "ci/setup.py", area],
        cwd=base / "repo",
        env=env,
        capture_output=True,
        text=True,
        check=False,
        timeout=30,
    )


def setup(area: str) -> tuple[int, str, list[str]]:
    """Return the status, stderr and leftover temporary files of setup for `area`.

    It runs in a copy of `ci/`.
    """
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        shutil.copytree(ROOT / "ci", base / "repo/ci")
        (base / "node").mkdir()
        (base / "node/node").write_text("#!/bin/sh\n")
        (base / "node/node").chmod(0o755)
        (base / "offline").mkdir()
        for name in OFFLINE:
            (base / "offline" / name).write_text(
                f"#!/bin/sh\necho '{RAN}' >&2\nexit 1\n"
            )
            (base / "offline" / name).chmod(0o755)
        done = run(base, area)
        return done.returncode, done.stderr, [p.name for p in (base / "tmp").iterdir()]


def download(curl: str, lib: str = "") -> tuple[int, str, list[str]]:
    """Return the status, output and downloaded URLs of setup for audits.

    Its `curl` runs the sh commands `curl`; `lib` is the text of `ci/lib.py` if changed.
    """
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        shutil.copytree(ROOT / "ci", base / "repo/ci")
        if lib:
            (base / "repo/ci/lib.py").write_text(lib, encoding="utf-8")
        (base / "cargo-vet").touch()
        with tarfile.open(base / "archive", "w:xz") as archive:
            archive.add(base / "cargo-vet", "cargo-vet")
        digest = sha256((base / "archive").read_bytes()).hexdigest()
        script = base / "repo/ci/setup.py"
        text = script.read_text(encoding="utf-8")
        script.write_text(
            re.sub('"[0-9a-f]{64}"', f'"{digest}"', text), encoding="utf-8"
        )
        (base / "offline").mkdir()
        for name, stub in (
            ("cargo", "#!/bin/sh\n"),
            ("curl", (CURL + curl).replace("{base}", tmp)),
            ("rustup", "#!/bin/sh\n"),
        ):
            (base / "offline" / name).write_text(stub)
            (base / "offline" / name).chmod(0o755)
        done = run(base, "audits")
        calls = (base / "calls").read_text().splitlines()
        return (
            done.returncode,
            done.stdout + done.stderr,
            [call.split()[-1] for call in calls],
        )


class Setup(unittest.TestCase):
    """Setup survives a passing failure, else fails early and says why."""

    def test_node_without_npm(self) -> None:
        """A JavaScript or website area fails first, naming npm and the area."""
        for area in ("javascript", "website"):
            with self.subTest(area):
                status, err, left = setup(area)
                self.assertNotEqual(status, 0, err)
                self.assertIn("npm", err)
                self.assertIn(area, err)
                self.assertNotIn(RAN, err)
                self.assertFalse(left, left)

    def test_download_retries_connection_error(self) -> None:
        """A download that fails to connect once is tried again."""
        status, log, urls = download(f'[ "$n" -gt 1 ] || exit 35\n{DOWNLOAD}')
        self.assertEqual(status, 0, log)
        self.assertEqual(len(urls), 2, log)

    def test_download_gives_up(self) -> None:
        """A third connection error is final; one line names the URL and the error."""
        status, log, urls = download("exit 35")
        self.assertNotEqual(status, 0, log)
        self.assertEqual(len(urls), 3, log)
        self.assertRegex(log, rf"(?m)^(?=.*{re.escape(urls[-1])}).*\b35\b")

    def test_download_hang_gives_up(self) -> None:
        """A third download that hangs is final; the log names the URL."""
        lib = (ROOT / "ci/lib.py").read_text(encoding="utf-8")
        self.assertTrue(LIMIT in lib, f"ci/lib.py: no {LIMIT}")
        status, log, urls = download(
            "exec sleep 60", lib.replace(LIMIT, "DOWNLOAD_SECONDS = 2")
        )
        self.assertNotEqual(status, 0, log)
        self.assertEqual(len(urls), 3, log)
        self.assertIn(urls[-1], log)

    def test_download_404_once(self) -> None:
        """A 404, curl's exit 22, is final."""
        status, log, urls = download("exit 22")
        self.assertNotEqual(status, 0, log)
        self.assertEqual(len(urls), 1, log)

    def test_download_checksum_mismatch_once(self) -> None:
        """A download of another checksum is final."""
        status, log, urls = download('echo other > "$2"')
        self.assertNotEqual(status, 0, log)
        self.assertEqual(len(urls), 1, log)


if __name__ == "__main__":
    unittest.main()
