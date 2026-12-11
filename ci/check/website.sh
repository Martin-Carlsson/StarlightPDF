#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v wasm-bindgen >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/wasm-bindgen" ] || {
  echo 'wasm-bindgen is missing: run sh ci/setup.sh website' >&2
  exit 1
}
node -e 'if (parseInt(process.versions.node, 10) < 24) process.exit(1)' || {
  echo 'Node.js 24 or newer not found' >&2
  exit 1
}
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
