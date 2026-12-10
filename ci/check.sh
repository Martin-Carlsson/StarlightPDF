#!/bin/sh
# Runs every check of an area: ci/check/AREA.sh.
set -eu

areas='corpus core memory memory-pages python javascript javascript-main-thread javascript-node javascript-worker website
  advisories audits dependency-licenses licenses dependencies fuzz fuzz-files fuzz-fonts fuzz-structure fuzz-redact
  fuzz-render fuzz-shading fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 workflows hook mods ruff shell
  website-dependencies website-advisories'
ok=
for a in ${areas}; do
  case ${a} in
    "$*") ok=1 ;;
    *) ;;
  esac
done
if [ -z "${ok}" ]; then
  usage=$(printf '%s' "${areas}" | tr -s ' \n' '||')
  echo "usage: sh ci/check.sh ${usage}" >&2
  exit 2
fi
exec sh "$(dirname "$0")/check/$1.sh"
