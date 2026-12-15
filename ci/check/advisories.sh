#!/bin/sh
# os: linux
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need cargo-deny advisories
# ci/setup.sh fetches the advisory database.
cargo deny --frozen check -D warnings advisories
