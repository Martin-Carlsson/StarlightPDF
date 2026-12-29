# Runs on: linux macos windows
"""Runs the memory tests memory-pages skips: joining and splitting."""

import lib

lib.run("python3 ci/memory-tests.py --test pages_and_streams -- join split")
