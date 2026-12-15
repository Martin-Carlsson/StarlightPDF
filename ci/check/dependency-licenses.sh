#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need cargo-deny dependency-licenses
cargo deny --frozen check -D warnings licenses bans sources
