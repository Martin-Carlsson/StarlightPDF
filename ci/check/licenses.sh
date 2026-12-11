#!/bin/sh
# os: linux
set -eu
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
PY=$(python_311)
export PY
sh ci/licenses.sh
