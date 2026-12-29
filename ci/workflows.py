"""Checks workflows and extracts their scripts.

Fails naming each workflow, job or step without a name of its own, each action not
pinned to a commit SHA, each job without permissions of its own or the workflow's, each
secret but GITHUB_TOKEN read outside a job with an environment, where the owner scopes
it, and each script not in Python. Writes each script to DIRECTORY, named by its file,
line, job and step.

Usage: workflows.py DIRECTORY FILE...
Reads the repository's fixed indentation: jobs at 2 spaces, their keys at 4, steps at 6,
their keys at 8.
"""

import re
import sys
import textwrap
from itertools import takewhile
from pathlib import Path
from typing import NamedTuple

STEP_KEY = 8
PIN = re.compile(r"[A-Za-z0-9-]+/[A-Za-z0-9_.-]+(/[^@]+)?@[0-9a-f]{40}")
# Any use in an expression, toJSON(secrets) too.
SECRET = re.compile(
    r"\$\{\{[^}]*(?<![A-Za-z0-9_.-])secrets(?!\.GITHUB_TOKEN\b|[A-Za-z0-9_-])[^}]*\}\}"
)


class Line(NamedTuple):
    """A line's number and its text, without a comment."""

    number: int
    text: str

    @property
    def key(self) -> str:
        """The key it starts with, without quotes."""
        return self.text.lstrip(" -").partition(":")[0].strip(" '\"")

    @property
    def value(self) -> str:
        """What follows the key, without quotes."""
        value = self.text.partition(":")[2].strip(" ")
        quoted = value[:1] in {"'", '"'} and value[1:].endswith(value[0])
        return value[1:-1] if quoted else value


def indent(text: str) -> int:
    """Return the spaces `text` starts with."""
    return len(text) - len(text.lstrip(" "))


def blocks(lines: list[Line], column: int) -> list[list[Line]]:
    """Split `lines` before each one at `column`."""
    found: list[list[Line]] = []
    for line in lines:
        if indent(line.text) == column:
            found.append([line])
        elif found:
            found[-1].append(line)
    return found


def keys(lines: list[Line], column: int) -> dict[str, list[Line]]:
    """Return the block of each key at `column`."""
    return {block[0].key: block for block in blocks(lines, column)}


def default_shell(block: list[Line]) -> str:
    """Return the shell a `defaults` block sets, "" for none."""
    shell = ""
    for line in block:
        if line.key == "shell":
            shell = line.value
        elif line.key != "working-directory" and not line.text.endswith(
            ("defaults:", "run:")
        ):
            # In a form not read here.
            shell = line.text.strip(" ")
    return shell


class Workflow:
    """A workflow file, what is wrong with it and its scripts by file name."""

    def __init__(self, path: Path) -> None:
        """Read and check the workflow at `path`."""
        self.path = path
        # Not splitlines, which also splits where YAML does not.
        self.raw = path.read_text(encoding="utf-8").split("\n")
        self.wrong: list[str] = []
        self.scripts: dict[str, str] = {}
        stripped = (re.sub(r" +#.*", "", text).rstrip(" ") for text in self.raw)
        lines = [
            Line(number, text)
            for number, text in enumerate(stripped, 1)
            if text and not text.startswith("#")
        ]
        top = keys(lines, 0)
        jobs = top.get("jobs", [])
        if "name" not in top or top["name"][0].value in {"", path.name, path.stem}:
            self.wrong.append("give the workflow a name other than its file name")
        if jobs and jobs[0].value:
            self.wrong.append("put its jobs on their own lines")
        elif jobs and not blocks(jobs, 2):
            self.wrong.append("put its jobs at 2 spaces")
        for line in lines:
            if line.key == "uses" and not PIN.fullmatch(line.value):
                self.wrong.append(
                    f"line {line.number}: pin {line.value} to "
                    "owner/repo@<40-hex commit SHA>"
                )
            if SECRET.search(line.text) and line not in jobs:
                self.wrong.append(
                    f"line {line.number}: read the secret in a job with an environment"
                )
        shell = default_shell(top.get("defaults", []))
        for block in blocks(jobs, 2):
            self.job(block, shell, permitted="permissions" in top)

    def job(self, lines: list[Line], shell: str, *, permitted: bool) -> None:
        """Check a job, given the workflow's shell and whether it has permissions."""
        job, own = lines[0].key, keys(lines, 4)
        wrong: list[str] = []
        if "name" not in own or own["name"][0].value in {"", job}:
            wrong.append("give it a name other than its id")
        if not permitted and "permissions" not in own:
            wrong.append("set its permissions, or the workflow's")
        secret = [line.number for line in lines if SECRET.search(line.text)]
        secret += [own["secrets"][0].number] if "secrets" in own else []
        if secret and "environment" not in own:
            wrong.append(f"give it an environment, as it reads a secret: {secret}")
        shell = default_shell(own.get("defaults", [])) or shell
        steps = blocks(own.get("steps", []), 6)
        if "steps" in own and (own["steps"][0].value or not steps):
            wrong.append("put its steps on their own lines at 6 spaces")
        for first, *more in steps:
            start = Line(first.number, first.text.replace("-", " ", 1))
            step = keys([start, *more], STEP_KEY)
            name = step["name"][0].value if "name" in step else ""
            if not name:
                wrong.append(f"name the step at line {first.number}")
            if "run" not in step:
                continue
            run = step["run"][0]
            if (step["shell"][0].value if "shell" in step else shell) != "python":
                wrong.append(
                    f"set the shell of the script at line {run.number} to python"
                )
            if run.value != "|":
                wrong.append(f"put the script at line {run.number} below `run: |`")
            title = f"{self.path.name} {run.number} {job} {name}".lower()
            self.scripts[re.sub(r"[^a-z0-9]+", "-", title) + ".py"] = self.script(run)
        self.wrong += [f"job {job}: {what}" for what in wrong]

    def script(self, run: Line) -> str:
        """Return the script below the line `run`."""
        after = self.raw[run.number :]
        body = takewhile(
            lambda text: not text.strip() or indent(text) > STEP_KEY, after
        )
        return textwrap.dedent("\n".join(body)).rstrip("\n") + "\n"


def main() -> None:
    """Check every workflow and write its scripts."""
    directory, *files = sys.argv[1:]
    wrong: list[str] = []
    for file in files:
        workflow = Workflow(Path(file))
        wrong += [f"{file}: {what}" for what in workflow.wrong]
        for name, script in workflow.scripts.items():
            Path(directory, name).write_text(script, encoding="utf-8", newline="\n")
    if wrong:
        sys.exit("\n".join(wrong))


main()
