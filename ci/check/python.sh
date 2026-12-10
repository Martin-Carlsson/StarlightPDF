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
# Every check; the stub as a source so its own errors show.
set --
for c in deprecated exhaustive-match explicit-override ignore-without-code mutable-override possibly-undefined \
  redundant-expr redundant-self truthy-bool truthy-iterable unimported-reveal unused-awaitable unused-ignore; do
  set -- "$@" --enable-error-code "${c}"
done
"${venv}" -m mypy --config-file= --cache-dir "${tmp}/mypy" --strict --warn-unreachable --strict-equality-for-none \
  --disallow-any-expr --disallow-any-decorated --disallow-any-explicit --disallow-any-unimported --warn-incomplete-stub "$@" \
  bindings/python/tests bindings/python/starlightpdf/__init__.pyi
