"""Fails for each plugin whose files differ from BASE while its version does not.

Usage: version.py BASE
"""

import contextlib
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

# The last of each line.
SOURCE = re.compile(r'.*"source": *"\./([^"\n]*)"')
VERSION = re.compile(r'.*"version": *"([^"\n]*)"')


def git(*args: str, index: str | None = None) -> str:
    """Return git's output for `args`, with the index file `index`."""
    env = None if index is None else os.environ | {"GIT_INDEX_FILE": index}
    return subprocess.run(  # noqa: S603 arguments are this script's
        ["git", *args], check=True, stdout=subprocess.PIPE, encoding="utf-8", env=env
    ).stdout.rstrip("\n")


def find(name: str) -> str | None:
    """Return the hash of the object `name`, or None."""
    try:
        return git("rev-parse", "-q", "--verify", name)
    except subprocess.CalledProcessError:
        return None


def current() -> str:
    """Return the tree of the files as they are, untracked ones included."""
    with tempfile.TemporaryDirectory() as tmp:
        index = str(pathlib.Path(tmp, "index"))
        # copy2 keeps the time: with a newer index, git takes a file changed in the
        # tick it was added as unchanged.
        with contextlib.suppress(OSError):
            shutil.copy2(git("rev-parse", "--git-path", "index"), index)
        git("add", "-A", index=index)
        return git("write-tree", index=index)


def values(pattern: re.Pattern[str], text: str) -> str:
    """Return group 1 of each match of `pattern` in `text`, a line each."""
    return "\n".join(found[1] for found in pattern.finditer(text))


def main(base: str) -> int:
    """Return 1 if a plugin needs a higher version, else 0."""
    if find(f"{base}^{{commit}}") is None:
        sys.exit(f"version.py: no {base}")
    os.chdir(git("rev-parse", "--show-toplevel"))
    tree = current()
    marketplace = pathlib.Path(".claude-plugin/marketplace.json")
    failed = 0
    # With no source, the one empty line is the whole repository: any change fails.
    for plugin in values(SOURCE, marketplace.read_text(encoding="utf-8")).split("\n"):
        old = find(f"{base}:{plugin}")
        if old is None or old == find(f"{tree}:{plugin}"):
            continue
        manifest = f"{plugin}/.claude-plugin/plugin.json"
        was = values(VERSION, git("show", f"{base}:{manifest}"))
        now = values(VERSION, pathlib.Path(manifest).read_text(encoding="utf-8"))
        if was == now:
            sys.stderr.write(
                f"version.py: {plugin} changed but its version is still {now}; "
                "raise it\n"
            )
            failed = 1
    return failed


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1]))
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
