#!/bin/sh
# os: linux
# The documentation's TypeScript declarations, checked against the package's types, and its examples, type checked
# against them and run in Node.js.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need wasm-bindgen docs-javascript
need_node_24
py=$(python_311)
out=target/docs/javascript
sh ci/javascript-package.sh
"${py}" -I ci/docs.py generate ts "${out}" target/javascript/package/index.d.ts
(cd "${out}" && npm install -q --offline --ignore-scripts --no-audit --no-fund --no-package-lock \
  ../../javascript/starlightpdf-*.tgz)
npx --offline -y -p typescript@7.1.2 tsc -p "${out}"
"${py}" -I ci/docs.py run "${out}" node
