#!/bin/sh
# os: linux macos windows
# The tests memory-pages skips: joining and splitting.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/memory-tests.sh --test pages_and_streams -- join split
