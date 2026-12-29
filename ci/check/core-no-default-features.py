# Runs on: linux macos windows
"""Lints and tests the core without its default features.

Apart from the core area to keep each within CI's time.
"""

import lib

lib.run("cargo clippy --all-targets --locked --no-default-features -p starlightpdf")
lib.run(
    "cargo clippy --all-targets --locked --no-default-features -p starlightpdf "
    "--features work-count"
)
lib.run("cargo test --locked --no-default-features -p starlightpdf")
