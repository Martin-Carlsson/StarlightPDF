#!/bin/sh
# Writes ci/setup.sh's shellcheck, run with every check on, to $1/shellcheck. The standard shell linter (GPL-3.0); checks only run it, never shipped.
set -eu -o pipefail
bin=$(cd "$(dirname "$0")/.." && pwd)/target/bin/shellcheck
[ -x "${bin}" ] || {
  echo 'shellcheck is missing: run sh ci/setup.sh shell' >&2
  exit 1
}
# Every check on, and no rc file to turn one off.
printf '#!/bin/sh\nSHELLCHECK_OPTS="--norc --enable=all --severity=style" exec "%s" "$@"\n' "${bin}" >"${1}/shellcheck"
chmod +x "${1}/shellcheck"
