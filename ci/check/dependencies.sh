#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
sh ci/dependencies.sh
