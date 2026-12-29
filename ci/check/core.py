# Runs on: linux macos windows
"""Lints and tests the core."""

import subprocess
import sys

import lib

DOC = "cargo doc --no-deps --locked"
WARNINGS = {"RUSTDOCFLAGS": "-D warnings"}

lib.run("python3 ci/lints.py")
lib.run("cargo fmt --check -p starlightpdf")
lib.run("cargo clippy --all-targets --locked -p starlightpdf")
lib.run("cargo clippy --all-targets --locked -p starlightpdf --features work-count")
lib.run("cargo test --locked -p starlightpdf")
lib.run("python3 ci/save-digests.py native", stdout=subprocess.DEVNULL)
# Fails if the default build lost rendering, which the suite would accept.
tests = lib.output("cargo test --locked -p starlightpdf --test render -- --list")
if "render_writes_baseline_jpeg: test" not in tests.splitlines():
    sys.exit("the default build does not render")
# The public view flags links to private items; the private one checks their docs.
lib.run(f"{DOC} -p starlightpdf", env=WARNINGS)
lib.run(f"{DOC} --document-private-items -p starlightpdf", env=WARNINGS)
