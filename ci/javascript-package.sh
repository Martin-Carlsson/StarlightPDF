#!/bin/sh
# Builds and packs the npm package into target/javascript, as the JavaScript tests install it; ci/wasm-package.sh's --main passes on.
set -eu -o pipefail
cd "$(dirname "$0")/.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need wasm-bindgen javascript
need_node_24
out=target/javascript
sh ci/wasm-package.sh "${out}" "$@"
# The fields bindings/javascript/Cargo.toml states, as npm spells them.
cargo metadata --locked --no-deps --format-version 1 >"${out}/metadata.json"
node -e '
const { readFileSync, writeFileSync } = require("node:fs");
const [metadata, manifest] = process.argv.slice(1);
const crate = JSON.parse(readFileSync(metadata, "utf8")).packages.find((p) => p.name === "starlightpdf-javascript");
const { version, description, keywords, homepage, license } = crate;
const repository = { type: "git", url: "git+" + crate.repository + ".git" };
const fields = { ...JSON.parse(readFileSync(manifest, "utf8")), version, description, keywords, homepage, license, repository };
writeFileSync(manifest, JSON.stringify(fields, null, 2) + "\n");
' "${out}/metadata.json" "${out}/package/package.json"
(cd "${out}/package" && npm pack --pack-destination ..)
