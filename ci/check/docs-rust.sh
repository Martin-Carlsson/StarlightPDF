#!/bin/sh
# os: linux
# The documentation's Rust declarations, checked against the core, and its examples, built and run.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
py=$(python_311)
out=target/docs/rust
"${py}" -I ci/docs.py generate rust "${out}" core/src
CARGO_TARGET_DIR=target cargo build --offline --manifest-path "${out}/Cargo.toml"
"${py}" -I ci/docs.py run "${out}" "${PWD}/target/debug/docs-examples"
