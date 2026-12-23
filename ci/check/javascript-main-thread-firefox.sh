#!/bin/sh
# os: linux
# nightly
# The conformance suite on a Firefox page's main thread.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh
STARLIGHTPDF_BROWSER=firefox node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr bindings/javascript/tests/conformance-main-thread.test.mts
