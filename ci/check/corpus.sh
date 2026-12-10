#!/bin/sh
# The corpus files that tests/corpus-generators claims equal what it writes, and it type checks.
set -eu
cd "$(dirname "$0")/../.."
PY=
for candidate in python3 python; do
  if "${candidate}" -c 'import sys; sys.exit(sys.version_info < (3, 11))' >/dev/null 2>&1; then
    PY=${candidate}
    break
  fi
done
if [ -z "${PY}" ]; then
  echo 'Python 3.11 or newer not found' >&2
  exit 1
fi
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
"${PY}" -m venv "${tmp}/venv"
"${tmp}/venv/bin/python" -m pip install -q --no-index -f target/python --require-hashes --only-binary :all: \
  -r bindings/python/requirements-dev.txt
sh ci/mypy.sh "${tmp}/venv/bin/python" --cache-dir "${tmp}/mypy" tests/corpus-generators
exit "${bad}"
