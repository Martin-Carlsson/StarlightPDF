#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
py=$(python_311)
# With the crates and PyPI licenses ci/setup.sh fetches.
CARGO_NET_OFFLINE=true sh ci/dependencies.sh
"${py}" -I ci/python-dependencies.py
