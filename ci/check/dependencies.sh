#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# With the crates ci/setup.sh caches.
CARGO_NET_OFFLINE=true sh ci/dependencies.sh
