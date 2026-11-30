#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-fuzz >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-fuzz" ] || {
  echo 'cargo-fuzz is missing: run sh ci/setup.sh' >&2
  exit 1
}
sh ci/fuzz.sh tests/corpus cmap 2500 content 1500 dct 3000 font-cff 2500 font-opentype 2500 font-subset 1500 font-truetype 2500 \
  font-type1 2500 font-type3 2500 function 2500 icc 2500 image-codec 2000 jbig2-symbols 2500 redact 1000 \
  render-file 2000 shading 1000
