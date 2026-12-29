# Runs on: linux
"""Checks the website's npm packages."""

import lib

lib.run("python3 -I ci/website-dependencies.py")
