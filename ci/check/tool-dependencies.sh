#!/bin/sh
# os: linux
# The dependency tree of each crate ci/setup.sh installs, locked in ci/tools/NAME/Cargo.lock, against deny.toml's
# licenses and advisories. A release archive's is its crate's own lockfile.
set -eu
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need cargo-deny tool-dependencies
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
tool_crates >"${tmp}/crates"
cut -d' ' -f2 "${tmp}/crates" | LC_ALL=C sort >"${tmp}/want"
(cd ci/tools && find . -name Cargo.lock) | sed 's|^\./||; s|/Cargo\.lock$||' | LC_ALL=C sort >"${tmp}/have"
if ! cmp -s "${tmp}/want" "${tmp}/have"; then
  echo 'ci/tools: lockfiles differ from the crates ci/setup.sh installs:' >&2
  LC_ALL=C comm -3 "${tmp}/want" "${tmp}/have" >&2
  exit 1
fi
bad=0
while read -r how name version; do
  lock=ci/tools/${name}/Cargo.lock
  dir=target/tools/${name}-${version}
  if ! [ -f "${dir}.crate" ]; then
    echo "${name} ${version} is missing: run sh ci/setup.sh tool-dependencies" >&2
    exit 1
  fi
  if [ "${how}" = fetch ] && ! tar -xzOf "${dir}.crate" "${name}-${version}/Cargo.lock" | cmp -s - "${lock}"; then
    echo "${lock}: differs from the lockfile ${name} ${version} ships, which built its release archive" >&2
    bad=1
  fi
  cp "${lock}" "${dir}/Cargo.lock"
  cargo deny --frozen --manifest-path "${dir}/Cargo.toml" --config deny.toml --exclude-dev check -D warnings \
    licenses advisories </dev/null || bad=1
done <"${tmp}/crates"
exit "${bad}"
