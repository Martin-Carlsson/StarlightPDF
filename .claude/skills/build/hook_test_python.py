"""The hook's own Python: the version it needs, and `check`'s lints of it."""

import json
import sys

from hook_test_base import ROOT, SKILL, Fixture, case, lines, read
from hook_test_check import linted, names


def member(value: object, key: str) -> object:
    """Return `value[key]`, or of a list's first item."""
    if isinstance(value, list) and value:
        items: list[object] = value
        return member(items[0], key)
    if isinstance(value, dict):
        entries: dict[object, object] = value
        return entries.get(key)
    return None


def wired(event: str) -> str:
    """Return the command .claude/settings.json runs on `event`."""
    settings: object = json.loads(read(ROOT / ".claude" / "settings.json"))
    entries = member(member(settings, "hooks"), event)
    return str(member(member(entries, "hooks"), "command"))


def stop_command(t: Fixture) -> str:
    """Return the Stop hook's command, a YAML scalar in SKILL.md's front matter."""
    front = read(SKILL / "SKILL.md").split("---\n")[1]
    after = [line.strip() for line in lines(front.split("\n  Stop:\n")[1])]
    found = [line for line in after if line.startswith("command: ")]
    t.assertEqual(len(found), 1, front)
    value = found[0].removeprefix("command: ")
    if value.startswith("'"):
        t.assertRegex(value, r"\A'(?:[^']|'')*'\Z")
        return value[1:-1].replace("''", "'")
    if value.startswith('"'):
        decoded: object = json.loads(value)
        return str(decoded)
    # In a plain scalar these start a mapping, a comment or a block.
    t.assertNotRegex(value, r": | #|\A[|>&*!%@`{\[]|:\Z")
    return value


def needs_python(t: Fixture, line: str) -> None:
    """Assert that hook command `line` refuses without Python 3.11 or newer."""
    t.reset()
    t.write(".claude/skills/build/hook.py", "raise SystemExit(0)\n")
    none, old, new = (t.tmp / name for name in ("none", "old", "new"))
    none.mkdir()
    # What `python3 -c` exits with where the version test fails.
    t.script(old / "python3", "#!/bin/sh\nexit 1\n")
    new.mkdir()
    (new / "python3").symlink_to(sys.executable)
    for path in (none, old):
        done = t.call("/bin/sh", "-c", line, env={"PATH": str(path)})
        t.assertEqual(done.code, 2, f"{path.name}: {done.text}")
        t.assertIn("Python 3.11 or newer", done.err)
    done = t.call("/bin/sh", "-c", line, env={"PATH": str(new)})
    t.assertEqual(done.code, 0, done.text)


@case(
    "tool: without Python 3.11 or newer, refuses with status 2 and names the"
    " requirement",
)
def _(t: Fixture) -> None:
    needs_python(t, wired("PreToolUse"))


@case(
    "stop: without Python 3.11 or newer, refuses with status 2 and names the"
    " requirement",
)
def _(t: Fixture) -> None:
    needs_python(t, stop_command(t))


@case(
    "subagent: without Python 3.11 or newer, refuses with status 2 and names the"
    " requirement",
)
def _(t: Fixture) -> None:
    needs_python(t, wired("SubagentStop"))


@case("check: a ruff finding in a changed Python file under .claude fails")
def _(t: Fixture) -> None:
    path = ".claude/mods/unused.py"
    done = linted(t, path, '"""Doc."""\n\nimport os\n')
    names(t, done, "ruff", path, "F401", f"--> {path}:3:8")


@case("check: a mypy finding in a changed Python file under .claude fails")
def _(t: Fixture) -> None:
    path = ".claude/skills/build/typed.py"
    done = linted(t, path, '"""Doc."""\n\nX: int = "a"\n')
    names(t, done, "mypy", path, f"{path}:3: error:")
