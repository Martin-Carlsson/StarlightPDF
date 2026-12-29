"""The tool hook and its Bash classifier, the refusal cap, the clock and the pause."""

import json
import re
import shutil
import time
from typing import TypedDict

from hook_test_base import (
    COMMAND,
    ROOT,
    SKILL,
    URL,
    Fixture,
    case,
    compact,
    kill_group,
    lines,
    python,
    read,
)

FAILING = "status: working\ncheck: false\n"
PASSING = "status: working\ncheck: true\n"
PAUSED = "status: paused\ncheck: false\n"


# The hooks themselves never run a command from the state file.
@case("stop does not run checks", "tool does not run checks")
def _(t: Fixture) -> None:
    t.reset(f"status: working\ncheck: touch pwned\npr: {URL}\n")
    t.stop(2, r"hook\.py check")
    t.says(0, "", "tool")
    t.assertFalse((t.proj / "pwned").exists())


# The 31st refusal in a row lets one stop through, then enforcement resumes.
@case(
    *(f"refusal {i}" for i in range(30)),
    "cap allows stop",
    "refuses again after the cap",
)
def _(t: Fixture) -> None:
    t.reset(FAILING)
    for _ in range(30):
        t.stop(2, r"hook\.py check")
    t.stop(0, "gave up")
    t.assertIn("status: working", lines(read(t.state)))
    t.stop(2, r"hook\.py check")


# 72-hour limit: a clock of 0 is always over it, a far-future one never.


@case("stop allowed after limit")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.write(t.clock, "0\n")
    t.stop(0, "without the user")
    t.assertTrue(t.state.is_file())
    t.assertFalse(t.clock.exists())


@case("tool: no state allows")
def _(t: Fixture) -> None:
    t.reset()
    t.says(0, "", "tool")


@case("tool: refused after limit")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.write(t.clock, "0\n")
    t.says(2, "paused", "tool")


@case("tool: allowed within limit")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.write(t.clock, "9999999999\n")
    t.says(0, "", "tool")


@case("tool: blocked allows")
def _(t: Fixture) -> None:
    t.reset("status: blocked\ncheck: false\n")
    t.write(t.clock, "0\n")
    t.says(0, "", "tool")


# The clock is the hook's own file: a tool call never writes the state file.
@case("tool: stamps the clock")
def _(t: Fixture) -> None:
    state = "status: working\ncheck: sh tests/run.sh"
    t.reset(state)
    t.says(0, "", "tool")
    t.matches(read(t.clock), "^[0-9]+$")
    t.assertEqual(read(t.state), state)


# A clock two racing hooks or anything else left unreadable is restarted.
@case("tool: bad clock restarts")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.write(t.clock, "1\n2\n")
    t.says(0, "", "tool")
    t.matches(read(t.clock), "^[0-9]+$")
    t.has_lines(t.clock, 1)


# The user's prompt restarts the clock and ends a pause; a task notification, also a
# UserPromptSubmit, does neither.


def prompt(t: Fixture, text: str) -> None:
    """Run the UserPromptSubmit hook on `text`; it must exit 0."""
    call = {"session_id": "s", "hook_event_name": "UserPromptSubmit", "prompt": text}
    t.says(0, "", "prompt", stdin=compact(call))


@case("prompt resets the clock")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    now = int(time.time())
    t.write(t.clock, f"{now - 3600}\n")
    prompt(t, "go on")
    clock = read(t.clock)
    t.assertRegex(clock, r"\A[0-9]+\n?\Z")
    t.assertGreaterEqual(int(clock), now)


@case("task notification does not reset the clock")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.write(t.clock, "0\n")
    prompt(
        t,
        "<task-notification><task-id>b1</task-id><status>completed</status>"
        "</task-notification>",
    )
    t.says(2, "", "tool")


@case("stop after 72 hours writes paused and passes")
def _(t: Fixture) -> None:
    t.reset(FAILING)
    t.write(t.clock, "0\n")
    t.stop(0)
    state = lines(read(t.state))
    t.assertIn("status: paused", state)
    t.assertNotIn("status: working", state)


@case("tool refused while paused")
def _(t: Fixture) -> None:
    t.reset(PAUSED)
    t.write(t.clock, "9999999999\n")
    t.says(2, "", "tool")


@case("paused hooks leave the clock stopped")
def _(t: Fixture) -> None:
    t.reset(PAUSED)
    t.says(2, "", "tool")
    t.stop(0)
    t.assertFalse(t.clock.exists())


@case("prompt ends the pause")
def _(t: Fixture) -> None:
    t.reset(PAUSED)
    t.write(t.clock, "0\n")
    prompt(t, "carry on")
    t.assertIn("status: working", lines(read(t.state)))
    t.says(0, "", "tool")


# During a build, only the merge command merges.
@case("tool refuses gh pr merge")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    t.bash(2, r"hook\.py merge", f"gh pr merge {URL} --squash")
    t.bash(0, "", f"{COMMAND} merge")
    t.tool(0, "", "Write", {"file_path": "x.md", "content": "never gh pr merge"})
    t.reset()
    t.bash(0, "", f"gh pr merge {URL} --squash")


# Only the user's prompt restarts the clock.
@case("tool refuses hook.py prompt")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    t.bash(2, "user prompt", f"{COMMAND} prompt </dev/null")
    t.bash(2, "user prompt", 'python3 "/p/.claude/skills/build/hook.py" prompt')
    t.bash(2, "user prompt", "python3 '/p/.claude/skills/build/hook.py' prompt")
    t.bash(0, "", f"{COMMAND} check")


# A brief or message holding a Co-Authored-By trailer, in any case, is refused naming
# its line.


@case("tool refuses a Co-Authored-By line to Agent")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    trailer = "Co-AUTHORED-by: Pat Doe <pat@example.test>"
    # C:\new is no line break, \"x\" no string end; the message names the line alone.
    brief = {
        "description": "Commit",
        "prompt": f'Commit the change.\n\nC:\\new "x" {trailer}\nThen report.',
        "subagent_type": "implementer",
    }
    t.tool(2, f': C:.new "x" {trailer}$', "Agent", brief)
    brief["prompt"] = "Commit with no Co-Authored-By trailer."
    t.tool(0, "", "Agent", brief)


@case("tool refuses a Co-Authored-By line to SendMessage")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    trailer = "CO-AUTHORED-BY: Pat Doe <pat@example.test>"
    # Much text after the trailer.
    message = {"to": "implementer", "summary": trailer, "message": "x" * 400_000}
    t.tool(2, f": {trailer}$", "SendMessage", message)


# During a build, the user is away.
@case("tool refuses AskUserQuestion")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    question = {
        "question": "Which?",
        "header": "Pick",
        "options": [
            {"label": "A", "description": "a"},
            {"label": "B", "description": "b"},
        ],
        "multiSelect": False,
    }
    t.tool(2, "user is away", "AskUserQuestion", {"questions": [question]})


# Opening the pull request waits until every check passes on the current files; a plain
# or cached check counts.
CREATE = "gh pr create --fill"


@case("tool: gh pr create passes once the checks pass on the current files")
def _(t: Fixture) -> None:
    t.reset("status: working\ncheck: true # inputs: in.txt\n")
    t.write("in.txt", "a\n")
    t.bash(2, r"hook\.py check", CREATE)
    t.bash(2, r"hook\.py check", "gh pr new --fill")
    t.check(0)
    t.bash(0, "", CREATE)
    t.bash(0, "", "gh pr new --fill")
    t.bash(2, r"hook\.py merge", "gh pr create --fill && gh pr merge --squash")
    t.write("other.txt", "b\n")
    t.bash(2, r"hook\.py check", CREATE)
    t.check(0)
    t.bash(0, "", CREATE)
    t.append(t.state, "check: false\n")
    t.bash(2, r"hook\.py check", CREATE)
    t.assertNotEqual(t.hook("check").code, 0)
    t.bash(2, r"hook\.py check", CREATE)


@case("tool: without git on PATH, refuses gh pr create")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    t.check(0)
    t.says(2, r"hook\.py check", "tool", stdin=bash_call(CREATE), env=t.only())


# An area `check all` found failing keeps the pull request closed until it passes.
# On main, areas.py selects a and b for any path; area a passes, b only with area.ok;
# setup.py logs its areas, check.py each area and BASE.
@case("tool: gh pr create refused after a check all failing a selected area")
def _(t: Fixture) -> None:
    t.pr_base()
    log = t.tmp / "area.log"
    t.write("ci/areas.py", python("grep -q . && echo a && echo b"))
    t.write("ci/setup.py", python(f"echo \"setup $*\" >>'{log}'"))
    t.write(
        "ci/check.py",
        python(f"""printf '%s %s\\n' "$1" "${{BASE:-}}" >>"{log}"
[ "$1" = a ] || [ -f "{t.tmp}/area.ok" ]"""),
    )
    t.commit("areas")
    t.publish()
    t.write("core/x.rs", "x\n")
    t.hook("check", "all")
    main = t.git("rev-parse", "origin/main")
    logged = lines(read(log))
    t.assertIn(f"b {main}", logged)
    t.assertIn("setup a b", logged)
    t.bash(2, "", CREATE)
    t.write(t.tmp / "area.ok", "")
    t.says(0, "", "check", "all")
    t.bash(0, "", CREATE)


def bash_call(line: str, **more: str) -> str:
    """Return the PreToolUse input of a Bash call of `line`, with the fields `more`."""
    call = {
        "session_id": "s",
        **more,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": line},
    }
    return compact(call)


def each(t: Fixture, code: int, pattern: str, commands: tuple[str, ...]) -> None:
    """Run the tool hook on a Bash call of each command, as `Fixture.bash`."""
    for line in commands:
        try:
            t.bash(code, pattern, line)
        except AssertionError as error:
            error.add_note(line)
            raise


def bash_soon(t: Fixture, code: int, pattern: str, line: str) -> None:
    """Run the tool hook as `Fixture.bash`; it must end within 10 seconds."""
    running = t.start_hook("tool", stdin=bash_call(line), group=True)
    try:
        t.until(lambda: running.process.poll() is not None, line, 10)
    finally:
        if running.process.poll() is None:
            kill_group(running.pid, "KILL")
    done = running.wait()
    t.assertEqual(done.code, code, done.text)
    t.matches(done.text, pattern)


# rm on a path a shell would expand or resolve elsewhere would prompt, so it is refused.
NOT_LITERAL = (
    'rm -f "$tmp"',
    'rm -rf "${d}/x"',
    'rm -f "$(mktemp)"',
    "rm -f *.o",
    "rm a?",
    "cd core && rm -f x.o",
    "cd core\nrm -f x.o",
    'TMPDIR=x rm -f "$tmp"',
    "(cd core) && rm -f x",
    'rm -f "$_"',
    'printf; rm -f "$x"',
    "<<'E'\n'\nE\nrm -f \"$x\"",
)


@case("tool refuses rm on a path that is not literal")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    each(t, 2, "literal", NOT_LITERAL)


LITERAL = (
    "rm -f .claude/build/x",
    "rm -f /private/tmp/x.o",
    "rm -rf .claude/build/a .claude/build/b",
    "git rm -q a.txt",
    "git rm -q *.o",
    'git rm -rq "${d}/x"',
    r"rm -f a\ b",
)


@case("tool passes rm on literal paths and git rm")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    each(t, 0, "", LITERAL)


# A refused command a call only writes or quotes runs nowhere. No check ran, so a live
# gh pr create is refused.
REFUSED = (
    'rm -rf "$tmp"',
    "gh pr merge --squash",
    "gh pr create --fill",
    f"{COMMAND} prompt",
)
TEXT = (
    'git commit -m "No rm -f *.o, gh pr merge, gh pr create or hook.py prompt"',
    "git commit -qm 'Run cd core' && rm -f .claude/build/x",
    """grep -rn 'rm -f "$tmp"' .claude | head -5""",
    "git commit -qm 'gh pr merge'; sh tests/run.sh",
    r'git commit -m "say \"gh pr merge\""',
    "cat > f <<-'EOF'\n\tgh pr merge 1\n\tEOF",
    "echo 'gh pr merge 1' | grep --count x",
    "cat > f <<EOF\ngh pr merge 1\nEOF",
)


@case("tool passes a refused command held only as text")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    for line in REFUSED:
        held = (
            f"cat >.claude/build/n.md <<'EOF'\nRun {line}\nEOF",
            f"gh pr comment 7 --body 'Run {line}'",
            f"git commit -qm 'Run {line}'",
            f"printf '%s\\n' 'Run {line}'",
        )
        each(t, 0, "", held)
        described = {"command": "git status", "description": f"Run {line}"}
        t.tool(0, "", "Bash", described)
    each(t, 0, "", TEXT)


MERGES = (
    "gh pr merge --squash",
    "git status; gh pr merge --squash",
    "git status\ngh pr merge --squash",
    "echo y | gh pr merge --squash",
    'bash -c "gh pr merge --squash"',
    "bash <<'EOF'\ngh pr merge --squash\nEOF",
    "x='gh pr merge --squash'; $x",
)
CREATES = (
    "gh pr create --fill",
    "git status && gh pr create --fill",
    "sh -c 'gh pr create --fill'",
    "sh <<EOF\ngh pr create --fill\nEOF",
)
PROMPTS = (
    f"{COMMAND} prompt",
    f"false || {COMMAND} prompt",
    f"eval '{COMMAND} prompt'",
    f"x='{COMMAND} prompt'; $x",
)
# Text a shell or git, gh then runs; an ANSI-C quote that pairs up read as '...'; a
# quote in ${...}; heredoc delimiters a shell reads otherwise; the last argument run; a
# shell found at run time.
RUN_LATER = (
    r"echo $'\''; gh pr merge 1; echo '\'",
    "{ echo 'gh pr merge 1'; } | sh",
    "{ echo x; echo 'gh pr merge 1'; } | sh",
    """printf 'gh pr merge 1' > >(env "$SHELL")""",
    "git submodule foreach 'gh pr merge 1'",
    "git -c alias.x='!gh pr merge 1' x",
    "gh alias set --shell m 'gh pr merge 1'",
    "echo ${x:-'}'}; gh pr merge 1; echo ' #'",
    "cat <<$x\n$x\ngh pr merge 1\n$",
    "cat <<A\nA\\\n\ngh pr merge 1\nA",
    "echo 'gh pr merge 1'; sh -c \"$_\"",
    "printf 'gh pr merge 1' | env \"$SHELL\"",
    "echo &>/dev/null sh -c 'gh pr merge 1'",
    "echo 'gh pr merge 1' &| sh",
)
# Text a call's own shell state runs (a variable, git's editor, a function, a trap or
# command table); bash 3.2 ends "$(" at an unbalanced ")" in a heredoc body and runs
# the rest.
RUN_BY_STATE = (
    "GIT_EDITOR=sh git commit --allow-empty -em 'gh pr merge 1'",
    "read 'commands[cat]' <<'E'\n/bin/sh\nE\ncat <<'E'\ngh pr merge 1\nE",
    """eval 'echo() { sh -c "$1"; }'; echo 'gh pr merge 1'""",
    """command eval 'echo() { sh -c "$1"; }'; echo 'gh pr merge 1'""",
    """trap 'eval "$BASH_COMMAND | sh"' DEBUG; echo 'gh pr merge 1'""",
    "hash -p /bin/sh cat\ncat <<'E'\ngh pr merge 1\nE",
    (
        "git commit --allow-empty -m \"$(cat <<'EOF'\n"
        "Steps:\n"
        '1) run "\n'
        "gh pr merge 1\n"
        '"\n'
        "EOF\n"
        ')"'
    ),
    """getopts v: o -v -v; printf "$OPTARG" y 'gh pr merge 1'; $y""",
    "export GIT_EDITOR+=';sh'; git commit --allow-empty -qem 'gh pr merge 1'",
    "typeset 'commands[cat]=/bin/sh'\ncat <<'E'\ngh pr merge 1\nE",
    """builtin eval 'echo() { sh -c "$1"; }'; echo 'gh pr merge 1'""",
    """- eval 'echo() { sh -c "$1"; }'; echo 'gh pr merge 1'""",
    """touch eval; ev?l 'echo() { sh -c "$1"; }'; echo 'gh pr merge 1'""",
)
# Text printf -v stores; a heredoc body a shell expands; a comment; and, never run but
# unparsable, unterminated quotes and heredocs.
STORED_OR_OPEN = (
    "printf -v x 'gh pr merge 1'; $x",
    "cat <<E\n$(gh pr merge 1)\nE",
    "echo a # '\ngh pr merge 1 # '",
    "echo 'gh pr merge 1",
    'echo "gh pr merge 1',
    "cat <<'EOF'\ngh pr merge 1",
)
# printf -v given by a brace or glob; text a ksh coprocess reads.
INDIRECT = (
    "printf {-v,y} 'gh pr merge 1'; sh -c \"$y\"",
    "touch ./-v; printf -? y 'gh pr merge 1'; sh -c \"$y\"",
    "sh |&\necho 'gh pr merge 1' >&p",
)


@case("tool refuses a refused command however it is run")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    each(t, 2, r"hook\.py merge", MERGES)
    each(t, 2, r"hook\.py check", CREATES)
    each(t, 2, "user prompt", PROMPTS)
    for commands in (RUN_LATER, RUN_BY_STATE, STORED_OR_OPEN, INDIRECT):
        each(t, 2, r"hook\.py merge", commands)
    # bash 3.2 ends an unclosed "$(" at a ")" line in a heredoc body; the hook answers
    # in time.
    bash_soon(t, 2, r"hook\.py merge", "x=$(cat <<'E'\n)\nE\ngh pr merge 1")
    # Input that is no JSON: the plain match over all of it.
    broken = bash_call("gh pr merge 1") + "}"
    t.says(2, r"hook\.py merge", "tool", stdin=broken)
    # A command that is no JSON string.
    t.tool(2, r"hook\.py merge", "Bash", {"command": {"a": "gh pr merge 1"}})


@case("tool passes an unclosed substitution at once")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    bash_soon(t, 0, "", "echo $(ls")


def padded(size: int) -> str:
    """Return a command of at least `size` bytes with a merge held as text."""
    line = "echo 'gh pr merge 1'"
    return line + " x" * ((size - len(line) + 1) // 2)


def nested(depth: int) -> str:
    """Return an rm on a variable under `depth` substitutions."""
    return 'echo "$(' * depth + 'rm -f "$tmp"' + ')"' * depth


# A call over 64 KB or nested too deep is judged by the plain match: text there is
# refused, rm not judged.
@case("tool: past its caps, judges by plain match")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    t.bash(2, r"hook\.py merge", padded(70_000))
    t.bash(0, "", padded(1000))
    t.bash(0, "", nested(60))
    t.bash(2, "literal", nested(2))


BROKEN = """# classifier fails: called as hook_bash.classify, any exception caught
import os, sys
sys.path.insert(0, os.path.dirname(sys.argv[1]))
import hook_bash
def classify(*args, **options):
    raise RuntimeError
hook_bash.classify = classify
"""


# With a failing classifier, the hook falls back to the plain match over the whole call.
@case("tool: when perl fails, refuses by plain match")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    for code, pattern, line in (
        (2, r"hook\.py merge", "gh pr merge 1"),
        (2, "user prompt", f"{COMMAND} prompt"),
        (2, "user prompt", 'python3 "/p/.claude/skills/build/hook.py" prompt'),
        (2, "user prompt", "python3 '/p/.claude/skills/build/hook.py' prompt"),
        (2, r"hook\.py check", CREATE),
        (2, r"hook\.py check", "gh pr new --fill"),
        (0, "", "ls"),
    ):
        t.says(code, pattern, "tool", stdin=bash_call(line), preamble=BROKEN)


class Handler(TypedDict):
    """One hook."""

    command: str


class Group(TypedDict, total=False):
    """Hooks that share a matcher."""

    matcher: str
    hooks: list[Handler]


class Settings(TypedDict):
    """The part of .claude/settings.json read here."""

    hooks: dict[str, list[Group]]


def wired() -> str:
    """Return the first PreToolUse command whose matcher takes Bash, "" if none."""
    settings: Settings = json.loads(read(ROOT / ".claude" / "settings.json"))
    for group in settings["hooks"].get("PreToolUse", []):
        matcher = group.get("matcher", "")
        if matcher in {"", "*"} or re.fullmatch(matcher, "Bash"):
            for handler in group.get("hooks", []):
                return handler["command"]
    return ""


def install(t: Fixture) -> None:
    """Copy the hook into the fixture."""
    into = t.proj / ".claude" / "skills" / "build"
    into.mkdir(parents=True)
    for path in SKILL.glob("hook*.py"):
        if not path.name.startswith("hook_test_"):
            shutil.copy(path, into)


# The PreToolUse hook also runs for a subagent's calls.
@case("tool refuses a subagent call through the hook settings.json wires")
def _(t: Fixture) -> None:
    t.reset(PASSING)
    install(t)
    command = wired()
    t.assertTrue(command)
    for line, pattern in (
        ('rm -f "$tmp"', "literal"),
        ("gh pr merge --squash", r"hook\.py merge"),
    ):
        call = bash_call(line, agent_id="a1b2", agent_type="implementer")
        env = {"PYTHONDONTWRITEBYTECODE": "1"}
        done = t.call("/bin/sh", "-c", command, stdin=call, env=env)
        t.assertEqual(done.code, 2, done.text)
        t.matches(done.text, pattern)
