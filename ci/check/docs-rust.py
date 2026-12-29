# Runs on: linux
"""Checks the documentation's Rust code.

Its declarations, against the core, and its examples, formatted, linted as the
workspace's code is, built and run.
"""

from pathlib import Path

import lib

TARGET = {"CARGO_TARGET_DIR": "target"}

lib.run("python3 -I ci/docs.py generate rust target/docs/rust core/src")
fences = sorted(Path("target/docs/rust/fences").glob("*.rs"))
lib.run("rustfmt --edition 2024 --check", *fences)
lib.run(
    "cargo clippy --offline --manifest-path target/docs/rust/Cargo.toml", env=TARGET
)
lib.run("cargo build --offline --manifest-path target/docs/rust/Cargo.toml", env=TARGET)
# Examples read encrypted.pdf's password from the environment, as programs should.
lib.run(
    "python3 -I ci/docs.py run target/docs/rust",
    lib.ROOT / "target/debug/docs-examples",
    env={"PDF_PASSWORD": "user"},
)
