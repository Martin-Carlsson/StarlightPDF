#!/bin/sh
# Runs fuzz targets seeded from $1: sh ci/fuzz.sh SEEDS TARGET RUNS...
set -eu
cd "$(dirname "$0")/.."
# Nightly for cargo-fuzz only, pinned by date; fetch locks deps as cargo fuzz has no --locked.
nightly='nightly-2026-11-12'
rustup toolchain install --no-self-update --profile minimal "${nightly}"
cargo fetch --locked
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
# A count of runs per target, corpus included, not a time; each area within CI's 10 minutes.
seeds=$1
shift
# Corpus, then seeded runs, before lints so a planted fault is a finding; new inputs go to the first dir; cmp and reload off: nondeterministic.
while [ "$#" -gt 0 ]; do
  mkdir "${tmp}/$1"
  cargo "+${nightly}" fuzz run "$1" "${tmp}/$1" "${seeds}" -- \
    -seed=1 "-runs=$2" -use_cmp=0 -reload=0 -timeout=10 -malloc_limit_mb=256
  shift 2
done
cargo fmt --check -p starlightpdf-fuzz
cargo clippy --all-targets --locked -p starlightpdf-fuzz
