"""Refusing a tool call: tool."""

import contextlib
import re

import hook_bash
from hook_state import AGAIN, MERGE, RESULTS, checks, failing, lines, stop

# The plain match over the whole input, for a command that can't be classified.
PLAIN = {
    "prompt": ("hook.py prompt", 'hook.py\\" prompt', "hook.py' prompt"),
    "merge": ("gh pr merge",),
    "create": ("gh pr create", "gh pr new"),
}


def tool(text: str) -> set[str]:
    """Refuse the tool call TEXT if none may run it.

    Returns what a Bash command runs, create and rm still to be judged.
    """
    if calls("AskUserQuestion", text):
        stop(
            "the user is away; make the choice you would recommend and record it",
            2,
        )
    if calls("Agent|SendMessage", text) and (line := trailer(text)):
        stop(
            "no Co-Authored-By trailer in a brief or message; "
            f"each agent adds its own: {line}",
            2,
        )
    if not calls("Bash", text):
        return set()
    runs = {
        flag for flag, names in PLAIN.items() if any(name in text for name in names)
    }
    with contextlib.suppress(Exception):
        runs = hook_bash.classify(text)
    if "prompt" in runs:
        stop("only a user prompt restarts the clock", 2)
    if "merge" in runs:
        stop(f"only the merge command merges during a build: {MERGE}", 2)
    return runs


def calls(names: str, text: str) -> bool:
    """Whether TEXT calls a tool of NAMES, a regular expression."""
    space = "[ \t\v\f\r]*"
    return bool(re.search(f'"tool_name"{space}:{space}"(?:{names})"', text))


def trailer(text: str) -> str:
    """Find the first line naming a co-author in a string of TEXT."""
    # Escaped backslashes and quotes are set aside, so lines split only on line breaks
    # and string ends.
    aside = text.replace("\\\\", "\003").replace('\\"', "\004")
    for line in aside.replace("\\n", '"').split('"'):
        if re.search("co-authored-by:", line, re.ASCII | re.IGNORECASE):
            return line.replace("\003", "\\").replace("\004", '"')
    return ""


def create(tree: str) -> None:
    """Refuse opening a pull request until every check passes on the files TREE."""
    if not checks() or failing() or f"tree {tree}" not in lines(RESULTS):
        stop(
            "every check must pass, or also fail on main, on the current files first: "
            f"{AGAIN}",
            2,
        )


def delete() -> None:
    """Refuse an rm."""
    stop(
        "rm prompts unless each path is literal: name it, with no variable, "
        "substitution, glob or earlier cd in the call",
        2,
    )
