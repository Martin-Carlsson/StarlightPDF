#!/bin/sh
# Runs fuzz area $1 of ci/fuzz-areas.txt: each target replays its seeds, then fuzzes inputs past them.
set -eu
cd "$(dirname "$0")/.."
# Nightly for cargo-fuzz only, pinned by date, as ci/setup.sh installs; fetch locks deps as cargo fuzz has no --locked.
nightly='nightly-2026-11-12'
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
if ! awk '!/^#/ && NF && !/^[^ ]+ [^ ]+( [^ ]+ [0-9]+)+$/ { bad = 1 } END { exit bad }' "${table}"; then
  echo "${table}: each row is AREA SEEDS then TARGET MUTATIONS pairs, one space apart" >&2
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
# libFuzzer's seed, from the commit: each explores new inputs, and a run reproduces from its commit; 0 picks at random.
seed=$(git rev-parse HEAD)
seed=$((0x$(printf '%.7s' "${seed}")))
if [ "${seed}" = 0 ]; then seed=1; fi

# Copies seed set $1, as ci/fuzz-areas.txt describes, to directory $2.
copy_seeds() {
  mkdir "$2"
  case $1 in
    files | files-no-optimize)
      for dir in tests/corpus/*/; do
        case $1:${dir} in
          files-no-optimize:tests/corpus/optimize/) ;;
          *:tests/corpus/render/)
            mkdir "$2/render"
            cp tests/corpus/render/*.png tests/corpus/render/*.jpg "$2/render"
            ;;
          *) cp -R "${dir%/}" "$2" ;;
        esac
      done
      ;;
    save-[1-4])
      find tests/corpus -type f -path 'tests/corpus/*/*' ! -path 'tests/corpus/render/*' -exec wc -c {} + >"${tmp}/sizes"
      # "size path" without wc's totals, by size then path.
      sed -n 's/^ *\([0-9]*\) \(tests\/corpus\/\)/\1 \2/p' "${tmp}/sizes" >"${tmp}/sized"
      LC_ALL=C sort -k1,1n -k2 "${tmp}/sized" >"${tmp}/sorted"
      awk -v k="${1#save-}" 'NR % 4 == k % 4 { sub(/^[0-9]+ /, ""); print }' "${tmp}/sorted" >"${tmp}/shard"
      while IFS= read -r file; do
        copy=$2/${file#tests/corpus/}
        mkdir -p "${copy%/*}"
        cp "${file}" "${copy}"
      done <"${tmp}/shard"
      ;;
    *)
      echo "${table}: no seed set $1" >&2
      exit 1
      ;;
  esac
}

# Target $1 runs each seed in ${seeds} once, failing on one past half the timeout, which would make fuzzing flaky.
replay() {
  target=$1
  set --
  while IFS= read -r file; do set -- "$@" "${file}"; done <"${tmp}/files"
  if ! cargo "+${nightly}" fuzz run "${target}" "$@" -- -timeout=5 -malloc_limit_mb=256 >"${tmp}/replay" 2>&1 </dev/null; then
    tail -n 30 "${tmp}/replay" >&2
    # The seed last run.
    sed -n 's/^Running: //p' "${tmp}/replay" >"${tmp}/ran"
    file=$(tail -n 1 "${tmp}/ran")
    if grep -q 'libFuzzer: timeout' "${tmp}/replay"; then
      echo "${target}: seed ${file} takes over 5 s, half the fuzzing timeout: make it faster" >&2
    else
      echo "${target}: seed ${file} fails" >&2
    fi
    exit 1
  fi
  # Each seed's time; one new or changed since ${base} fails past 1 s.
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

cargo fetch --frozen
# Corpus, then seeded runs; new inputs go to the first dir; cmp and reload off: nondeterministic.
copied=
while read -r set target mutations; do
  if [ "${set}" = all ]; then
    seeds=tests/corpus
  else
    seeds=${tmp}/seeds/${set}
    mkdir -p "${tmp}/seeds"
    [ -d "${seeds}" ] || copy_seeds "${set}" "${seeds}"
  fi
  if [ "${set}" != "${copied}" ]; then
    find "${seeds}" -type f >"${tmp}/listed"
    LC_ALL=C sort "${tmp}/listed" >"${tmp}/files"
    if ! [ -s "${tmp}/files" ]; then
      echo "${set}: no seeds" >&2
      exit 1
    fi
    copied=${set}
  fi
  replay "${target}"
  mkdir -p "${tmp}/found-${target}"
  # libFuzzer counts the seeds as runs.
  runs=$(($(wc -l <"${tmp}/files") + mutations))
  cargo "+${nightly}" fuzz run "${target}" "${tmp}/found-${target}" "${seeds}" -- \
    "-seed=${seed}" "-runs=${runs}" -use_cmp=0 -reload=0 -timeout=10 -malloc_limit_mb=256 </dev/null
done <"${tmp}/runs"
