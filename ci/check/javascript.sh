#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v wasm-bindgen >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/wasm-bindgen" ] || {
  echo 'wasm-bindgen is missing: run sh ci/setup.sh' >&2
  exit 1
}
node -e 'if (parseInt(process.versions.node, 10) < 24) process.exit(1)' || {
  echo 'Node.js 24 or newer not found' >&2
  exit 1
}
sh ci/lints.sh
# Prettier: the standard formatter; large to write here.
npx --offline -y prettier@3.10.1 --check bindings/javascript
cargo fmt --check -p starlightpdf-javascript
cargo clippy --all-targets --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
cargo clippy --all-targets --locked --no-default-features --target wasm32-unknown-unknown -p starlightpdf-javascript
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
out=target/javascript
sh ci/wasm-package.sh "${out}"
npx --offline -y -p typescript@7.0.2 tsc -p bindings/javascript/tests
version=$(cargo pkgid -p starlightpdf-javascript)
(cd "${out}/package" && npm pkg set "version=${version##*[#@]}" && npm pack --pack-destination ..)
node --test --test-reporter=tap bindings/javascript/tests/*.test.mts
