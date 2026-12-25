#!/bin/sh
# os: linux macos windows
# core without its default features, apart to keep each within CI's time.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
cargo clippy --all-targets --locked --no-default-features -p starlightpdf
cargo clippy --all-targets --locked --no-default-features -p starlightpdf --features work-count
cargo test --locked --no-default-features -p starlightpdf
