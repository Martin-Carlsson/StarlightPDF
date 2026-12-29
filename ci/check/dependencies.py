# Runs on: linux
"""Checks what documents the crates and Python packages."""

import lib

# With the crates and PyPI licenses ci/setup.py fetches.
lib.run("python3 ci/dependencies.py", env={"CARGO_NET_OFFLINE": "true"})
lib.run("python3 -I ci/python-dependencies.py")
