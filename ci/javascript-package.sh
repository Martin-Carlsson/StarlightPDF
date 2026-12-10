#!/bin/sh
# Builds and packs the npm package into target/javascript, as the JavaScript tests install it.
set -eu
cd "$(dirname "$0")/.."
command -v wasm-bindgen >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/wasm-bindgen" ] || {
  echo 'wasm-bindgen is missing: run sh ci/setup.sh' >&2
  exit 1
}
node -e 'if (parseInt(process.versions.node, 10) < 24) process.exit(1)' || {
  echo 'Node.js 24 or newer not found' >&2
  exit 1
}
out=target/javascript
sh ci/wasm-package.sh "${out}"
version=$(cargo pkgid -p starlightpdf-javascript)
(cd "${out}/package" && npm pkg set "version=${version##*[#@]}" && npm pack --pack-destination ..)
