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
find "${seeds}" -type f >"${tmp}/found"
files=$(sort "${tmp}/found")
# Target $1 runs each seed once, failing on one past half the timeout, which would make fuzzing flaky.
replay() {
  target=$1
  set --
  for seed in ${files}; do set -- "$@" "${seed}"; done
  if ! cargo "+${nightly}" fuzz run "${target}" "$@" -- -timeout=5 -malloc_limit_mb=256 >"${tmp}/replay" 2>&1; then
    tail -n 30 "${tmp}/replay" >&2
    # The seed last run.
    sed -n 's/^Running: //p' "${tmp}/replay" >"${tmp}/ran"
    seed=$(tail -n 1 "${tmp}/ran")
    if grep -q 'libFuzzer: timeout' "${tmp}/replay"; then
      echo "${target}: seed ${seed} takes over 5 s, half the fuzzing timeout: make it faster" >&2
    else
      echo "${target}: seed ${seed} fails" >&2
    fi
    exit 1
  fi
}
# Corpus, then seeded runs, before lints so a planted fault is a finding; new inputs go to the first dir; cmp and reload off: nondeterministic.
while [ "$#" -gt 0 ]; do
  replay "$1"
  mkdir "${tmp}/$1"
  cargo "+${nightly}" fuzz run "$1" "${tmp}/$1" "${seeds}" -- \
    -seed=1 "-runs=$2" -use_cmp=0 -reload=0 -timeout=10 -malloc_limit_mb=256
  shift 2
done
cargo fmt --check -p starlightpdf-fuzz
cargo clippy --all-targets --locked -p starlightpdf-fuzz
