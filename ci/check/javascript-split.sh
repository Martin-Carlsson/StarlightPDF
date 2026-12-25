#!/bin/sh
# os: linux macos windows
# The browser split memory test, apart from the other tests so each job keeps within its time; javascript builds the entry it leaves out.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/javascript-package.sh --main
node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr bindings/javascript/tests/split.test.mts
