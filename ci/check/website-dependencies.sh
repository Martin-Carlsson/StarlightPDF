#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
py=$(python_311)
exec "${py}" -I ci/website-dependencies.py
