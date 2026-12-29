"""Checks workflows and extracts their scripts.

Fails naming each workflow, job or step without a name of its own, each action not
pinned to a commit SHA, each job without permissions of its own or the workflow's, each
secret but GITHUB_TOKEN read outside a job with an environment, where the owner scopes
it, and each script not in Python. Writes each script to DIRECTORY, named by its file's
number, its file, line, job and step.

Usage: workflows.py DIRECTORY FILE...
Reads one YAML form and refuses any other, in which a script could hide: a plain key and
its whole value on a line, each level 2 spaces deeper, so jobs at 2, their keys at 4,
steps at 6, their keys at 8; and `run: |` in a step.
"""

import re
import sys
import textwrap
from collections.abc import Iterator
from itertools import takewhile
from pathlib import Path
from typing import NamedTuple

STEP_KEY = 8
# A quoted, empty or flow value, or a plain one that YAML reads as no key.
VALUE = r"""'[^']*'|"[^"\\]*"|\{\}|\[[\w., -]*\]|[\w$(./](?:(?!: |:$).)*"""
# The value of a step's `run`.
SCRIPT = r"(?:(?<=^ {8}run: )|(?<=^ {6}- run: ))\|"
LINE = re.compile(
    rf" *(?P<item>- )?(?:(?P<key>[A-Za-z_][\w-]*):(?: +(?P<value>{SCRIPT}|{VALUE}))?"
    rf"|(?<=- )(?:{VALUE}))",
    re.ASCII,
)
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
        """The key it starts with."""
        return self.text.lstrip(" -").partition(":")[0]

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


def default_shell(own: dict[str, list[Line]], column: int, inherited: str) -> str:
    """Return the shell that `defaults` at `column` sets, else the `inherited` one."""
    block = own.get("defaults", [])
    run = keys(block, column + 2).get("run", [])
    shell = keys(run, column + 4).get("shell", [])
    if shell:
        # Even if empty: the runner then takes its own.
        return shell[0].value
    # An expression in place of a block is no shell read here, so not Python.
    return next((part[0].value for part in (run, block) if part), "") or inherited


def read(path: Path, raw: list[str]) -> Iterator[Line]:
    """Yield each line but blanks and comments; exit at one in another form."""
    column, opened, script = 0, False, False
    taken: dict[int, set[str]] = {}
    for number, whole in enumerate(raw, 1):
        at = f"{path}: line {number}"
        if not whole.isprintable():
            sys.exit(f"{at}: remove its tab or character that is not printable")
        text = re.sub(r" +#.*", "", whole).rstrip(" ")
        script = script and (not whole.strip() or indent(whole) > STEP_KEY)
        if not text or text.startswith("#"):
            continue
        yield Line(number, text)
        if script:
            continue
        found, start = LINE.fullmatch(text), indent(text)
        if not found or start % 2 or start > column + 2 * opened:
            sys.exit(f"{at}: write a plain `key: value` on it, 2 spaces a level")
        item: str | None = found["item"]
        key: str | None = found["key"]
        if item and start == column:
            sys.exit(f"{at}: put the list 2 spaces deeper than its key")
        column = start + len(item or "")
        taken = {level: names for level, names in taken.items() if level <= start}
        names = taken.setdefault(column, set())
        if key in names:
            sys.exit(f"{at}: give {key} once")
        names.add(key or "")
        opened = key is not None and found["value"] is None
        script = found["value"] == "|"


class Workflow:
    """A workflow file, what is wrong with it and its scripts by file name."""

    def __init__(self, path: Path) -> None:
        """Read and check the workflow at `path`."""
        self.path = path
        # Not splitlines, which also splits where YAML does not.
        self.raw = path.read_text(encoding="utf-8").split("\n")
        self.wrong: list[str] = []
        self.scripts: dict[str, str] = {}
        lines = list(read(path, self.raw))
        top = keys(lines, 0)
        jobs = top.get("jobs", [])
        if "name" not in top or top["name"][0].value in {"", path.name, path.stem}:
            self.wrong.append("give the workflow a name other than its file name")
        if not blocks(jobs, 2):
            self.wrong.append("give it jobs, on their own lines")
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
        shell = default_shell(top, 0, "")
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
        shell = default_shell(own, 4, shell)
        steps = blocks(own.get("steps", []), 6)
        if "steps" in own and (own["steps"][0].value or not steps):
            wrong.append("put its steps on their own lines at 6 spaces")
        for first, *more in steps:
            start = Line(first.number, first.text.replace("-", " ", 1))
            step = keys([start, *more], STEP_KEY)
            name = step["name"][0].value if "name" in step else ""
            if not name or {"run", "uses"}.isdisjoint(step):
                wrong.append(
                    f"name the step at line {first.number} and give it run or uses"
                )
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
    for number, file in enumerate(files, 1):
        workflow = Workflow(Path(file))
        wrong += [f"{file}: {what}" for what in workflow.wrong]
        for name, script in workflow.scripts.items():
            # Numbered, as a-b.yml and a_b.yml give the same name.
            path = Path(directory, f"{number}-{name}")
            path.write_text(script, encoding="utf-8", newline="\n")
    if wrong:
        sys.exit("\n".join(wrong))


main()
