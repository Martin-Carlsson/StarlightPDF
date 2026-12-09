#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-fuzz >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-fuzz" ] || {
  echo 'cargo-fuzz is missing: run sh ci/setup.sh' >&2
  exit 1
}
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
# Seeded from the optimize corpus only: save over the whole corpus outlasts a CI job.
mkdir "${tmp}/seeds"
cp -R tests/corpus/optimize "${tmp}/seeds"
sh ci/fuzz.sh "${tmp}/seeds" save 2600
