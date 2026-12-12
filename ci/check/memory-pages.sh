#!/bin/sh
# os: linux macos windows
set -eu
cd "$(dirname "$0")/../.."
cargo test --locked -p starlightpdf-memory --test pages_and_streams
