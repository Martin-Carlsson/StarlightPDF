#!/bin/sh
set -eu
cd "$(dirname "$0")/../../website"
test -s pnpm-lock.yaml || { echo 'website/pnpm-lock.yaml is missing or empty' >&2; exit 1; }
# pnpm audits the lockfile of every platform, so no packages need installing.
npx -y pnpm@12.23.0 audit --audit-level low
