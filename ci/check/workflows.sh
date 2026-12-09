#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# actionlint (MIT): the standard workflow linter; large to write here. It runs shellcheck on run: scripts,
# with 7 checks off: missing sourced files, and false positives from its ${{ }} placeholders and env:.
[ -x target/bin/actionlint ] || {
  echo 'actionlint is missing: run sh ci/setup.sh workflows' >&2
  exit 1
}
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
sh ci/shellcheck.sh "${tmp}"
files=$(find .github/workflows -type f \( -name '*.yml' -o -name '*.yaml' \) | sort)
set --
for f in ${files}; do set -- "$@" "${f}"; done
target/bin/actionlint -shellcheck="${tmp}/shellcheck" -pyflakes= "$@"
sh ci/workflows.sh "$@"
for f; do
  awk '{ if (a == "defaults:" && b == "  run:" && $0 == "    shell: bash") ok = 1; a = b; b = $0 } END { exit !ok }' "${f}" || {
    echo "${f}: set top-level defaults.run.shell to bash" >&2
    exit 1
  }
done
