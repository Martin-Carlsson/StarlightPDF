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
export PY
sh ci/licenses.sh
# Changed paths; unset stands for ci/check.sh, which every test below covers.
changed=${CHANGED-ci/check.sh}
if printf '%s\n' "${changed}" | grep -qxF -e tests/ci/test_licenses.py -e ci/licenses.sh -e ci/check.sh -e ci/check/licenses.sh -e REUSE.toml ||
  printf '%s\n' "${changed}" | grep -q '^LICENSES/'; then
  "${PY}" -W error -X dev -bb -m unittest discover -s tests/ci -p test_licenses.py
fi
if printf '%s\n' "${changed}" | grep -qxF -e tests/ci/test_dependencies.py -e ci/dependencies.sh -e ci/check.sh -e ci/check/licenses.sh -e README.md -e Cargo.lock -e ci/setup.sh; then
  "${PY}" -W error -X dev -bb -m unittest discover -s tests/ci -p test_dependencies.py
fi
if printf '%s\n' "${changed}" | grep -qxF -e tests/ci/test_workflows.py -e ci/workflows.sh -e ci/check.sh -e ci/check/licenses.sh; then
  "${PY}" -W error -X dev -bb -m unittest discover -s tests/ci -p test_workflows.py
fi
if printf '%s\n' "${changed}" | grep -qxF -e tests/ci/test_areas.py -e ci/areas.sh -e ci/check.sh -e ci/check/licenses.sh; then
  "${PY}" -W error -X dev -bb -m unittest discover -s tests/ci -p test_areas.py
fi
if printf '%s\n' "${changed}" | grep -qxF -e tests/ci/test_website_dependencies.py -e ci/website-dependencies.py -e ci/check/website-dependencies.sh -e ci/setup.sh -e ci/check.sh -e ci/check/licenses.sh; then
  "${PY}" -W error -X dev -bb -m unittest discover -s tests/ci -p test_website_dependencies.py
fi
if printf '%s\n' "${changed}" | grep -qxF -e tests/ci/test_fuzz.py -e ci/fuzz.sh -e ci/check.sh -e ci/check/licenses.sh ||
  printf '%s\n' "${changed}" | grep -q '^ci/check/fuzz.*\.sh$'; then
  "${PY}" -W error -X dev -bb -m unittest discover -s tests/ci -p test_fuzz.py
fi
