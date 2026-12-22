#!/bin/sh
# os: linux
# The documentation's TypeScript declarations, checked against the package's types, and its examples, formatted
# and type checked as the binding's tests are and run in Node.js.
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
# target/ is git-ignored, which prettier would skip.
npx --offline -y prettier@3.10.3 --config bindings/javascript/.prettierrc.json --ignore-path /dev/null --check \
  "${out}/fences"
npx --offline -y -p typescript@7.1.2 tsc -p "${out}"
# Examples read encrypted.pdf's password from the environment, as programs should.
PDF_PASSWORD=user "${py}" -I ci/docs.py run "${out}" node
