#!/bin/sh
# os: linux macos
# The corpus files that tests/corpus-generators claims equal what it writes, it type checks, and every
# other corpus file is listed in hand-made.txt, which lists nothing generated or missing.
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
list=tests/corpus-generators/hand-made.txt
sed 's|^\./||' "${tmp}/files" >"${tmp}/generated"
LC_ALL=C sort "${list}" >"${tmp}/listed"
{
  echo .gitattributes
  cat "${tmp}/generated" "${tmp}/listed"
} | LC_ALL=C sort >"${tmp}/known"
git ls-files -co --exclude-standard tests/corpus | sed 's|^tests/corpus/||' | LC_ALL=C sort >"${tmp}/corpus"
LC_ALL=C comm -23 "${tmp}/corpus" "${tmp}/known" >"${tmp}/unlisted"
while IFS= read -r f; do
  echo "tests/corpus/${f}: no generator writes it and ${list} does not list it" >&2
  bad=1
done <"${tmp}/unlisted"
LC_ALL=C comm -12 "${tmp}/generated" "${tmp}/listed" >"${tmp}/both"
while IFS= read -r f; do
  echo "tests/corpus/${f}: a generator writes it, so ${list} must not list it" >&2
  bad=1
done <"${tmp}/both"
while IFS= read -r f; do
  if [ ! -f "tests/corpus/${f}" ]; then
    echo "tests/corpus/${f}: ${list} lists it, but it does not exist" >&2
    bad=1
  fi
done <"${tmp}/listed"
for f in tests/corpus/optimize/gray-mesh-* tests/corpus/optimize/gray-fn-*; do
  if [ ! -f "${tmp}/out/optimize/${f##*/}" ]; then
    echo "${f}: no generator writes it" >&2
    bad=1
  fi
done
sh ci/mypy.sh - tests/corpus-generators
exit "${bad}"
