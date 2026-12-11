#!/bin/sh
# Builds and packs the npm package into target/javascript, as the JavaScript tests install it.
set -eu
cd "$(dirname "$0")/.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need wasm-bindgen javascript
need_node_24
out=target/javascript
sh ci/wasm-package.sh "${out}"
version=$(cargo pkgid -p starlightpdf-javascript)
(cd "${out}/package" && npm pkg set "version=${version##*[#@]}" && npm pack --pack-destination ..)
