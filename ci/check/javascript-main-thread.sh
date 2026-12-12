#!/bin/sh
# os: linux macos windows
# The conformance suite on a browser page's main thread.
set -eu
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh
node --test --test-reporter=tap bindings/javascript/tests/conformance-main-thread.test.mts
