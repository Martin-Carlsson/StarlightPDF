#!/bin/sh
# Runs fuzz area $1 of ci/fuzz-areas.txt: each target runs its seeds, then fuzzes inputs past them.
set -eu -o pipefail
cd "$(dirname "$0")/.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
# Nightly for cargo-fuzz only, pinned by date, as ci/setup.sh installs; fetch locks deps as cargo fuzz has no --locked.
nightly='nightly-2026-12-15'
table=ci/fuzz-areas.txt
area=${1:?usage: sh ci/fuzz.sh AREA}
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT

# Every target of fuzz/Cargo.toml runs in some area, and every target named exists.
awk '/^\[/ { bin = $0 == "[[bin]]" } bin && /^name *=/ { gsub(/[" ]/, ""); sub(/^name=/, ""); print }' \
  fuzz/Cargo.toml >"${tmp}/bins"
LC_ALL=C sort -u "${tmp}/bins" >"${tmp}/defined"
awk '!/^#/ && NF { for (i = 3; i <= NF; i += 2) print $i }' "${table}" >"${tmp}/targets"
LC_ALL=C sort -u "${tmp}/targets" >"${tmp}/named"
LC_ALL=C comm -3 "${tmp}/defined" "${tmp}/named" >"${tmp}/unmatched"
if [ -s "${tmp}/unmatched" ]; then
  echo "${table}: name each target of fuzz/Cargo.toml, and only those; differing:" >&2
  cat "${tmp}/unmatched" >&2
  exit 1
fi
if ! awk '!/^#/ && NF && !/^[^ ]+ [^ :]+(:[1-9][0-9]*\/[1-9][0-9]*)?( [^ ]+ [0-9]+)+$/ { bad = 1 } END { exit bad }' \
  "${table}"; then
  echo "${table}: each row is AREA SEEDS[:K/N] then TARGET MUTATIONS pairs, one space apart" >&2
  exit 1
fi
# A seed set's shards for a target, 1/1 unsharded, are K = 1 to N, each once.
if ! awk '!/^#/ && NF {
    set = $2
    k = 1
    n = 1
    if (set ~ /:/) {
      n = set
      sub(/^.*\//, "", n)
      k = set
      sub(/^.*:/, "", k)
      sub(/\/.*$/, "", k)
      sub(/:.*$/, "", set)
    }
    for (i = 3; i < NF; i += 2) {
      key = set " " $i
      if ((key in of) && of[key] != n + 0) bad = 1
      of[key] = n + 0
      rows[key]++
      seen[key, k + 0]++
    }
  }
  END {
    for (key in of) {
      if (rows[key] != of[key]) bad = 1
      for (k = 1; k <= of[key]; k++) if (seen[key, k] != 1) bad = 1
    }
    exit bad
  }' "${table}"; then
  echo "${table}: name shards 1/N to N/N of a seed set and target once each" >&2
  exit 1
fi
# "seeds target mutations" per run of the area.
awk -v a="${area}" '$1 == a { for (i = 3; i < NF; i += 2) print $2, $i, $(i + 1) }' "${table}" >"${tmp}/runs"
if ! [ -s "${tmp}/runs" ]; then
  echo "${table}: no area ${area}" >&2
  exit 2
fi

# Corpus blobs on BASE, the commit checked against: CI's base, else origin/main.
base=${BASE:-origin/main}
if ! git rev-parse -q --verify "${base}^{commit}" >/dev/null; then
  echo "no ${base} to tell new seeds by: fetch origin/main or set BASE" >&2
  exit 1
fi
git ls-tree -r "${base}" -- tests/corpus >"${tmp}/tree"
awk '{ print $3 }' "${tmp}/tree" >"${tmp}/main"
# libFuzzer's seed, SEED or from the commit: each explores new inputs, and a run reproduces from its commit and seed;
# 0 picks at random.
head=$(git rev-parse HEAD)
seed=$((0x$(printf '%.7s' "${head}")))
if [ "${seed}" = 0 ]; then seed=1; fi
if [ -n "${SEED:-}" ]; then
  case ${SEED} in
    0* | *[!0-9]*) ;;
    *) [ "${#SEED}" -gt 9 ] || seed=${SEED} ;;
  esac
  if [ "${seed}" != "${SEED}" ]; then
    echo "SEED: give libFuzzer's seed, 1 to 999999999" >&2
    exit 2
  fi
fi

# Copies seed set $1, as ci/fuzz-areas.txt describes, to directory $2.
copy_seeds() {
  mkdir "$2"
  find tests/corpus -type f -exec wc -c {} + >"${tmp}/sizes"
  # "size path" under tests/corpus, without wc's totals, by size then path.
  sed -n 's/^ *\([0-9]*\) tests\/corpus\//\1 /p' "${tmp}/sizes" >"${tmp}/sized"
  LC_ALL=C sort -k1,1n -k2 "${tmp}/sized" >"${tmp}/sorted"
  seeded "$1" <"${tmp}/sorted" >"${tmp}/held"
  shard=1/1
  case $1 in *:*) shard=${1##*:} ;; *) ;; esac
  awk -v k="${shard%/*}" -v n="${shard#*/}" 'NR % n == k % n { sub(/^[0-9]+ /, ""); print }' "${tmp}/held" \
    >"${tmp}/shard"
  while IFS= read -r file; do
    copy=$2/${file}
    mkdir -p "${copy%/*}"
    cp "tests/corpus/${file}" "${copy}"
  done <"${tmp}/shard"
}

# The target's panic message in log $1 after ": ", if any.
why() {
  sed -n '/ panicked at /{n;s/^/: /;p;q;}' "$1"
}

# Target $1 runs each seed listed in file $2 alone, failing on one past half the timeout, which would make fuzzing
# flaky, or on one new or changed since ${base} past 1 s.
replay() {
  target=$1
  list=$2
  set --
  while IFS= read -r file; do set -- "$@" "${file}"; done <"${list}"
  if ! cargo "+${nightly}" fuzz run "${target}" "$@" -- -timeout=5 -malloc_limit_mb=256 >"${tmp}/replay" 2>&1 </dev/null; then
    tail -n 30 "${tmp}/replay" >&2
    # The seed last run.
    sed -n 's/^Running: //p' "${tmp}/replay" >"${tmp}/ran"
    file=$(tail -n 1 "${tmp}/ran")
    name=tests/corpus/${file#"${seeds}"/}
    if grep -q 'libFuzzer: timeout' "${tmp}/replay"; then
      echo "${target}: seed ${name} takes over 5 s, half the fuzzing timeout: make it faster" >&2
    else
      said=$(why "${tmp}/replay")
      printf '%s\n' "${target}: seed ${name} fails${said}" >&2
    fi
    exit 1
  fi
  slow=0
  # "ms path", so a path's spaces stay in file.
  sed -n 's/^Executed \(.*\) in \([0-9]*\) ms$/\2 \1/p' "${tmp}/replay" >"${tmp}/times"
  while IFS= read -r line; do
    ms=${line%% *}
    file=${line#* }
    name=tests/corpus/${file#"${seeds}"/}
    echo "${target}: ${name} ${ms} ms"
    [ "${ms}" -gt 1000 ] || continue
    blob=$(git hash-object "${file}")
    if ! grep -qxF "${blob}" "${tmp}/main"; then
      echo "${target}: new or changed seed ${name} takes ${ms} ms, over 1 s: make it faster" >&2
      slow=1
    fi
  done <"${tmp}/times"
  [ "${slow}" = 0 ] || exit 1
}

# Prints input file $1 as base64 where up to 1 MiB, to rebuild from the log.
show() {
  size=$(wc -c <"$1")
  if [ "${size}" -le 1048576 ]; then
    echo "${target}: ${1##*/} as base64:" >&2
    base64 <"$1" >&2
  else
    echo "${target}: ${1##*/} is past 1 MiB to print" >&2
  fi
}

# Names each input the run of ${target} wrote, slow or failing: a seed by its path, which libFuzzer names by its
# SHA-1, any other printed.
units() {
  sed -n 's/.*Test unit written to //p' "${tmp}/run" >"${tmp}/units"
  if ! [ -s "${tmp}/units" ]; then
    echo "${target}: failed, writing no input" >&2
    return
  fi
  if command -v sha1sum >/dev/null 2>&1; then sha=sha1sum; else sha=shasum; fi
  # "SHA-1  path" per seed.
  while IFS= read -r file; do "${sha}" "${file}"; done <"${tmp}/files" >"${tmp}/sums"
  while IFS= read -r unit; do
    name=${unit##*/}
    case ${name} in
      slow-unit-*) what='takes over 5 s' ;;
      *) what="fails: ${name%%-*}$(why "${tmp}/run")" ;;
    esac
    file=$(awk -v sum="${name##*-}" '$1 == sum { sub(/^[^ ]+  /, ""); print; exit }' "${tmp}/sums")
    if [ -n "${file}" ]; then
      printf '%s\n' "${target}: seed tests/corpus/${file#"${seeds}"/} ${what} in the run, though not alone: make it faster" >&2
    elif [ -f "${unit}" ]; then
      printf '%s\n' "${target}: input ${name}, past the seeds, ${what}" >&2
      show "${unit}"
    else
      printf '%s\n' "${target}: input ${name}, past the seeds, ${what}; not found to print" >&2
    fi
  done <"${tmp}/units"
}

cargo fetch --frozen
# Each target times its new or changed seeds alone, then loads every seed once and fuzzes; new inputs go to the first
# dir; cmp and reload off: nondeterministic.
copied=
while read -r set target mutations; do
  printf '%s' "${set}" >"${tmp}/set"
  key=$(cksum <"${tmp}/set")
  seeds=${tmp}/seeds/${key%% *}
  mkdir -p "${tmp}/seeds"
  [ -d "${seeds}" ] || copy_seeds "${set}" "${seeds}"
  if [ "${set}" != "${copied}" ]; then
    find "${seeds}" -type f >"${tmp}/listed"
    LC_ALL=C sort "${tmp}/listed" >"${tmp}/files"
    if ! [ -s "${tmp}/files" ]; then
      echo "${set}: no seeds" >&2
      exit 1
    fi
    git hash-object --stdin-paths <"${tmp}/files" >"${tmp}/blobs"
    # The seeds whose blob is not on ${base}.
    paste -d ' ' "${tmp}/blobs" "${tmp}/files" >"${tmp}/hashed"
    awk 'NR == FNR { old[$0]; next } !($1 in old) { sub(/^[^ ]+ /, ""); print }' "${tmp}/main" "${tmp}/hashed" \
      >"${tmp}/new"
    copied=${set}
  fi
  [ ! -s "${tmp}/new" ] || replay "${target}" "${tmp}/new"
  mkdir -p "${tmp}/found-${target}"
  echo "${target}: HEAD ${head} SEED=${seed}"
  # libFuzzer counts the seeds as runs.
  runs=$(($(wc -l <"${tmp}/files") + mutations))
  ran=0
  cargo "+${nightly}" fuzz run "${target}" "${tmp}/found-${target}" "${seeds}" -- "-seed=${seed}" "-runs=${runs}" \
    -use_cmp=0 -reload=0 -timeout=10 -malloc_limit_mb=256 -report_slow_units=5 -print_funcs=0 >"${tmp}/run" 2>&1 </dev/null || ran=$?
  # The seeds' part of the run, before libFuzzer's INITED.
  sed '/INITED/q' "${tmp}/run" >"${tmp}/loaded"
  if ! grep -q INITED "${tmp}/loaded" || grep -q '^Slowest unit: ' "${tmp}/loaded"; then
    # A seed failed or took 5 s: alone, each names itself; else the run names it.
    cat "${tmp}/run" >&2
    replay "${target}" "${tmp}/files"
    units
    exit 1
  fi
  if [ "${ran}" != 0 ] || grep -q '^Slowest unit: ' "${tmp}/run"; then
    cat "${tmp}/run" >&2
    units
    exit 1
  fi
  grep -E -- '-runs=|INITED|^Done ' "${tmp}/run"
done <"${tmp}/runs"
