#!/bin/sh
# os: linux macos windows
# The conformance suite on Node.js.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh
# This run lists its saves' digests, standing for one of the two processes save-digests.sh compares.
mkdir -p target/digests
rm -f target/digests/node
STARLIGHTPDF_DIGESTS=target/digests/node node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr bindings/javascript/tests/conformance-node.test.mts
sh ci/save-digests.sh wasm target/digests/node >/dev/null
