#!/bin/sh
# os: linux
# The documentation's Python declarations, checked against the stub, and its examples, formatted, linted and type
# checked as the tests are, and run.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
ruff=target/bin/ruff
need "${ruff}" docs-python
py=$(python_311)
out=target/docs/python
"${py}" -I ci/docs.py generate python "${out}" bindings/python/starlightpdf/__init__.pyi
# Each fence as written, then each example as run.
"${ruff}" format --no-cache --config ruff.toml --check "${out}/fences"
"${ruff}" check --no-cache --config ruff.toml --select I "${out}/fences"
"${ruff}" check --no-cache --config ruff.toml "${out}"/*.py
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
"${py}" -m venv "${tmp}/venv"
venv=${tmp}/venv/bin/python
"${venv}" -m pip install -q --no-index ./bindings/python
"${venv}" -m pip install -q --no-index -f target/python --require-hashes --only-binary :all: \
  -r bindings/python/requirements-dev.txt
sh ci/mypy.sh "${venv}" --cache-dir "${tmp}/mypy" "${out}"/*.py
# Examples read encrypted.pdf's password from the environment, as programs should.
PDF_PASSWORD=user "${py}" -I ci/docs.py run "${out}" "${venv}" -I -W error -X dev -bb
