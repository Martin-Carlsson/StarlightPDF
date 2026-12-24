#!/bin/sh
# Runs every check of an area: ci/check/AREA.sh; else, for a fuzz area, ci/fuzz.sh; else, for ci-NAME,
# tests/ci/test_NAME.py. With --list, prints each area and the systems CI runs it on, "AREA OS...", from the
# "# os:" line of its script or of ci/fuzz-areas.txt; tests/ci runs on Linux.
set -eu -o pipefail
cd "$(dirname "$0")/.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT

# Prints the systems on file $1's one "# os:" line.
os() {
  awk '/^# os:/ {
      n++
      if (NF < 3) bad = 1
      for (i = 3; i <= NF; i++) if ($i !~ /^(linux|macos|windows)$/) bad = 1
      os = substr($0, 7)
    }
    END { if (n != 1 || bad) exit 1; print os }' "$1" >"${tmp}/os" || {
    echo "$1: name in one line \"# os: \" the systems of linux, macos and windows to run it on" >&2
    exit 1
  }
  cat "${tmp}/os"
}

: >"${tmp}/list"
for f in ci/check/*.sh; do
  a=${f#ci/check/}
  o=$(os "${f}")
  echo "${a%.sh} ${o}" >>"${tmp}/list"
done
o=$(os ci/fuzz-areas.txt)
awk '!/^#/ && NF { print $1 }' ci/fuzz-areas.txt >"${tmp}/fuzz"
LC_ALL=C sort -u "${tmp}/fuzz" >"${tmp}/fuzz-areas"
while IFS= read -r a; do
  # A script of its own runs it and more.
  [ -f "ci/check/${a}.sh" ] || echo "${a} ${o}" >>"${tmp}/list"
done <"${tmp}/fuzz-areas"
for f in tests/ci/test_*.py; do
  [ -f "${f}" ] || continue
  a=${f#tests/ci/test_}
  echo "ci-${a%.py} linux" | tr _ - >>"${tmp}/list"
done
LC_ALL=C sort "${tmp}/list" >"${tmp}/areas"
awk '{ print $1 }' "${tmp}/areas" >"${tmp}/names"
LC_ALL=C uniq -d "${tmp}/names" >"${tmp}/twice"
if [ -s "${tmp}/twice" ]; then
  echo "areas named twice:" >&2
  cat "${tmp}/twice" >&2
  exit 1
fi

area=${1-}
if [ "${area}" = --list ]; then
  cat "${tmp}/areas"
  exit
fi
if [ "$#" != 1 ] && [ "$#:${area}" != 2:website ] || ! awk -v a="${area}" '$1 == a { found = 1 } END { exit !found }' "${tmp}/areas"; then
  usage=$(tr '\n' '|' <"${tmp}/names")
  echo "usage: sh ci/check.sh --list|${usage%|}" >&2
  exit 2
fi
if [ -f "ci/check/${area}.sh" ]; then
  shift
  sh "ci/check/${area}.sh" "$@"
  exit
fi
case ${area} in
  ci-*)
    name=$(echo "${area#ci-}" | tr - _)
    py=$(python_311)
    "${py}" -W error -X dev -bb ci/unit.py -s tests/ci -p "test_${name}.py"
    ;;
  *)
    need cargo-fuzz "${area}"
    sh ci/fuzz.sh "${area}"
    ;;
esac
