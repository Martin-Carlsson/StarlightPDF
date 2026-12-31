# Runs on: linux macos windows
"""Lints the crates memory and benchmark; runs the tests no other memory area runs."""

from pathlib import Path

import lib

DOC = "cargo doc --no-deps --locked"
WARNINGS = {"RUSTDOCFLAGS": "-D warnings"}
# What memory-pages, memory-save and memory-split run.
OTHERS = {
    "budget",
    "compress",
    "insert",
    "pages_and_streams",
    "redact",
    "save",
    "split",
}

lib.run("python3 ci/lints.py")
lib.run("cargo fmt --check -p starlightpdf-memory")
lib.run("cargo clippy --all-targets --locked -p starlightpdf-memory")
lib.run("cargo fmt --check -p benchmark")
lib.run("cargo clippy --all-targets --locked -p benchmark")
names = [path.stem for path in sorted(Path("tests/memory/tests").glob("*.rs"))]
tests = [arg for name in names if name not in OTHERS for arg in ("--test", name)]
lib.run("python3 ci/memory-tests.py", *tests)
# As ci/memory-tests.py builds, or the core compiles twice.
LTO = "--config profile.test.lto=false"
lib.run(f"cargo test --locked -p starlightpdf-memory {LTO} --doc")
# The public view flags links to private items; the private one checks their docs.
for package in ("starlightpdf-memory", "benchmark"):
    lib.run(f"{DOC} -p {package}", env=WARNINGS)
    lib.run(f"{DOC} --document-private-items -p {package}", env=WARNINGS)
