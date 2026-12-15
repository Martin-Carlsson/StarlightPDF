#!/bin/sh
# os: linux
# The dependency tree of each crate ci/setup.sh installs, locked in ci/tools/NAME/Cargo.lock, against deny.toml's
# licenses and advisories. A release archive's is its crate's own lockfile. ci/tools/NAME/exceptions.toml may list, each
# with its reason, advisories to ignore and license exceptions: they are added to deny.toml for that tree alone, and
# with -D warnings one that no longer applies fails.
set -eu -o pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
need cargo-deny tool-dependencies
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
tool_crates >"${tmp}/crates"
cut -d' ' -f2 "${tmp}/crates" | LC_ALL=C sort >"${tmp}/want"
(cd ci/tools && find . -name Cargo.lock) | sed 's|^\./||; s|/Cargo\.lock$||' | LC_ALL=C sort >"${tmp}/have"
if ! cmp -s "${tmp}/want" "${tmp}/have"; then
  echo 'ci/tools: lockfiles differ from the crates ci/setup.sh installs:' >&2
  LC_ALL=C comm -3 "${tmp}/want" "${tmp}/have" >&2
  exit 1
fi
bad=0
# Each tool's directory holds its lockfile and, at most, its exceptions: entries of an id or crate@version, a reason, or
# a crate@version allowing one license after a comment saying why.
for f in ci/tools/*/*; do
  case ${f##*/} in
    Cargo.lock) ;;
    exceptions.toml)
      awk '
        function fail(why) { printf "%s:%d: %s\n", FILENAME, FNR, why > "/dev/stderr"; bad = 1 }
        function close_entry() {
          if (kind == "ignore" && (!keyed || !reason)) fail("an ignore needs an id or crate and a reason")
          if (kind == "exception" && (!keyed || !allowed)) fail("an exception needs a crate and one license")
        }
        /^#/ { said = 1; next }
        /^$/ { said = 0; next }
        /^\[\[advisories\.ignore\]\]$/ { close_entry(); kind = "ignore"; keyed = reason = 0; next }
        /^\[\[licenses\.exceptions\]\]$/ {
          close_entry()
          if (!said) fail("say why above an exception")
          kind = "exception"; keyed = allowed = 0; next
        }
        kind == "ignore" && !keyed && /^id = "RUSTSEC-[0-9]+-[0-9]+"$/ { keyed = 1; next }
        kind != "" && !keyed && /^crate = "[A-Za-z0-9_-]+@[0-9][^" ]*"$/ { keyed = 1; next }
        kind == "ignore" && !reason && /^reason = ".+"$/ { reason = 1; next }
        kind == "exception" && !allowed && /^allow = \["[A-Za-z0-9.+-]+"\]$/ { allowed = 1; next }
        { fail("not an exception entry") }
        END { close_entry(); exit bad }
      ' "${f}" || bad=1
      ;;
    *)
      echo "${f}: ci/tools holds only Cargo.lock and exceptions.toml" >&2
      bad=1
      ;;
  esac
done
while read -r how name version; do
  lock=ci/tools/${name}/Cargo.lock
  dir=target/tools/${name}-${version}
  if ! [ -f "${dir}.crate" ]; then
    echo "${name} ${version} is missing: run sh ci/setup.sh tool-dependencies" >&2
    exit 1
  fi
  if [ "${how}" = fetch ] && ! tar -xzOf "${dir}.crate" "${name}-${version}/Cargo.lock" | cmp -s - "${lock}"; then
    echo "${lock}: differs from the lockfile ${name} ${version} ships, which built its release archive" >&2
    bad=1
  fi
  cp "${lock}" "${dir}/Cargo.lock"
  # A release archive's lockfile cannot take the versions that fix an advisory its exceptions ignore.
  awk -v how="${how}" '{ print } how == "fetch" && $0 == "[advisories]" { print "patched = \"allow\"" }' deny.toml \
    >"${tmp}/${name}.toml"
  if [ -f "ci/tools/${name}/exceptions.toml" ]; then cat "ci/tools/${name}/exceptions.toml" >>"${tmp}/${name}.toml"; fi
  cargo deny --frozen --manifest-path "${dir}/Cargo.toml" --config "${tmp}/${name}.toml" --exclude-dev check -D warnings \
    licenses advisories </dev/null || bad=1
done <"${tmp}/crates"
exit "${bad}"
