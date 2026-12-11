#!/bin/sh
# os: linux macos windows
set -eu
cd "$(dirname "$0")/../.."
sh ci/lints.sh
cargo fmt --check -p starlightpdf-memory
cargo clippy --all-targets --locked -p starlightpdf-memory
# Every test file but the one memory-pages runs.
set --
for file in tests/memory/tests/*.rs; do
  name=$(basename "${file}" .rs)
  [ "${name}" = pages_and_streams ] || set -- "$@" --test "${name}"
done
cargo test --locked -p starlightpdf-memory "$@"
cargo test --locked -p starlightpdf-memory --doc
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked -p starlightpdf-memory
