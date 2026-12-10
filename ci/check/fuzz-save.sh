#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-fuzz >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-fuzz" ] || {
  echo 'cargo-fuzz is missing: run sh ci/setup.sh' >&2
  exit 1
}
# Shard $1 (1, the default, to 4) of save's 5350 runs, as one job outlasts CI's time; seeded from every fourth file by
# size, which spreads slow seeds, of all but the render corpus, whose PDFs only renders parse.
shard=${1:-1}
runs=1337
if [ "${shard}" -le 2 ]; then runs=1338; fi
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
find tests/corpus -type f -path 'tests/corpus/*/*' ! -path 'tests/corpus/render/*' -exec wc -c {} + |
  sed -n 's/^ *\([0-9]*\) \(tests\/corpus\/\)/\1 \2/p' | LC_ALL=C sort -k1,1n -k2 |
  awk -v k="${shard}" 'NR % 4 == k % 4 { sub(/^[0-9]+ /, ""); print }' >"${tmp}/files"
while IFS= read -r file; do
  seed=${tmp}/seeds/${file#tests/corpus/}
  mkdir -p "${seed%/*}"
  cp "${file}" "${seed}"
done <"${tmp}/files"
sh ci/fuzz.sh "${tmp}/seeds" save "${runs}"
