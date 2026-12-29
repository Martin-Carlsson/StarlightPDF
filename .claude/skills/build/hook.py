"""Hooks for the build skill.

Usage: hook.py stop|subagent|tool|prompt|check|reviewed|tree|ci|ready|next|
start N|merge|copy [done PATH]|unneeded CMD [PATH...]|results FILE...

stop: refuse until every check passes (an area may instead read also fails on main) on
  the current files, a clean review of them is recorded, a PR is recorded, its CI is
  green but for a code scanning alert, a comment is recorded and merge has run on the
  current head and, for the first three heads behind main, found it up to date. Gives
  way once after 30 refusals with no check run in between. Passes, uncounted, while its
  input lists a running or pending subagent, a subagent's running shell, or a running
  shell of hook.py check while a live process holds the check lock, and while paused.
72 hours without the user pause the build: the state reads status: paused.
subagent: refuse a subagent's stop while a running or pending shell it started runs;
  gives way once after 30 refusals of that subagent in a row.
tool: refuse tool calls while paused, Agent or SendMessage calls holding a
  Co-Authored-By: line, Bash commands running gh pr merge or hook.py prompt, gh pr
  create or new until every check passes on the current files as stop requires, or rm on
  a path not literal or after cd. gh and hook.py text passes only quoted or in a heredoc
  of cat, echo, grep, printf, tee, git commit or log, or gh pr or issue, with no $ or
  backtick expansion in its words, piped into readers at most, in plain shell syntax
  that substitutes no command and sets no shell state.
prompt: on a user prompt (UserPromptSubmit JSON on stdin; a task notification is not
  one), restart the clock and end a pause.
check [all]: refuse while another check runs; else fetch origin main, mark new files git
  does not ignore intent-to-add, run every check (with all, also each area ci/areas.sh
  selects), the mods type-check if mods changed and the changed files' lints as their
  areas run them (a .rs file's: its crate's cargo fmt and clippy lines); fail each file
  main also changed since the merge base; record the results. Only this mode runs the
  state file's commands, all at nice 10 at least. Without all, a check whose files after
  "# inputs: " (all if none) are unchanged since its last pass keeps it, unless another
  in its group reruns. With all, an area keeps its pass in an earlier check all, unrun
  and not set up, while ci/areas.sh selects it for no file changed since; so do lints
  that are its ci/check/AREA.sh or a line of it. A command still running after
  $CHECK_LIMIT seconds (default 600) is ended with its processes and fails, never also
  fails on main; a signal ending check ends them too. A copy a command makes is gone
  once check exits. With all, an area runs its ci/check/AREA.sh, if any, traced. One
  failing, not ended, runs on the merge base's files too and reads also fails on main if
  it fails there, not ended, every test it fails (named in cargo, TAP, unittest or
  FAIL NAME lines) failing there too or, none failing on either side, at the same
  script line; the line names them, a fail line its tests failing only here.
reviewed: record a clean review of the current files.
tree: print the current files' hash; git diff HASH shows what changed since.
ci: wait at most $CI_LIMIT seconds (default 510) for the PR's CI; print green (exit 0),
  failed or pending (exit 1); no checks at the limit count as green. Retries gh errors;
  pending names the last one. After failed, a line per failed job: name, conclusion and
  a command printing its log. Reruns once, then waits, a completed first attempt of
  ci.yml whose only jobs not passing were cancelled.
ready: print the lowest open build-ready issue of mine not building and blocked by no
  open issue; exit 1 if none.
next: as ready, one at a time across worktrees; label it building.
start N: exit 1 naming N's open blockers; else 3 if N is building and the state does not
  name it. Next, and start N unless the state names N, exit 1 naming tracked changes or
  N's local or origin branches N-*, or at origin/main's commit if the build skill
  differs from its; else switch to new branch N-<title slug>, at most 60 characters,
  there. Exiting 0, they print main's latest CI result on stderr unless it is success,
  and run ci/setup.sh, printing only a failure's log path and last 20 lines.
merge: label and squash-merge the PR if every condition holds; else name each failed one
  and exit 1. paths fails on the gate, a dependency file or a tool's config, leaving the
  rest of ci/, LICENSES/ and .toml files to the verdict; tests fails on a test line main
  has, changed or removed, whose file the body does not name or, an assertion line,
  whose text it does not quote; threads on an unresolved review thread; api and
  dependencies on a dependency, or an API line its labels disagree with; decisions only
  on no single Decisions line; up to date on a file main also changed since the merge
  base.
copy: print the path of a new directory outside the working tree holding its files git
  does not ignore, a .git listing the files git ls-files lists, and target/python and
  target/bin linked. copy done PATH removes a copy copy printed; exit 1 for any other
  path. The stop ending a build, next and start N with a state naming no build of N
  remove every copy copy printed.
unneeded CMD [PATH...]: in copies, one a CPU, print each code line the branch adds,
  untracked files included (in PATHs if given), outside tests, Markdown, JSON, .pyi,
  Cargo.lock, core/data/, supply-chain/, LICENSES/ and Python docstrings and not moved
  unchanged, that sh -c CMD and its file's lints (Rust: ci/check/'s cargo clippy lines
  for its package) pass without, and, for each other, each && or || operand or |
  alternative they pass without; exit 1 if any, if it left a line untried or if CMD
  fails on the unchanged files (run first, unlimited; not at all with no line to try). A
  run over $UNNEEDED_LIMIT seconds (default 300) is needed. Records its PID in
  unneeded.pid (TERM it to stop; it counts the lines left untried) and each verdict in
  unneeded; reruns skip what is recorded needed and, while CMD and the code (merge base
  and changes but Markdown and comment lines) are the same, reprint what is recorded
  unneeded without trying it.
results FILE...: print each FILE's results from core/examples/results.rs built on the
  merge base's code; where the working tree's code gives others, a diff of both and exit
  1. Exit 2 if a FILE is no file, over 2 if it can't compare. Binaries and outputs are
  cached in target/results.
"""

import os
import sys
from pathlib import Path

root = os.environ.get("CLAUDE_PROJECT_DIR")
if not root:
    import subprocess

    done = subprocess.run(
        ["git", "rev-parse", "--show-toplevel"],
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    root = os.fsdecode(done.stdout).rstrip("\n")
root = str(Path(root).absolute())
os.chdir(root)
# The root as named, links and all, for the hook and what it runs.
os.environ["PWD"] = root

mode, *args = sys.argv[1:]
if mode == "start":
    from hook_issue import start

    start(args[0])
elif mode == "ready":
    from hook_issue import ready

    ready()
elif mode == "next":
    from hook_issue import following

    following()
elif mode == "merge":
    from hook_merge import merge

    merge()
elif mode == "copy":
    from hook_run import make_copy

    make_copy(args)
elif mode == "reviewed":
    from hook_run import tree
    from hook_state import REVIEWED, write

    write(REVIEWED, f"{tree()}\n")
elif mode == "tree":
    from hook_run import tree
    from hook_state import out

    if files := tree():
        out(f"{files}\n")
elif mode == "ci":
    from hook_ci import ci

    ci()
elif mode == "unneeded":
    from hook_unneeded import unneeded

    unneeded(args)
elif mode == "check":
    from hook_check import check

    check(args[0] if args else "")
elif mode == "results":
    from hook_results import results

    results(args)
else:
    from hook_gate import gate

    given = gate(mode)
    if mode == "tool":
        from hook_tool import create, delete, tool

        runs = tool(given)
        if "create" in runs:
            from hook_run import tree

            create(tree())
        if "rm" in runs:
            delete()
    elif mode == "subagent":
        from hook_stop import subagent

        subagent(given)
    elif mode == "stop":
        from hook_stop import stop

        stop(given)
