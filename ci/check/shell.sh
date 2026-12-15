#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
files=$(git ls-files -co --exclude-standard '*.sh')
set --
for f in ${files}; do set -- "$@" "${f}"; done
if grep -En '#[[:space:]]*shellcheck[[:space:]][^#]*disable=[^#]*(#[^[:alnum:]]*)?$' "$@"; then
  echo 'give each shellcheck disable a reason after it' >&2
  exit 1
fi
sh ci/shellcheck.sh "${tmp}"
"${tmp}/shellcheck" "$@"
