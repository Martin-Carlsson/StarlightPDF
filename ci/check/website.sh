#!/bin/sh
# os: linux
# Usage: website.sh [1/3|2/3|3/3|deploy]: all, a CI part, or the site to deploy with its own tests.
set -eu -o pipefail
part=${1-}
case ${part} in
  '' | 1/3 | 2/3 | 3/3 | deploy) ;;
  *)
    echo 'usage: sh ci/check.sh website [1/3|2/3|3/3|deploy]' >&2
    exit 2
    ;;
esac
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
node_modules/.bin/svelte-kit sync
if [ "${part:-1/3}" = 1/3 ]; then
  node_modules/.bin/biome ci --error-on-warnings || failed=1
  node_modules/.bin/svelte-check --tsconfig ./tsconfig.json --fail-on-warnings || failed=1
  # The tests and the service worker, TypeScript projects of their own.
  node_modules/.bin/tsc -p tests/tsconfig.json || failed=1
  node_modules/.bin/tsc -p src/service-worker || failed=1
fi
[ -z "${failed}" ] || exit 1
node_modules/.bin/vite build
cd ..
cp target/website/package/LICENSE website/build
# The site's module and the npm packages in its JavaScript and CSS, which vite build lists.
"$(python_311)" ci/notices.py --manifest-path Cargo.toml --package starlightpdf-javascript \
  --target wasm32-unknown-unknown --npm target/website/npm-packages.txt \
  --output website/build/THIRD-PARTY-NOTICES.txt
run() {
  node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr "$@" || failed=1
}
# By itself, as the browsers of the other tests starve the dev server.
if [ "${part:-1/3}" = 1/3 ]; then run website/tests/dev.test.mts; fi
# Split so that the parts take as long; a file not named here is in 3/3, and in deploy unless the tool's.
set --
for file in website/tests/*.test.mts; do
  case ${file} in
    */dev.test.mts) continue ;;
    */tool-compress.test.mts | */tool-crop.test.mts | */tool-details.test.mts | */tool-marks.test.mts | \
      */tool-panels.test.mts | */tool-sheets.test.mts | */tool-split.test.mts) of=1/3 ;;
    */tool-console.test.mts | */tool-desk.test.mts | */tool-files.test.mts | */tool-keep.test.mts | \
      */tool-redact.test.mts | */tool-signed.test.mts) of=2/3 ;;
    */tool-*.test.mts) of=3/3 ;;
    *) of='3/3 deploy' ;;
  esac
  case " ${of}" in
    *" ${part}"*) set -- "$@" "${file}" ;;
    *) ;;
  esac
done
run "$@"
[ -z "${failed}" ]
