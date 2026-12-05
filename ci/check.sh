#!/bin/sh
# Runs every check of an area: ci/check/AREA.sh.
set -eu

areas='core python javascript website advisories audits dependency-licenses licenses dependencies fuzz fuzz-files fuzz-render fuzz-save workflows hook mods ruff shell website-dependencies website-advisories'
ok=
for a in ${areas}; do
  case ${a} in
    "$*") ok=1 ;;
    *) ;;
  esac
done
if [ -z "${ok}" ]; then
  usage=$(printf '%s' "${areas}" | tr ' ' '|')
  echo "usage: sh ci/check.sh ${usage}" >&2
  exit 2
fi
exec sh "$(dirname "$0")/check/$1.sh"
