#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# ruff (MIT): the standard Python linter and formatter; large to write here.
ruff=target/bin/ruff
[ -x "${ruff}" ] || {
  echo 'ruff is missing: run sh ci/setup.sh ruff' >&2
  exit 1
}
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
"${ruff}" check --no-cache --config ruff.toml "$@"
"${ruff}" format --no-cache --config ruff.toml --check "$@"
"${ruff}" check --no-cache --config ruff.toml --stdin-filename ci/licenses.py - <"${py}"
"${ruff}" format --no-cache --config ruff.toml --diff --stdin-filename ci/licenses.py - <"${py}"
