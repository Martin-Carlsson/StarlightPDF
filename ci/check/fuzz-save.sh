#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-fuzz >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-fuzz" ] || {
  echo 'cargo-fuzz is missing: run sh ci/setup.sh' >&2
  exit 1
}
# Shard $1 (1, the default, to 3) of save's 5350 runs, as one job outlasts CI's time; seeded from every third file of all
# but the render corpus, whose PDFs only renders parse.
shard=${1:-1}
runs=1783
if [ "${shard}" = 1 ]; then runs=1784; fi
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
find tests/corpus -type f -path 'tests/corpus/*/*' ! -path 'tests/corpus/render/*' | LC_ALL=C sort | awk -v k="${shard}" 'NR % 3 == k % 3' >"${tmp}/files"
while IFS= read -r file; do
  seed=${tmp}/seeds/${file#tests/corpus/}
  mkdir -p "${seed%/*}"
  cp "${file}" "${seed}"
done <"${tmp}/files"
sh ci/fuzz.sh "${tmp}/seeds" save "${runs}"
