# Runs on: linux macos
"""Tests the build hook."""

import lib

lib.run(
    "python3 -W error -X dev -bb ci/unit.py -s .claude/skills/build -p test_hook.py"
)
