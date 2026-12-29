# Runs on: linux
"""Checks the crates' licenses, duplicates and sources against deny.toml."""

import lib

lib.need("cargo-deny", "dependency-licenses")
lib.run("cargo deny --frozen check -D warnings licenses bans sources")
