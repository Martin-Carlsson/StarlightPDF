# Runs on: linux macos windows
"""Runs the memory tests of pages and streams but those memory-split runs."""

import lib

tests = "--test pages_and_streams -- --skip join --skip split"
lib.run(f"python3 ci/memory-tests.py {tests}")
