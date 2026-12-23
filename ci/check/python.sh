#!/bin/sh
# os: linux macos windows
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
PY=$(python_311)
sh ci/lints.sh
cargo fmt --check -p starlightpdf-python
cargo clippy --all-targets --locked -p starlightpdf-python
# The public view flags links to private items; the private one checks their docs.
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked -p starlightpdf-python
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked --document-private-items -p starlightpdf-python
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
"${PY}" -m venv "${tmp}/venv"
if [ -x "${tmp}/venv/bin/python" ]; then
  venv=${tmp}/venv/bin/python
else
  venv=${tmp}/venv/Scripts/python.exe
fi
"${venv}" -m pip install --no-index ./bindings/python
"${venv}" -W error -X dev -bb ci/unit.py -s bindings/python/tests
"${venv}" -m pip install --no-index -f target/python --require-hashes --only-binary :all: -r bindings/python/requirements-dev.txt
# stubtest caches in the working directory.
(cd "${tmp}" && "${venv}" -m mypy.stubtest --strict-type-check-only starlightpdf)
# The stub as a source so its own errors show; security.py as test_protection.py imports it.
sh ci/mypy.sh "${venv}" --cache-dir "${tmp}/mypy" --warn-incomplete-stub bindings/python/tests \
  tests/corpus-generators/security.py \
  bindings/python/starlightpdf/__init__.pyi bindings/python/build_backend.py
