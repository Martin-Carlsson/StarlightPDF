#!/bin/sh
# The conformance suite on Node.js.
set -eu
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh
node --test --test-reporter=tap bindings/javascript/tests/conformance-node.test.mts
