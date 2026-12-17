#!/bin/sh
# os: linux macos
# The corpus files that tests/corpus-generators claims equal what it writes, and it type checks.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
PY=$(python_311)
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
mkdir "${tmp}/out"
"${PY}" -W error -X dev -bb tests/corpus-generators/generate.py "${tmp}/out"
bad=0
(cd "${tmp}/out" && find . -type f) | LC_ALL=C sort >"${tmp}/files"
while IFS= read -r f; do
  f=${f#./}
  if ! cmp -s "${tmp}/out/${f}" "tests/corpus/${f}"; then
    echo "tests/corpus/${f} differs from or is missing for its generator's output" >&2
    bad=1
  fi
done <"${tmp}/files"
for f in tests/corpus/optimize/gray-mesh-* tests/corpus/optimize/gray-fn-*; do
  if [ ! -f "${tmp}/out/optimize/${f##*/}" ]; then
    echo "${f}: no generator writes it" >&2
    bad=1
  fi
done
sh ci/mypy.sh - tests/corpus-generators
exit "${bad}"
