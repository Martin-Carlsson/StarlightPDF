"""Prints true if main still has this commit's website.

Else prints false, as a newer push's run deploys main's.
"""

import os
import subprocess
import sys
from pathlib import Path

import lib

ATTEMPTS = 4


def fetch() -> bool:
    """Fetch main within the time limit; return whether it worked."""
    for lock in Path(".git").glob("*.lock"):
        lock.unlink()
    url, limit = os.environ["URL"], int(os.environ["FETCH_LIMIT"])
    git = subprocess.Popen(  # noqa: S603 arguments are the workflow's
        ["git", "fetch", "-q", "--depth=1", url, "refs/heads/main"]
    )
    try:
        return git.wait(limit) == 0
    except subprocess.TimeoutExpired:
        # Not killed, so that it ends its own processes.
        git.terminate()
        return git.wait() == 0


os.chdir(lib.ROOT)
if not any(fetch() for _ in range(ATTEMPTS)):
    sys.exit(1)
changed = lib.output(
    "git -c core.quotePath=false diff --no-renames --name-only HEAD FETCH_HEAD"
)
newer = "website" in lib.output("python3 ci/areas.py", stdin=changed).splitlines()
sys.stdout.write("false\n" if newer else "true\n")
