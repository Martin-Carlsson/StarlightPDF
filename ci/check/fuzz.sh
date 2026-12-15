#!/bin/sh
# os: linux
# The fuzz area of ci/fuzz-areas.txt, then lints of the fuzz crate, once for every fuzz area.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need cargo-fuzz fuzz
# Fuzzing first, so a planted fault is a finding.
sh ci/fuzz.sh fuzz
sh ci/lints.sh
cargo fmt --check -p starlightpdf-fuzz
cargo clippy --all-targets --locked -p starlightpdf-fuzz
RUSTDOCFLAGS='-D warnings' cargo doc --no-deps --locked --document-private-items -p starlightpdf-fuzz
