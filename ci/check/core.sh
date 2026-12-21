#!/bin/sh
# os: linux macos windows
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh ci/lints.sh
cargo fmt --check -p starlightpdf
cargo clippy --all-targets --locked -p starlightpdf
cargo clippy --all-targets --locked -p starlightpdf --features work-count
cargo test --locked -p starlightpdf
sh ci/save-digests.sh native >/dev/null
# Fails if the default build lost rendering, which the suite would accept.
cargo test --locked -p starlightpdf --test render -- --list |
  awk '$0 == "render_writes_baseline_jpeg: test" { found = 1 } END { exit !found }'
cargo clippy --all-targets --locked --no-default-features -p starlightpdf
cargo clippy --all-targets --locked --no-default-features -p starlightpdf --features work-count
cargo test --locked --no-default-features -p starlightpdf
# The public view flags links to private items; the private one checks their docs.
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked -p starlightpdf
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked --document-private-items -p starlightpdf
