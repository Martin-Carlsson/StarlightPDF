"""Runs `ci/workflows.py` on workflow files, and its area with its tools stubs."""

import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
VALID = """\
name: Check pull requests # y
on:
  pull_request:
permissions:
  contents: read
defaults:
  run:
    shell: python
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
      - run: |
          print("hi")
        name: Say hi
"""
DEFAULTS = "defaults:\n  run:\n    shell: python\n"
RUNS_ON = "    runs-on: ubuntu-latest\n"
RUN = '      - run: |\n          print("hi")\n'
NAMED = "        name: Say hi\n"
# Two steps of one name, and a second job like the first.
SCRIPTS = (
    VALID
    + VALID[VALID.index(RUN) :]
    + VALID[VALID.index("  build:\n") :].replace("  build:\n", "  again:\n")
)
SHA = "08eba0b27e820071cde6df949e0beb9ba4906955"
# The first two differ only in punctuation.
FILES = ("a-b.yml", "a_b.yml", "other.yaml")
TOOL = """#!/bin/sh
for f; do grep -qs "bad NAME" -- "${f}" && exit 1; done
exit 0
"""
MYPY = """\
import pathlib
import sys

sys.exit(any("bad mypy" in pathlib.Path(name).read_text() for name in sys.argv[2:]))
"""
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


def shelled(workflow: str, job: str, step: str) -> str:
    """Return VALID with the shell of each level, none where empty."""
    text = mutated(DEFAULTS, DEFAULTS.replace("python", workflow) if workflow else "")
    if job:
        own = f"    defaults:\n      run:\n        shell: {job}\n"
        text = text.replace(RUNS_ON, RUNS_ON + own)
    return text.replace(NAMED, f"{NAMED}        shell: {step}\n") if step else text


def disguised() -> dict[str, str]:
    """Return VALID with a bash step, a key on the way to it in another YAML form."""
    step = shelled("python", "", "bash")
    texts = {
        "run": mutated(RUN, "      - run: echo hi\n        shell: bash\n"),
        "shell": step,
        "defaults": shelled("python", "bash", ""),
        "steps": step,
        "jobs": step,
    }
    cases: dict[str, str] = {}
    for key, text in texts.items():
        before, _, after = text.rpartition(f"{key}:")
        margin = " " * len(before.rpartition("\n")[2])
        cases |= {
            f"{key} escaped": f'{before}"\\x{ord(key[0]):x}{key[1:]}":{after}',
            f"{key} tagged": f"{before}!!str {key}:{after}",
            f"{key} explicit": f"{before}? {key}\n{margin}:{after}",
        }
    return cases


def check(text: str) -> int:
    """Return the exit code with `text` as `ci.yml` next to a valid file."""
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        (root / "other.yml").write_text(VALID)
        (root / "ci.yml").write_text(text)
        (root / "scripts").mkdir()
        shutil.copy(ROOT / "ci" / "workflows.py", root)
        return subprocess.run(
            [sys.executable, "workflows.py", "scripts", "ci.yml", "other.yml"],
            cwd=root,
            capture_output=True,
            check=False,
        ).returncode


def area(bad: str = "hi", at: int = 0) -> int:
    """Return the exit code of area `workflows`, its script number `at` printing `bad`.

    A tool's stub fails on a file that holds "bad " and the tool's name.
    """
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        shutil.copytree(ROOT / "ci", root / "ci")
        (root / "ci/mypy.py").write_text(MYPY)
        (root / "target/bin").mkdir(parents=True)
        for tool, name in (("actionlint", "actionlint"), ("ruff", "$1")):
            (root / "target/bin" / tool).write_text(TOOL.replace("NAME", name))
            (root / "target/bin" / tool).chmod(0o755)
        (root / ".github/workflows").mkdir(parents=True)
        first, *others = "\0".join([SCRIPTS] * len(FILES)).split('"hi"')
        texts = first + "".join(
            f'"{bad if number == at else "hi"}"{text}'
            for number, text in enumerate(others)
        )
        for name, text in zip(FILES, texts.split("\0"), strict=True):
            (root / ".github/workflows" / name).write_text(text)
        return subprocess.run(
            [sys.executable, "ci/check.py", "workflows"],
            cwd=root,
            capture_output=True,
            check=False,
        ).returncode


def missed(tool: str) -> list[int]:
    """Return the numbers of the scripts with which `tool` finds nothing bad."""
    numbers = range(len(FILES) * SCRIPTS.count('"hi"'))
    return [at for at in numbers if not area(f"bad {tool}", at)]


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
                "tag as a step's first key": mutated(RUN, "      - uses: o/r@v1\n"),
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

    def test_run_not_python(self) -> None:
        """Workflow syntax, `defaults.run.shell` and `steps[*].shell`."""
        for shells in (
            ("bash", "python", ""),
            ("bash", "", "python"),
            ("bash", "bash", "python"),
            ("", "python", ""),
            ("", "", "python"),
        ):
            with self.subTest(shells):
                self.assertEqual(check(shelled(*shells)), 0)
        inline = f"{RUNS_ON}    defaults: {{run: {{shell: bash}}}}\n"
        step = shelled("python", "", "bash")
        shell_line = "        shell: bash\n"
        cases = {
            "none": shelled("", "", ""),
            "empty in the job": shelled("python", "''", ""),
            "inline": mutated(RUNS_ON, inline),
            "quoted key": mutated(NAMED, f'{NAMED}        "shell": bash\n'),
            # YAML 1.2.2: 7.3.3 and 7.3.1, a scalar over lines; 9.2, documents; 3.2.1.1,
            # unique keys. YAML 1.1, 5.4: U+2028 breaks a line.
            "shell continued": step.replace("bash", "python\n          -c x {0}"),
            "shell in another value": step
            + '        env:\n          X: "\n        shell: python\n          "\n',
            "shell twice": f"{step}        shell: python\n",
            "shell after U+2028": mutated(RUN, f"{RUN[:-1]} # \u2028{shell_line}"),
            "second document": f"{step}---\n{VALID}",
        }
        cases |= disguised()
        for shell in ("bash", "sh", "python3 {0}"):
            cases |= {
                f"{shell} in the workflow": shelled(shell, "", ""),
                f"{shell} in the job": shelled("python", shell, ""),
                f"{shell} in the step": shelled("python", "", shell),
                f"{shell} in the step of a Python job": shelled("", "python", shell),
            }
        self.assert_fails(cases)

    def test_run_ruff_finding(self) -> None:
        """`ruff check` and `ruff format` get every script, each under `run: |`."""
        self.assertEqual(area(), 0)
        for tool in ("check", "format"):
            with self.subTest(tool):
                self.assertFalse(missed(tool))
        self.assert_fails(
            {
                "one line": mutated(RUN, '      - run: print("hi")\n'),
                "folded": mutated("run: |", "run: >"),
            }
        )

    def test_run_mypy_finding(self) -> None:
        """Mypy gets every script."""
        self.assertEqual(area(), 0)
        self.assertFalse(missed("mypy"))

    def test_actionlint_finding(self) -> None:
        """Actionlint gets every workflow."""
        self.assertEqual(area(), 0)
        self.assertFalse(missed("actionlint"))


if __name__ == "__main__":
    unittest.main()
