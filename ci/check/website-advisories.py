# Runs on: linux
"""Prints the report of pnpm audit and exits with its status.

ci/setup.py runs it, as it has no offline mode; pnpm audits the lockfile of every
platform.
"""

import sys
from pathlib import Path

lock = Path("website/pnpm-lock.yaml")
if not lock.is_file() or not lock.stat().st_size:
    sys.exit("website/pnpm-lock.yaml is missing or empty")
report = Path("target/website-advisories.txt")
sys.stdout.write(report.read_text(encoding="utf-8"))
sys.exit(int(report.with_suffix(".status").read_text(encoding="utf-8")))
