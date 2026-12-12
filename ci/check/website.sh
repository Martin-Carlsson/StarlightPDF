#!/bin/sh
# os: linux
set -eu
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need wasm-bindgen website
need_node_24
sh ci/wasm-package.sh target/website without-rendering
cd website
# pnpm (MIT): installs the website's packages; blocks install scripts.
npx --offline -y pnpm@12.23.0 install --frozen-lockfile --offline
failed=
node_modules/.bin/biome ci --error-on-warnings || failed=1
node_modules/.bin/svelte-kit sync
node_modules/.bin/svelte-check --tsgo-experimental-api --tsconfig ./tsconfig.json --fail-on-warnings || failed=1
# TypeScript 7 (@typescript/native): svelte-check checks only Svelte files.
node_modules/@typescript/native/bin/tsc -p tests/tsconfig.json || failed=1
[ -z "${failed}" ] || exit 1
node_modules/.bin/vite build
cd ..
node --test --test-reporter=tap website/tests/site.test.mts
