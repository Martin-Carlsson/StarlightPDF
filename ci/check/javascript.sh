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
npx -y prettier@3.10.1 --check bindings/javascript
cargo fmt --check -p starlightpdf-javascript
cargo clippy --all-targets --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
cargo clippy --all-targets --locked --no-default-features --target wasm32-unknown-unknown -p starlightpdf-javascript
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
wasm=target/wasm32-unknown-unknown/release/starlightpdf_javascript.wasm
# So a build that writes no .wasm fails rather than ship a stale one.
rm -f "${wasm}"
cargo build --release --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
out=target/javascript
rm -rf "${out}"
wasm-bindgen --target web --out-dir "${out}/package/wasm" "${wasm}"
# Without rendering, for starlightpdf/without-rendering; both builds write the same file.
without=${out}/package/without-rendering
rm -f "${wasm}"
cargo build --release --locked --no-default-features --target wasm32-unknown-unknown -p starlightpdf-javascript
wasm-bindgen --target web --out-dir "${without}/wasm" "${wasm}"
cp bindings/javascript/package.json LICENSE "${out}/package"
# TypeScript (Apache-2.0): the standard type checker and compiler.
npx -y -p typescript@7.0.2 tsc -p bindings/javascript
# The same API over the other module: every URL in it is relative.
cp "${out}/package/"*.js "${out}/package/index.d.ts" "${without}"
npx -y -p typescript@7.0.2 tsc -p bindings/javascript/tests
version=$(cargo pkgid -p starlightpdf-javascript)
(cd "${out}/package" && npm pkg set "version=${version##*[#@]}" && npm pack --pack-destination ..)
node --test --test-reporter=tap bindings/javascript/tests/*.test.mts
