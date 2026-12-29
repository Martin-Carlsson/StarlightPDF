# Runs on: linux macos windows
"""Lints, documents and tests the JavaScript binding."""

from pathlib import Path

import lib

# Areas of their own run these.
APART = {
    "conformance-main-thread.test.mts",
    "conformance-node.test.mts",
    "conformance-worker.test.mts",
    "join.test.mts",
    "split.test.mts",
}
DENY = {"RUSTDOCFLAGS": "-D warnings"}

lib.run("python3 ci/lints.py")
# Prettier: the standard formatter; large to write here.
lib.run("npx --offline -y prettier@3.10.3 --check bindings/javascript")
lib.run("cargo fmt --check -p starlightpdf-javascript")
lib.run(
    "cargo clippy --all-targets --locked "
    "--target wasm32-unknown-unknown -p starlightpdf-javascript"
)
lib.run(
    "cargo clippy --all-targets --locked --no-default-features "
    "--target wasm32-unknown-unknown -p starlightpdf-javascript"
)
# The public view flags links to private items; the private one checks their docs.
lib.run(
    "cargo doc --no-deps --locked "
    "--target wasm32-unknown-unknown -p starlightpdf-javascript",
    env=DENY,
)
lib.run(
    "cargo doc --no-deps --locked --document-private-items "
    "--target wasm32-unknown-unknown -p starlightpdf-javascript",
    env=DENY,
)
lib.run("python3 ci/javascript-package.py")
lib.run("npx --offline -y -p typescript@7.1.2 tsc -p bindings/javascript/tests")
tests = sorted(Path("bindings/javascript/tests").glob("*.test.mts"))
lib.run(
    "node --test --test-reporter=./bindings/javascript/tests/reporter.mts "
    "--test-reporter-destination=stdout --test-reporter=spec "
    "--test-reporter-destination=stderr",
    *(test.as_posix() for test in tests if test.name not in APART),
)
