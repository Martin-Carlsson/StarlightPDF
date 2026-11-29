#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
exec python3 -I ci/website-dependencies.py
