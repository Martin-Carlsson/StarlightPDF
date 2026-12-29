# Runs on: macos
# nightly
"""Runs the conformance suite on a Safari page's main thread."""

import lib

lib.run("python3 ci/javascript-package.py")
lib.run(
    "node --test --test-reporter=./bindings/javascript/tests/reporter.mts "
    "--test-reporter-destination=stdout --test-reporter=spec "
    "--test-reporter-destination=stderr "
    "bindings/javascript/tests/conformance-main-thread.test.mts",
    env={"STARLIGHTPDF_BROWSER": "safari"},
)
