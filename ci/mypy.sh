#!/bin/sh
# Runs mypy with every check under Python $1; the rest are more arguments and the paths.
set -eu
py=$1
shift
for c in deprecated exhaustive-match explicit-override ignore-without-code mutable-override possibly-undefined \
  redundant-expr redundant-self truthy-bool truthy-iterable unimported-reveal unused-awaitable unused-ignore; do
  set -- "$@" --enable-error-code "${c}"
done
"${py}" -m mypy --config-file= --strict --warn-unreachable --strict-equality-for-none --disallow-any-expr \
  --disallow-any-decorated --disallow-any-explicit --disallow-any-unimported "$@"
