#!/bin/sh
# os: linux
# The documentation's Rust declarations, checked against the core, and its examples, formatted, linted as the
# workspace's code is, built and run.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
py=$(python_311)
out=target/docs/rust
"${py}" -I ci/docs.py generate rust "${out}" core/src
rustfmt --edition 2024 --check "${out}"/fences/*.rs
CARGO_TARGET_DIR=target cargo clippy --offline --manifest-path "${out}/Cargo.toml"
CARGO_TARGET_DIR=target cargo build --offline --manifest-path "${out}/Cargo.toml"
# Examples read encrypted.pdf's password from the environment, as programs should.
PDF_PASSWORD=user "${py}" -I ci/docs.py run "${out}" "${PWD}/target/debug/docs-examples"
