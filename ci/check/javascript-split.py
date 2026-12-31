# Runs on: linux macos windows
"""Runs the browser split memory test.

Apart from the other tests so each job keeps within its time.
"""

import lib

lib.run("python3 ci/javascript-package.py")
lib.run(
    "node --test --test-reporter=./bindings/javascript/tests/reporter.mts "
    "--test-reporter-destination=stdout --test-reporter=spec "
    "--test-reporter-destination=stderr "
    "bindings/javascript/tests/split.test.mts"
)
