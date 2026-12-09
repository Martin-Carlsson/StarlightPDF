#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-fuzz >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-fuzz" ] || {
  echo 'cargo-fuzz is missing: run sh ci/setup.sh' >&2
  exit 1
}
sh ci/fuzz.sh tests/corpus font-cff 2850 font-opentype 2850 font-subset 2850 font-truetype 2850 font-type1 2850 font-type3 2850
