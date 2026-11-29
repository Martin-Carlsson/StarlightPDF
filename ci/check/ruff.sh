#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
os=$(uname -s)
machine=$(uname -m)
# ruff (MIT): the standard Python linter and formatter; large to write here.
mkdir -p target
tmp=$(mktemp -d target/ruff.XXXXXX)
trap 'rm -rf "${tmp}"' EXIT
py=${tmp}/licenses.py
awk '/<<.PY.$/ { f = 1; next } /^PY$/ { f = 0 } f' ci/licenses.sh >"${py}"
files=$(git ls-files -co --exclude-standard '*.py' '*.pyi')
set --
for f in ${files}; do set -- "$@" "${f}"; done
if ! grep -qxF 'select = ["ALL"]' ruff.toml || grep -vxE -e 'target-version = "py311"' -e '\[lint\]' -e 'select = \["ALL"\]' \
  -e 'ignore = \[' -e '  "[A-Z]+[0-9]+", # .*[[:alnum:]].*' -e '\]' -e '' ruff.toml; then
  echo 'ruff.toml: only select = ["ALL"] and ignore entries "CODE", # reason' >&2
  exit 1
fi
if grep -En '#[[:space:]]*((ruff|flake8):[[:space:]]*)?[Nn][Oo][Qq][Aa][[:space:]]*:?[[:space:]]*([A-Z]+[0-9]+[[:space:],]*)*[^[:alnum:]]*$' "${py}" "$@"; then
  echo 'give each noqa a reason after its codes' >&2
  exit 1
fi
case "${os}-${machine}" in
  Linux-x86_64) target=x86_64-unknown-linux-gnu sum=7d261fc981a784668e19e9fa6ad437bfd95b67f2dc263fc1eab87d54d72fcc90 ;;
  Darwin-arm64) target=aarch64-apple-darwin sum=4ffadabec5c5fee1ddb2eecac0787ffe6fa18c665b73da9258b84211f40c5829 ;;
  *)
    echo "no ruff for ${os} ${machine}" >&2
    exit 1
    ;;
esac
version=0.17.5
ruff=target/ruff-${version}-${target}/ruff
if [ ! -x "${ruff}" ]; then
  archive=ruff-${target}.tar.gz
  curl -fsSL -o "${tmp}/${archive}" "https://github.com/astral-sh/ruff/releases/download/${version}/${archive}"
  printf '%s  %s\n' "${sum}" "${tmp}/${archive}" | shasum -a 256 -c -
  tar -xzf "${tmp}/${archive}" -C "${tmp}" --strip-components=1
  mkdir -p "$(dirname "${ruff}")"
  mv "${tmp}/ruff" "${ruff}"
fi
"${ruff}" check --no-cache --config ruff.toml "$@"
"${ruff}" format --no-cache --config ruff.toml --check "$@"
"${ruff}" check --no-cache --config ruff.toml --stdin-filename ci/licenses.py - <"${py}"
"${ruff}" format --no-cache --config ruff.toml --diff --stdin-filename ci/licenses.py - <"${py}"
