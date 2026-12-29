"""Commands the hook runs: git on the working tree, copies of it, and ci/setup.py."""

import os
import shutil
import subprocess
import sys
import tempfile
from collections.abc import Mapping
from pathlib import Path

from hook_process import signals
from hook_state import COPIES, DIR, append, lines, out, remove, say, stop


def run(
    args: tuple[str, ...],
    stderr: int | None,
    env: Mapping[str, str] | None = None,
    where: str | None = None,
    data: str | None = None,
) -> tuple[int, str, str]:
    """ARGS' status, output and, if STDERR is a pipe, stderr, once they end.

    Like a command not found in a shell, one that can't start has the status 127 and
    says why on its stderr. Leaves if a signal came.
    """
    try:
        done = subprocess.run(  # noqa: S603 arguments are the hook's
            args,
            check=False,
            stdout=subprocess.PIPE,
            stderr=stderr,
            env={**os.environ, **(env or {})},
            cwd=where,
            input=None if data is None else os.fsencode(data),
        )
    except OSError as error:
        why = f"{args[0]}: {error.strerror}"
        if stderr is None:
            say(why)
        done = subprocess.CompletedProcess(args, 127, b"", os.fsencode(why))
    signals.leave()
    output, error_text = (
        os.fsdecode(text or b"").rstrip("\n") for text in (done.stdout, done.stderr)
    )
    return shown(done.returncode), output, error_text


def attempt(
    *args: str,
    env: Mapping[str, str] | None = None,
    quiet: bool = False,
    where: str | None = None,
    data: str | None = None,
) -> tuple[int, str]:
    """Return ARGS' status and output, without its last line breaks.

    QUIET drops stderr, WHERE is the directory, DATA stdin.
    """
    stderr = subprocess.DEVNULL if quiet else None
    status, text, _ = run(args, stderr, env, where, data)
    return status, text


def shown(status: int) -> int:
    """STATUS as a shell reports it."""
    return 128 - status if status < 0 else status


def output(
    *args: str,
    env: Mapping[str, str] | None = None,
    where: str | None = None,
    data: str | None = None,
) -> str:
    """ARGS' output; if it fails, the hook exits with its status."""
    status, text = attempt(*args, env=env, where=where, data=data)
    if status:
        sys.exit(status)
    return text


def passes(*args: str) -> bool:
    """Whether ARGS exits 0, its output dropped."""
    return attempt(*args, quiet=True)[0] == 0


def ask(*args: str) -> str:
    """ARGS' output; nothing if it fails, its stderr dropped."""
    status, text = attempt(*args, quiet=True)
    return "" if status else text


def staged(*args: str, quiet: bool = False) -> tuple[int, str]:
    """ARGS' status and output on an index holding every file git does not ignore."""
    index = temporary()
    env = {"GIT_INDEX_FILE": index}
    try:
        # copy2 keeps the index's mtime, by which git rehashes a file changed in the
        # same second (racy git).
        try:
            shutil.copy2(ask("git", "rev-parse", "--git-path", "index"), index)
        except OSError:
            remove(index)
        attempt("git", "add", "-A", env=env, quiet=True)
        return attempt(*args, env=env, quiet=quiet)
    finally:
        remove(index)


def temporary() -> str:
    """Create an empty temporary file."""
    handle, path = tempfile.mkstemp()
    os.close(handle)
    return path


def tree() -> str:
    """Hash the working tree: every file git does not ignore."""
    return staged("git", "write-tree", quiet=True)[1]


def fetched() -> bool:
    """Fetch origin's main; whether it succeeded."""
    return attempt("git", "fetch", "-q", "origin", "main", data="")[0] == 0


def extract(name: str, where: str) -> None:
    """Write the files of the tree NAME to the directory WHERE."""
    archive = temporary()
    try:
        output("git", "archive", "-o", archive, name)
        output("tar", "-xf", archive, "-C", where)
    finally:
        remove(archive)


def copy(where: str) -> None:
    """Fill the directory WHERE with the current files.

    It is a repository whose index is the working tree's, target/python and target/bin
    linked.
    """
    extract(tree(), where)
    output("git", "init", "-q", where)
    index = Path(output("git", "rev-parse", "--git-path", "index"))
    if index.is_file():
        shutil.copyfile(index, f"{where}/.git/index")
    for tool in ("python", "bin"):
        if Path("target", tool).exists():
            Path(where, "target").mkdir(exist_ok=True)
            Path(where, "target", tool).symlink_to(f"{os.environ['PWD']}/target/{tool}")


def drop_copies() -> None:
    """Remove every copy recorded, then the record."""
    for path in lines(COPIES):
        if path and Path(path).is_dir():
            shutil.rmtree(path)
    remove(COPIES)


def setup() -> None:
    """Run ci/setup.py, if any, for every area, its output to setup.log.

    On failure print the log's path and last 20 lines.
    """
    if not Path("ci/setup.py").is_file():
        return
    Path(DIR).mkdir(parents=True, exist_ok=True)
    log = f"{os.environ['PWD']}/{DIR}/setup.log"
    with Path(log).open("wb") as file:
        done = subprocess.run(
            ["python3", "ci/setup.py"],
            check=False,
            stdout=file,
            stderr=subprocess.STDOUT,
        )
    if done.returncode:
        say(f"build: ci/setup.py failed; the last 20 lines of {log}:")
        for line in lines(log)[-20:]:
            say(line)


def captured(*args: str) -> tuple[int, str, str]:
    """ARGS' status, output and stderr."""
    return run(args, subprocess.PIPE)


def make_copy(args: list[str]) -> None:
    """Print the path of a new copy of the working tree, recorded.

    With ARGS done and a path, remove that copy.
    """
    if args[:1] == ["done"]:
        path = args[1] if len(args) > 1 else ""
        if path in lines(COPIES) and Path(path).is_dir():
            shutil.rmtree(path)
            return
        stop(f"not a copy hook.py copy printed: {path}")
    path = tempfile.mkdtemp(prefix="tmp.")
    Path(DIR).mkdir(parents=True, exist_ok=True)
    append(COPIES, f"{path}\n")
    copy(path)
    out(f"{path}\n")
