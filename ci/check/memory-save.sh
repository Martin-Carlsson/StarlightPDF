#!/bin/sh
# os: linux macos windows
# Changing and saving documents.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/memory-tests.sh --test budget --test compress --test insert --test redact --test save --test split
