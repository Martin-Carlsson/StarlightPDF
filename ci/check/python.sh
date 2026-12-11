#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
PY=
for candidate in python3 python; do
  if "${candidate}" -c 'import sys; sys.exit(sys.version_info < (3, 11))' >/dev/null 2>&1; then
    PY=${candidate}
    break
  fi
done
if [ -z "${PY}" ]; then
  echo 'Python 3.11 or newer not found' >&2
  exit 1
fi
sh ci/lints.sh
"${PY}" -W error -X dev -bb -m unittest discover -s tests/ci -p test_notices.py
cargo fmt --check -p starlightpdf-python
cargo clippy --all-targets --locked -p starlightpdf-python
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked -p starlightpdf-python
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
"${PY}" -m venv "${tmp}/venv"
if [ -x "${tmp}/venv/bin/python" ]; then
  venv=${tmp}/venv/bin/python
else
  venv=${tmp}/venv/Scripts/python.exe
fi
"${venv}" -m pip install --no-index ./bindings/python
"${venv}" -W error -X dev -bb -m unittest discover -s bindings/python/tests
"${venv}" -m pip install --no-index -f target/python --require-hashes --only-binary :all: -r bindings/python/requirements-dev.txt
# stubtest caches in the working directory.
(cd "${tmp}" && "${venv}" -m mypy.stubtest --strict-type-check-only starlightpdf)
# The stub as a source so its own errors show.
sh ci/mypy.sh "${venv}" --cache-dir "${tmp}/mypy" --warn-incomplete-stub bindings/python/tests \
  bindings/python/starlightpdf/__init__.pyi
