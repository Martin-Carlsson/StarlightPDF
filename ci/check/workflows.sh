#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
os=$(uname -s)
machine=$(uname -m)
# actionlint (MIT): the standard workflow linter; large to write here. It runs shellcheck on run: scripts,
# with 7 checks off: missing sourced files, and false positives from its ${{ }} placeholders and env:.
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
sh ci/shellcheck.sh "${tmp}"
case "${os}-${machine}" in
  Linux-x86_64) target=linux_amd64 sum=8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8 ;;
  Darwin-arm64) target=darwin_arm64 sum=aba9ced2dee8d27fecca3dc7feb1a7f9a52caefa1eb46f3271ea66b6e0e6953f ;;
  *)
    echo "no actionlint for ${os} ${machine}" >&2
    exit 1
    ;;
esac
version=1.7.12
archive=actionlint_${version}_${target}.tar.gz
curl -fsSL -o "${tmp}/${archive}" "https://github.com/rhysd/actionlint/releases/download/v${version}/${archive}"
printf '%s  %s\n' "${sum}" "${tmp}/${archive}" | shasum -a 256 -c -
tar -xzf "${tmp}/${archive}" -C "${tmp}" actionlint
files=$(find .github/workflows -type f \( -name '*.yml' -o -name '*.yaml' \) | sort)
set --
for f in ${files}; do set -- "$@" "${f}"; done
"${tmp}/actionlint" -shellcheck="${tmp}/shellcheck" -pyflakes= "$@"
sh ci/workflows.sh "$@"
for f; do
  awk '{ if (a == "defaults:" && b == "  run:" && $0 == "    shell: bash") ok = 1; a = b; b = $0 } END { exit !ok }' "${f}" || {
    echo "${f}: set top-level defaults.run.shell to bash" >&2
    exit 1
  }
done
