#!/bin/sh
# os: macos
# nightly
# The conformance suite on a Safari page's main thread.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh
STARLIGHTPDF_BROWSER=safari node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr bindings/javascript/tests/conformance-main-thread.test.mts
