# Runs on: linux
"""Checks that every crate is audited, with no exemption."""

import re
import sys
from pathlib import Path

import lib

lib.need("cargo-vet", "audits")
config = Path("supply-chain/config.toml").read_text(encoding="utf-8")
if re.search(r"^\[\[?exemptions", config, re.MULTILINE):
    sys.exit("supply-chain/config.toml: exemptions are not allowed")
lib.run("cargo vet --locked --frozen")
