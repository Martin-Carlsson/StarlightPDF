#!/bin/sh
# os: linux macos
set -eu -o pipefail
cd "$(dirname "$0")/../.."
sh .claude/skills/build/hook.test.sh
