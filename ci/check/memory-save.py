# Runs on: linux macos windows
"""Runs the memory tests of changing and saving documents."""

import lib

tests = "--test budget --test compress --test insert --test redact --test save"
lib.run(f"python3 ci/memory-tests.py {tests} --test split")
