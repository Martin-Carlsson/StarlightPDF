#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need wasm-bindgen website
need_node_24
sh ci/wasm-package.sh target/website
cd website
# pnpm (MIT): installs the website's packages; blocks install scripts.
npx --offline -y pnpm@12.30.1 install --frozen-lockfile --offline
failed=
node_modules/.bin/biome ci --error-on-warnings || failed=1
node_modules/.bin/svelte-kit sync
node_modules/.bin/svelte-check --tsconfig ./tsconfig.json --fail-on-warnings || failed=1
# The tests, a TypeScript project of their own.
node_modules/.bin/tsc -p tests/tsconfig.json || failed=1
[ -z "${failed}" ] || exit 1
node_modules/.bin/vite build
cd ..
cp target/website/package/LICENSE website/build
# The site's module and the npm packages in its JavaScript and CSS, which vite build lists.
"$(python_311)" ci/notices.py --manifest-path Cargo.toml --package starlightpdf-javascript \
  --target wasm32-unknown-unknown --npm target/website/npm-packages.txt \
  --output website/build/THIRD-PARTY-NOTICES.txt
# Runs the test files.
run() {
  node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr "$@" || failed=1
}
# By itself, as the browsers of the other tests starve the dev server.
run website/tests/dev.test.mts
run website/tests/site.test.mts website/tests/docs.test.mts website/tests/npm-packages.test.mts \
  website/tests/stars.test.mts website/tests/tool-*.test.mts
[ -z "${failed}" ]
