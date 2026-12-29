# Runs on: linux
"""Checks the crates against the advisory database ci/setup.py fetches."""

import lib

lib.need("cargo-deny", "advisories")
lib.run("cargo deny --frozen check -D warnings advisories")
