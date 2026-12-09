#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-fuzz >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-fuzz" ] || {
  echo 'cargo-fuzz is missing: run sh ci/setup.sh' >&2
  exit 1
}
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
# Seeded from all but the render corpus, whose PDFs only renders parse, keeping its PNG and JPEG files.
seeds=${tmp}/seeds
mkdir "${seeds}"
for dir in tests/corpus/*/; do
  case ${dir} in
    tests/corpus/render/)
      mkdir "${seeds}/render"
      cp tests/corpus/render/*.png tests/corpus/render/*.jpg "${seeds}/render"
      ;;
    *) cp -R "${dir%/}" "${seeds}" ;;
  esac
done
sh ci/fuzz.sh "${seeds}" page-count 45350 rebuild 11350 xref-stream-flate 20350
