#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need cargo-vet audits
if grep -Eq '^\[\[?exemptions' supply-chain/config.toml; then
  echo 'supply-chain/config.toml: exemptions are not allowed' >&2
  exit 1
fi
cargo vet --locked --frozen
