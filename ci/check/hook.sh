#!/bin/sh
# os: linux macos
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
py=$(python_311)
"${py}" -W error -X dev -bb ci/unit.py -s .claude/skills/build -p test_hook.py
