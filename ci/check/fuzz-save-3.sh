#!/bin/sh
# A shard of fuzz-save.
set -eu
exec sh "$(dirname "$0")/fuzz-save.sh" 3
