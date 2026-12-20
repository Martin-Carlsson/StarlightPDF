#!/bin/sh
# Runs cargo test of starlightpdf-memory with arguments $@, each test in a process of its own, as a measurement counts
# its whole process; one process a core at once, each one's output printed whole.
set -eu -o pipefail
if [ "${1-}" = --runner ]; then
  # Cargo's runner of test binary $2, given libtest arguments after it.
  bin=$2
  shift 2
  tmp=$(mktemp -d)
  trap 'rm -rf "${tmp}"' EXIT
  "${bin}" "$@" --list --format terse | sed -n 's/: test$//p' | awk '{ print NR, $0 }' >"${tmp}/tests"
  # macOS has no nproc.
  cores=$(nproc 2>/dev/null) || cores=$(getconf _NPROCESSORS_ONLN)
  status=0
  xargs -r -n 2 -P "${cores}" sh -c '"$0" --exact "$3" >"$1/$2" 2>&1' "${bin}" "${tmp}" <"${tmp}/tests" || status=$?
  while read -r n _; do cat "${tmp}/${n}"; done <"${tmp}/tests"
  exit "${status}"
fi
cd "$(dirname "$0")/.."
root=$(pwd)
runner="target.'cfg(all())'.runner = ['sh', '${root}/ci/memory-tests.sh', '--runner']"
cargo test --locked -p starlightpdf-memory --config "${runner}" "$@"
