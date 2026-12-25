#!/bin/sh
# Builds the npm package's files from bindings/javascript into the directory $1/package: both WebAssembly modules and the compiled library;
# given --main, without the entry starlightpdf/without-rendering.
set -eu -o pipefail
cd "$(dirname "$0")/.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
out=$1
case ${2-} in
  '' | --main) ;;
  *)
    echo 'usage: sh ci/wasm-package.sh OUT [--main]' >&2
    exit 2
    ;;
esac
wasm=target/wasm32-unknown-unknown/release/starlightpdf_javascript.wasm
rm -rf "${out}"
# So a build that writes no .wasm fails rather than ship a stale one.
rm -f "${wasm}"
cargo build --release --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
wasm-bindgen --target web --out-dir "${out}/package/wasm" "${wasm}"
# Without rendering, for starlightpdf/without-rendering; both builds write the same file.
without=${out}/package/without-rendering
if [ "${2-}" != --main ]; then
  rm -f "${wasm}"
  cargo build --release --locked --no-default-features --target wasm32-unknown-unknown -p starlightpdf-javascript
  wasm-bindgen --target web --out-dir "${without}/wasm" "${wasm}"
fi
cp bindings/javascript/package.json LICENSE "${out}/package"
"$(python_311)" ci/notices.py --manifest-path Cargo.toml --package starlightpdf-javascript \
  --target wasm32-unknown-unknown --output "${out}/package/THIRD-PARTY-NOTICES.txt"
# TypeScript (Apache-2.0): the standard type checker and compiler.
# bindings/javascript/tsconfig.json, with its output in ${out}/package; ${out} is target/NAME.
printf '{"extends":"../../bindings/javascript/tsconfig.json","compilerOptions":{"outDir":"package","rootDirs":["../../bindings/javascript/lib","package"]}}\n' >"${out}/tsconfig.json"
npx --offline -y -p typescript@7.1.2 tsc -p "${out}"
# The same API over the other module: every URL in it is relative.
if [ "${2-}" != --main ]; then cp "${out}/package/"*.js "${out}/package/index.d.ts" "${without}"; fi
