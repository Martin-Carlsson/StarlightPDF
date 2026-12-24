#!/bin/sh
# Runs mypy with every check, for each platform, under Python $1, or with -, in a new venv of ci/setup.sh's wheels; the
# rest are more arguments and the paths. Run from the repository root.
set -eu -o pipefail
py=$1
shift
if [ "${py}" = - ]; then
  # shellcheck source=ci/lib.sh
  . ci/lib.sh
  tmp=$(mktemp -d)
  trap 'rm -rf "${tmp}"' EXIT
  "$(python_311)" -m venv "${tmp}/venv"
  py=${tmp}/venv/bin/python
  "${py}" -m pip install -q --no-index -f target/python --require-hashes --only-binary :all: \
    -r bindings/python/requirements-dev.txt
  set -- --cache-dir "${tmp}/mypy" "$@"
fi
# The modules bindings/python/tests/test_protection.py imports.
export MYPYPATH=tests/corpus-generators
for c in deprecated exhaustive-match explicit-override ignore-without-code mutable-override possibly-undefined \
  redundant-expr redundant-self truthy-bool truthy-iterable unimported-reveal unused-awaitable unused-ignore; do
  set -- "$@" --enable-error-code "${c}"
done
# Each platform, as a branch on sys.platform is checked only for its own.
for platform in linux darwin win32; do
  "${py}" -m mypy --config-file= --strict --warn-unreachable --strict-equality-for-none --disallow-any-expr \
    --disallow-any-decorated --disallow-any-explicit --disallow-any-unimported --platform "${platform}" "$@"
done
