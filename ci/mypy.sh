#!/bin/sh
# Runs mypy with every check, for each platform, under Python $1; the rest are more arguments and the paths.
set -eu -o pipefail
py=$1
shift
for c in deprecated exhaustive-match explicit-override ignore-without-code mutable-override possibly-undefined \
  redundant-expr redundant-self truthy-bool truthy-iterable unimported-reveal unused-awaitable unused-ignore; do
  set -- "$@" --enable-error-code "${c}"
done
# Each platform, as a branch on sys.platform is checked only for its own.
for platform in linux darwin win32; do
  "${py}" -m mypy --config-file= --strict --warn-unreachable --strict-equality-for-none --disallow-any-expr \
    --disallow-any-decorated --disallow-any-explicit --disallow-any-unimported --platform "${platform}" "$@"
done
