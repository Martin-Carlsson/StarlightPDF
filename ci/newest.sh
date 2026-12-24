#!/bin/sh
# Prints true if main still has this commit's website; else false, as a newer push's run deploys main's.
set -eu -o pipefail
cd "$(dirname "$0")/.."
for n in 1 2 3 4; do
  rm -f .git/*.lock
  git fetch -q --depth=1 "${URL:?}" refs/heads/main &
  s=0
  while [ "${s}" -lt "${FETCH_LIMIT:?}" ] && kill -0 "$!" 2>/dev/null; do
    sleep 1
    s=$((s + 1))
  done
  kill "$!" 2>/dev/null || true
  wait "$!" && break
  [ "${n}" -lt 4 ] || exit 1
done
git -c core.quotePath=false diff --no-renames --name-only HEAD FETCH_HEAD | sh ci/areas.sh |
  awk '$0 == "website" { newer = 1 } END { print newer ? "false" : "true" }'
