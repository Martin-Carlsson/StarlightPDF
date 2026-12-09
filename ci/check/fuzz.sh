#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-fuzz >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-fuzz" ] || {
  echo 'cargo-fuzz is missing: run sh ci/setup.sh' >&2
  exit 1
}
sh ci/fuzz.sh tests/corpus cmap 2850 content 1850 dct 3350 function 2850 icc 2850 image-codec 2350 jbig2-symbols 2850
sh ci/lints.sh
