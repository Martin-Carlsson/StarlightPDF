#!/bin/sh
# Builds the npm package's files from bindings/javascript into the directory $1/package: both WebAssembly modules and the compiled library.
# With $2 "without-rendering", only that module, as the website needs.
set -eu
cd "$(dirname "$0")/.."
out=$1
wasm=target/wasm32-unknown-unknown/release/starlightpdf_javascript.wasm
rm -rf "${out}"
# The module the library's types are checked against.
types=package/without-rendering
if [ "${2:-}" != without-rendering ]; then
  types=package
  # So a build that writes no .wasm fails rather than ship a stale one.
  rm -f "${wasm}"
  cargo build --release --locked --target wasm32-unknown-unknown -p starlightpdf-javascript
  wasm-bindgen --target web --out-dir "${out}/package/wasm" "${wasm}"
fi
# Without rendering, for starlightpdf/without-rendering; both builds write the same file.
without=${out}/package/without-rendering
rm -f "${wasm}"
cargo build --release --locked --no-default-features --target wasm32-unknown-unknown -p starlightpdf-javascript
wasm-bindgen --target web --out-dir "${without}/wasm" "${wasm}"
cp bindings/javascript/package.json LICENSE "${out}/package"
py=
for candidate in python3 python; do
  if "${candidate}" -c 'import sys; sys.exit(sys.version_info < (3, 11))' >/dev/null 2>&1; then
    py=${candidate}
    break
  fi
done
"${py:?Python 3.11 or newer not found}" ci/notices.py --manifest-path Cargo.toml --package starlightpdf-javascript \
  --target wasm32-unknown-unknown --output "${out}/package/THIRD-PARTY-NOTICES.txt"
# TypeScript (Apache-2.0): the standard type checker and compiler.
# bindings/javascript/tsconfig.json, with its output in ${out}/package; ${out} is target/NAME.
printf '{"extends":"../../bindings/javascript/tsconfig.json","compilerOptions":{"outDir":"package","rootDirs":["../../bindings/javascript/lib","%s"]}}\n' "${types}" >"${out}/tsconfig.json"
npx --offline -y -p typescript@7.0.2 tsc -p "${out}"
# The same API over the other module: every URL in it is relative.
cp "${out}/package/"*.js "${out}/package/index.d.ts" "${without}"
