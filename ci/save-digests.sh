#!/bin/sh
# Runs the save.tsv cases, natively or in WebAssembly as $1 says, in two processes, each listing the SHA-256 of every
# save unencrypted or by cipher=Rc4; fails unless both give the same lines, sorted. Leaves them at target/digests/$1.txt
# and prints them.
# With $2, the list a run with STARLIGHTPDF_DIGESTS made already stands for the first process.
set -eu -o pipefail
cd "$(dirname "$0")/.."
kind=${1-}
case ${kind} in
  native) ;;
  wasm) sh ci/javascript-package.sh >&2 ;;
  *)
    echo 'usage: sh ci/save-digests.sh native|wasm [LIST]' >&2
    exit 2
    ;;
esac
dir=target/digests
mkdir -p "${dir}"
rm -f "${dir}/${kind}.txt"

# Runs the cases in a process of its own, listing to $1.
digests() {
  rm -f "$1"
  # Absolute, as cargo runs tests in the crate's directory; in Windows form for the programs there.
  path=$(pwd)/$1
  if command -v cygpath >/dev/null 2>&1; then path=$(cygpath -w "${path}"); fi
  if [ "${kind}" = native ]; then
    STARLIGHTPDF_DIGESTS=${path} cargo test --locked -p starlightpdf --test conformance save_tsv >&2
  else
    STARLIGHTPDF_CASE=save.tsv STARLIGHTPDF_DIGESTS=${path} node --test --test-name-pattern='^conformance passes in Node\.js$' \
      bindings/javascript/tests/conformance-node.test.mts >&2
  fi
}

first=${2-}
if [ -z "${first}" ]; then
  first=${dir}/${kind}-1
  digests "${first}"
fi
second=${dir}/${kind}-2
digests "${second}"
for list in "${first}" "${second}"; do
  [ -s "${list}" ] || {
    echo "${list}: no save listed" >&2
    exit 1
  }
done
LC_ALL=C sort "${first}" >"${dir}/${kind}-1.txt"
LC_ALL=C sort "${second}" >"${dir}/${kind}-2.txt"
cmp "${dir}/${kind}-1.txt" "${dir}/${kind}-2.txt" >&2 || {
  echo 'two processes saved different bytes:' >&2
  diff "${dir}/${kind}-1.txt" "${dir}/${kind}-2.txt" >&2 || true
  exit 1
}
mv "${dir}/${kind}-1.txt" "${dir}/${kind}.txt"
rm -f "${dir}/${kind}-1" "${second}" "${dir}/${kind}-2.txt"
cat "${dir}/${kind}.txt"
