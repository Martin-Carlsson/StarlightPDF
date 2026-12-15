#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# ruff (MIT): the standard Python linter and formatter; large to write here.
ruff=target/bin/ruff
# shellcheck source=ci/lib.sh
. ci/lib.sh
need "${ruff}" ruff
PY=$(python_311)
tmp=$(mktemp -d target/ruff.XXXXXX)
trap 'rm -rf "${tmp}"' EXIT
py=${tmp}/licenses.py
awk '/<<.PY.$/ { f = 1; next } /^PY$/ { f = 0 } f' ci/licenses.sh >"${py}"
if ! [ -s "${py}" ]; then
  echo "ci/licenses.sh: no Python between <<'PY' and PY to check" >&2
  exit 1
fi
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
# The CI scripts' Python, which no other area type checks.
"${PY}" -m venv "${tmp}/venv"
"${tmp}/venv/bin/python" -m pip install -q --no-index -f target/python --require-hashes --only-binary :all: \
  -r bindings/python/requirements-dev.txt
sh ci/mypy.sh "${tmp}/venv/bin/python" --cache-dir "${tmp}/mypy" ci/*.py tests/ci "${py}"
