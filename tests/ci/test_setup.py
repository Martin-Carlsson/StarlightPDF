"""Runs `sh ci/setup.sh` for a Node.js area whose `node` has no npm beside it.

Stubs that fail stand in for every tool that could download; none uses the network.
"""

import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
NODE = """#!/bin/sh
if [ "${1-}" = --version ]; then echo v24.0.0; fi
"""
# Each fails, so nothing downloads; npm and npx sit apart from node.
OFFLINE = ("cargo", "curl", "npm", "npx", "rustup", "wget")


def setup(area: str) -> tuple[int, str]:
    """Return the exit status and stderr of setup for `area` in a copy of `ci/`."""
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp)
        shutil.copytree(ROOT / "ci", base / "repo/ci")
        (base / "node").mkdir()
        (base / "node/node").write_text(NODE)
        (base / "node/node").chmod(0o755)
        (base / "offline").mkdir()
        for name in OFFLINE:
            (base / "offline" / name).write_text("#!/bin/sh\nexit 1\n")
            (base / "offline" / name).chmod(0o755)
        (base / "home").mkdir()
        env = {
            k: v
            for k, v in os.environ.items()
            if not k.startswith(("GITHUB_", "RUNNER_", "CARGO", "RUSTUP", "NPM_"))
        }
        env |= {
            "PATH": os.pathsep.join(
                (str(base / "node"), str(base / "offline"), "/usr/bin", "/bin")
            ),
            "HOME": str(base / "home"),
            "CARGO_HOME": str(base / "home/.cargo"),
            "RUSTUP_HOME": str(base / "home/.rustup"),
            "TMPDIR": tmp,
            "AREA": area,
        }
        done = subprocess.run(
            ["sh", "-c", 'exec sh ci/setup.sh "${AREA}"'],
            cwd=base / "repo",
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )
        return done.returncode, done.stderr


class Setup(unittest.TestCase):
    """Setup fails early and says why."""

    def test_node_without_npm(self) -> None:
        """A JavaScript or website area fails naming npm and the area."""
        for area in ("javascript", "website"):
            with self.subTest(area):
                status, err = setup(area)
                self.assertNotEqual(status, 0, err)
                self.assertIn("npm", err)
                self.assertIn(area, err)


if __name__ == "__main__":
    unittest.main()
