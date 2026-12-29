# Runs on: linux
"""Runs area fuzz of ci/fuzz-areas.txt, then lints the crate of every fuzz area."""

import lib

lib.need("cargo-fuzz", "fuzz")
# Fuzzing first, so a planted fault is a finding.
lib.run("python3 ci/fuzz.py fuzz")
lib.run("python3 ci/lints.py")
lib.run("cargo fmt --check -p starlightpdf-fuzz")
lib.run("cargo clippy --all-targets --locked -p starlightpdf-fuzz")
lib.run(
    "cargo doc --no-deps --locked --document-private-items -p starlightpdf-fuzz",
    env={"RUSTDOCFLAGS": "-D warnings"},
)
