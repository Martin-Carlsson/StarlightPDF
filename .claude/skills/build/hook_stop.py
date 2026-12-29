"""Refusing to stop: subagent and stop."""

import json
import os
import re
import shutil
from pathlib import Path
from typing import NamedTuple, cast

from hook_ci import checks as ci_checks
from hook_run import ask, drop_copies, tree
from hook_state import (
    AGAIN,
    BEHIND,
    CLOCK,
    COUNT,
    DONE,
    HOOK,
    LOCK,
    MERGE,
    MERGED,
    RESULTS,
    REVIEWED,
    STATE,
    alive,
    checks,
    failing,
    lines,
    link,
    pull_request,
    read,
    refuse,
    remove,
    values,
)

LIVE = ("running", "pending")
HEADS = 3


class Task(NamedTuple):
    """A background task."""

    id: str
    type: str
    status: str
    command: str


class Input(NamedTuple):
    """What a hook's input names."""

    agent: str
    agent_transcript: str
    transcript: str
    tasks: list[Task]


def member(value: object, key: str) -> object:
    """Read KEY of VALUE, if an object."""
    return cast("dict[str, object]", value).get(key) if isinstance(value, dict) else ""


def text_of(value: object, key: str) -> str:
    """Read KEY of VALUE, if a string of an object."""
    found = member(value, key)
    return found if isinstance(found, str) else ""


def path_of(value: object, key: str) -> str:
    """Read KEY of VALUE, if a string that can be a path."""
    found = text_of(value, key)
    try:
        return "" if b"\0" in os.fsencode(found) else found
    except UnicodeEncodeError:
        return ""


def parse(text: str) -> Input:
    """Read the input TEXT; malformed, it names nothing."""
    try:
        data: object = json.loads(text)
    except (ValueError, RecursionError):
        data = None
    listed = member(data, "background_tasks")
    tasks = cast("list[object]", listed) if isinstance(listed, list) else []
    return Input(
        name(text_of(data, "agent_id")) if isinstance(listed, list) else "",
        path_of(data, "agent_transcript_path"),
        path_of(data, "transcript_path"),
        [
            Task(
                name(text_of(task, "id")),
                text_of(task, "type"),
                text_of(task, "status"),
                text_of(task, "command"),
            )
            for task in tasks
        ],
    )


def name(text: str) -> str:
    """TEXT, if made as an id is."""
    return text if re.fullmatch("[A-Za-z0-9_-]+", text) else ""


def subagent(text: str) -> None:
    """Refuse the stop of the subagent TEXT names while a shell it started runs."""
    given = parse(text)
    if not given.agent:
        return
    count = f"{COUNT}.{given.agent}"
    log = read(given.agent_transcript)
    for task in given.tasks:
        started = f"Command running in background with ID: {task.id}."
        live = task.type == "shell" and task.status in LIVE
        if live and task.id and started in log:
            # As JSON holds it, on one line.
            shown = json.dumps(task.command, ensure_ascii=False)[1:-1]
            refuse(
                f"your background command ends when you stop; wait for it: {shown}",
                count,
            )
    remove(count)


def waits(text: str) -> bool:
    """Whether TEXT lists a live subagent, or a running check or subagent's shell."""
    given = parse(text)
    if any(task.type == "subagent" and task.status in LIVE for task in given.tasks):
        return True
    shells = [
        task
        for task in given.tasks
        if task.type == "shell" and task.status == "running"
    ]
    # The main session's background check, while a live process holds the check lock.
    if alive(link(LOCK)) and any(
        re.search(r"hook\.py[\"']? check", task.command) for task in shells
    ):
        return True
    # A running shell whose id a subagent's transcript holds.
    if not given.transcript:
        return False
    agents = Path(f"{given.transcript.removesuffix('.jsonl')}/subagents")
    logs = [read(str(path)) for path in sorted(agents.glob("agent-*.jsonl"))]
    return any(task.id and task.id in log for task in shells for log in logs)


def stop(text: str) -> None:
    """Refuse the stop until the build is done."""
    if waits(text):
        return
    checked()
    head = ask("git", "rev-parse", "HEAD")
    current(head)
    if not any(values("pr: ")):
        refuse(f"checks pass; open the pull request and add 'pr: <url>' to {STATE}")
    url = pull_request()
    followed(url)
    if not any(values("comment: ")):
        refuse(
            f"CI is green; post the ideas and retro comment on {url} "
            f"and add 'comment: <url>' to {STATE}"
        )
    if not Path(MERGED).is_file() or merged() != head:
        refuse(f"comment recorded; run the merge command on the current head: {MERGE}")
    shutil.copyfile(STATE, DONE)
    remove(COUNT, CLOCK, MERGED)
    drop_copies()


def merged() -> str:
    """Return the head merge last ran on."""
    return read(MERGED).rstrip("\n")


def checked() -> None:
    """Refuse until the checks pass on the current files and these are reviewed."""
    if not checks():
        refuse(f"no check: lines in {STATE}")
    if not Path(RESULTS).is_file():
        refuse(f"the checks have not run; run: {AGAIN}")
    if check := failing():
        refuse(f"check not passing: {check}; delegate the fix, then run: {AGAIN}")
    files = tree()
    if f"tree {files}" not in lines(RESULTS):
        refuse(f"files changed since the checks ran; run: {AGAIN}")
    if files not in lines(REVIEWED):
        refuse(
            "checks pass; review the current files and, once clean, "
            f"run: {HOOK} reviewed"
        )


def current(head: str) -> None:
    """Refuse while HEAD is one of the first HEADS that merge found behind main."""
    behind = lines(BEHIND)
    if merged() == head and head in behind and len(behind) <= HEADS:
        refuse(
            f"head is behind main; merge origin/main, run {AGAIN}, review the changed "
            f"lines, run: {HOOK} reviewed, push, record a new verdict, then run {MERGE}"
        )


def followed(url: str) -> None:
    """Refuse until the CI of the pull request URL passes.

    A code scanning alert alone is left to the merge command.
    """
    found = ci_checks(url)
    if found.error:
        refuse(f"gh failed: {found.error}")
    if found.has("fail", "cancel"):
        refuse(
            f"CI failing on {url}; delegate the fix, review the changed lines, "
            f"run: {HOOK} reviewed, push, then follow the new run"
        )
    if found.has("pending"):
        refuse(f"CI pending on {url}; wait with: {HOOK} ci (Bash timeout 600000)")
