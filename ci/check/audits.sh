#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-vet >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-vet" ] || {
  echo 'cargo-vet is missing: run sh ci/setup.sh' >&2
  exit 1
}
if grep -Eq '^\[\[?exemptions' supply-chain/config.toml; then
  echo 'supply-chain/config.toml: exemptions are not allowed' >&2
  exit 1
fi
cargo vet --locked --frozen
