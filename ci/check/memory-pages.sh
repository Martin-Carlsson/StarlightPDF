#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
cargo test --locked -p starlightpdf-memory --test pages_and_streams
