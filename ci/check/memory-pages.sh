#!/bin/sh
# os: linux macos windows
# Skips the tests memory-split runs.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/memory-tests.sh --test pages_and_streams -- --skip join --skip split
