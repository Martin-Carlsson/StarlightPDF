#!/bin/sh
# os: linux macos windows
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/memory-tests.sh --test pages_and_streams
