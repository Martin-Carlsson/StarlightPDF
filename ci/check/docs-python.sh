#!/bin/sh
# os: linux
# The documentation's Python declarations, checked against the stub, and its examples, type checked and run.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
py=$(python_311)
out=target/docs/python
"${py}" -I ci/docs.py generate python "${out}" bindings/python/starlightpdf/__init__.pyi
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
"${py}" -m venv "${tmp}/venv"
venv=${tmp}/venv/bin/python
"${venv}" -m pip install -q --no-index ./bindings/python
"${venv}" -m pip install -q --no-index -f target/python --require-hashes --only-binary :all: \
  -r bindings/python/requirements-dev.txt
sh ci/mypy.sh "${venv}" --cache-dir "${tmp}/mypy" "${out}"
"${py}" -I ci/docs.py run "${out}" "${venv}" -I -W error -X dev
