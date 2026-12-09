#!/bin/sh
# Runs fuzz targets seeded from $1: sh ci/fuzz.sh SEEDS TARGET RUNS...
set -eu
cd "$(dirname "$0")/.."
# Nightly for cargo-fuzz only, pinned by date, as ci/setup.sh installs; fetch locks deps as cargo fuzz has no --locked.
nightly='nightly-2026-11-12'
cargo fetch --frozen
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
# A count of runs per target, corpus included, not a time; each area within CI's 10 minutes.
seeds=$1
shift
find "${seeds}" -type f | sort >"${tmp}/files"
# Corpus blobs on origin/main, which CI's shallow checkout lacks.
if git rev-parse -q --verify origin/main >/dev/null; then
  git ls-tree -r origin/main -- tests/corpus | awk '{ print $3 }' >"${tmp}/main"
fi
# Target $1 runs each seed once, failing on one past half the timeout, which would make fuzzing flaky.
replay() {
  target=$1
  set --
  while IFS= read -r seed; do set -- "$@" "${seed}"; done <"${tmp}/files"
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
  # Each seed's time; one new or changed since origin/main fails past 1 s.
  slow=0
  # "ms path", so a path's spaces stay in seed.
  sed -n 's/^Executed \(.*\) in \([0-9]*\) ms$/\2 \1/p' "${tmp}/replay" >"${tmp}/times"
  while IFS= read -r line; do
    ms=${line%% *}
    seed=${line#* }
    file=tests/corpus/${seed#"${seeds}"/}
    echo "${target}: ${file} ${ms} ms"
    [ "${ms}" -gt 1000 ] && [ -f "${tmp}/main" ] || continue
    blob=$(git hash-object "${seed}")
    if ! grep -qxF "${blob}" "${tmp}/main"; then
      echo "${target}: new or changed seed ${file} takes ${ms} ms, over 1 s: make it faster" >&2
      slow=1
    fi
  done <"${tmp}/times"
  [ "${slow}" = 0 ] || exit 1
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
