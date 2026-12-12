"""Runs `ci/workflows.sh` on workflow files."""

import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
VALID = """\
name: Check pull requests # y
on:
  pull_request:
permissions:
  contents: read
env:
  name: Decoy
jobs:
  build:
    name: Build and test
    runs-on: ubuntu-latest
    env:
      name: Decoy
    steps: # x
      - name: Check out
        uses: actions/checkout@08eba0b27e820071cde6df949e0beb9ba4906955 # v4
      - name: Set up CodeQL
        uses: "github/codeql-action/init@4e94bd11f71e507f7f87df81788dff88d1dacbfb"
      - run: echo hi
        name: Say hi
"""
SHA = "08eba0b27e820071cde6df949e0beb9ba4906955"
USES = {
    "tag": "actions/checkout@v4",
    "branch": "actions/checkout@main",
    "short SHA": "actions/checkout@08eba0b",
    "uppercase SHA": f"actions/checkout@{SHA.upper()}",
    "local action": "./.github/actions/x",
    "docker image": "docker://alpine@sha256:" + SHA,
    "no owner": f"checkout@{SHA}",
    "dot owner": f"./x@{SHA}",
}


def mutated(old: str, new: str) -> str:
    """Return VALID with the first `old` replaced by `new`."""
    if old not in VALID:
        msg = f"{old!r} not in VALID"
        raise AssertionError(msg)
    return VALID.replace(old, new, 1)


def check(text: str) -> int:
    """Return the exit code with `text` as `ci.yml` next to a valid file."""
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        (root / "other.yml").write_text(VALID)
        (root / "ci.yml").write_text(text)
        (root / "workflows.sh").write_bytes((ROOT / "ci" / "workflows.sh").read_bytes())
        return subprocess.run(
            ["sh", "workflows.sh", "ci.yml", "other.yml"],
            cwd=root,
            capture_output=True,
            check=False,
        ).returncode


class Workflows(unittest.TestCase):
    """A named workflow passes and each missing or default name fails."""

    def assert_fails(self, cases: dict[str, str]) -> None:
        """Assert that VALID passes and each case fails."""
        self.assertEqual(check(VALID), 0)
        for case, text in cases.items():
            with self.subTest(case):
                self.assertNotEqual(check(text), 0)

    def test_workflow_name(self) -> None:
        """Workflow syntax, `name`."""
        self.assert_fails(
            {
                "missing": mutated("name: Check pull requests # y\n", ""),
                "file name": mutated("Check pull requests", "ci"),
                "file name with extension": mutated("Check pull requests", "ci.yml"),
            }
        )

    def test_job_name(self) -> None:
        """Workflow syntax, `jobs.<job_id>.name`."""
        self.assert_fails(
            {
                "missing": mutated("    name: Build and test\n", ""),
                "job id": mutated("Build and test", "build"),
                "jobs at 4 spaces": mutated("  build:\n", "    build:\n"),
                "jobs inline": mutated("jobs:\n", "jobs: {}\n"),
            }
        )

    def test_step_name(self) -> None:
        """Workflow syntax, `jobs.<job_id>.steps[*].name`."""
        self.assert_fails(
            {
                "run step": mutated("        name: Say hi\n", ""),
                "bare dash": mutated("      - name: Check out\n", "      -\n"),
                "steps inline": mutated("    steps: # x\n", "    steps: []\n"),
                "steps flush with steps": mutated(
                    "      - name: Check", "    - name: Check"
                ),
                "name only under with": mutated(
                    "      - name: Check out\n        uses: actions/checkout@",
                    "      - with:\n          name: x\n        uses: actions/checkout@",
                ),
            }
        )

    def test_uses_pin(self) -> None:
        """Security hardening for GitHub Actions, using third-party actions."""
        self.assert_fails(
            {
                f"{case} in a step": mutated(f"actions/checkout@{SHA}", ref)
                for case, ref in USES.items()
            }
            | {
                "tag in a reusable workflow": mutated(
                    "    runs-on: ubuntu-latest\n",
                    "    uses: o/r/.github/workflows/w.yml@v1\n",
                ),
                "tag as a step's first key": mutated(
                    "      - run: echo hi\n", "      - uses: o/r@v1\n"
                ),
            }
        )

    def test_permissions(self) -> None:
        """Workflow syntax, `permissions` and `jobs.<job_id>.permissions`."""
        top = "permissions:\n  contents: read\n"
        own = mutated(top, "").replace(
            "    runs-on:", "    permissions: {}\n    runs-on:", 1
        )
        self.assertEqual(check(own), 0)
        self.assert_fails(
            {
                "neither": mutated(top, ""),
                "one job lacks them": own
                + "  lint:\n    name: Lint\n    runs-on: ubuntu-latest\n",
                "job's only under env": mutated(top, "").replace(
                    "      name: Decoy\n", "      name: Decoy\n      permissions: {}\n"
                ),
            }
        )

    def test_secrets_need_an_environment(self) -> None:
        """Using environments for deployment, environment secrets."""
        env = "    env:\n      name: Decoy\n"
        reads = "    env:\n      T: ${{ secrets.T }}\n"
        scoped = mutated(env, "    environment: website\n" + reads)
        github = mutated(env, "    env:\n      T: ${{ secrets.GITHUB_TOKEN }}\n")
        self.assertEqual(check(scoped), 0)
        self.assertEqual(check(github), 0)
        # Not an expression, or another context's property.
        said = mutated(
            env, "    # Holds no secrets.\n    env:\n      T: ${{ inputs.secrets }}\n"
        )
        self.assertEqual(check(said), 0)
        self.assert_fails(
            {
                "job env": mutated(env, reads),
                "step": mutated(
                    "        name: Say hi\n",
                    "        name: Say hi\n        env:\n"
                    "          T: ${{ secrets['T'] }}\n",
                ),
                "inherited": mutated(env, "    secrets: inherit\n"),
                "all at once": mutated(
                    env, "    env:\n      T: ${{ toJSON(secrets) }}\n"
                ),
                "workflow env": mutated("  name: Decoy\n", "  T: ${{ secrets.T }}\n"),
                "environment of another job": scoped
                + "  lint:\n    name: Lint\n    runs-on: ubuntu-latest\n"
                + reads,
            }
        )


if __name__ == "__main__":
    unittest.main()
