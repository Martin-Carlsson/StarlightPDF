#!/bin/sh
# os: linux macos windows
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/lints.sh
# Prettier: the standard formatter; large to write here.
npx --offline -y prettier@3.10.3 --check bindings/javascript
cargo fmt --check -p starlightpdf-javascript
cargo clippy --all-targets --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
cargo clippy --all-targets --locked --no-default-features --target wasm32-unknown-unknown -p starlightpdf-javascript
# The public view flags links to private items; the private one checks their docs.
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked --document-private-items --target wasm32-unknown-unknown -p starlightpdf-javascript
sh ci/javascript-package.sh
npx --offline -y -p typescript@7.1.2 tsc -p bindings/javascript/tests
# Every test file but the conformance suites, the join and the split, which areas of their own run.
set --
for file in bindings/javascript/tests/*.test.mts; do
  case ${file} in
    */conformance-main-thread.test.mts | */conformance-node.test.mts | */conformance-worker.test.mts | */join.test.mts | */split.test.mts) ;;
    *) set -- "$@" "${file}" ;;
  esac
done
node --test --test-reporter=./bindings/javascript/tests/reporter.mts --test-reporter-destination=stdout --test-reporter=spec --test-reporter-destination=stderr "$@"
