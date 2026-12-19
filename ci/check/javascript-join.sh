#!/bin/sh
# os: linux macos windows
# The browser join memory test, apart from javascript's browser split one so each job keeps within its time.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh
node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr bindings/javascript/tests/join.test.mts
