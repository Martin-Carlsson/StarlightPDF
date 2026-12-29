# Runs on: linux macos windows
"""Runs the conformance suite on Node.js."""

from pathlib import Path

import lib

lib.run("python3 ci/javascript-package.py")
# This run lists its saves' digests, standing for one of the two processes
# save-digests.py compares.
digests = Path("target/digests/node")
digests.parent.mkdir(parents=True, exist_ok=True)
digests.unlink(missing_ok=True)
lib.run(
    "node --test --test-reporter=./bindings/javascript/tests/reporter.mts "
    "--test-reporter-destination=stdout --test-reporter=spec "
    "--test-reporter-destination=stderr "
    "bindings/javascript/tests/conformance-node.test.mts",
    env={"STARLIGHTPDF_DIGESTS": digests.as_posix()},
)
lib.output("python3 ci/save-digests.py wasm", digests.as_posix())
