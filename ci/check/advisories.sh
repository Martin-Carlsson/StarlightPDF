#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
command -v cargo-deny >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/cargo-deny" ] || {
  echo 'cargo-deny is missing: run sh ci/setup.sh' >&2
  exit 1
}
cargo deny --locked check -D warnings advisories
