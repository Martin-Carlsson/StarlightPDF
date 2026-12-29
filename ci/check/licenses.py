# Runs on: linux
"""Checks every file's copyright and license."""

import lib

lib.run("python3 ci/licenses.py")
