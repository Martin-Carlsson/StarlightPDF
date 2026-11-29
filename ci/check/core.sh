#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
sh ci/lints.sh
cargo fmt --check -p starlightpdf -p starlightpdf-memory
cargo clippy --all-targets --locked -p starlightpdf -p starlightpdf-memory
cargo test --locked -p starlightpdf -p starlightpdf-memory
# Fails if the default build lost rendering, which the suite would accept.
cargo test --locked -p starlightpdf --test render -- --list | grep -qx 'render_writes_baseline_jpeg: test'
# Without rendering, alone: the memory crate turns it back on.
cargo clippy --all-targets --locked --no-default-features -p starlightpdf
cargo test --locked --no-default-features -p starlightpdf
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked -p starlightpdf -p starlightpdf-memory
