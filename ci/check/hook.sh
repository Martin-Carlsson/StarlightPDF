#!/bin/sh
# os: linux macos
set -eu
cd "$(dirname "$0")/../.."
sh .claude/skills/build/hook.test.sh
