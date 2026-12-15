#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
test -s website/pnpm-lock.yaml || { echo 'website/pnpm-lock.yaml is missing or empty' >&2; exit 1; }
# ci/setup.sh runs pnpm audit, which has no offline mode; pnpm audits the lockfile of every platform.
cat target/website-advisories.txt
status=$(cat target/website-advisories.status)
exit "${status}"
