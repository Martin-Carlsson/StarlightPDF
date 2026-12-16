#!/bin/sh
# os: linux macos windows
# The browser join memory test, apart from javascript's browser split one so each job keeps within its time.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh
node --test --test-reporter=tap bindings/javascript/tests/join.test.mts
