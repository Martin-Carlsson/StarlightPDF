#!/bin/sh
# Changed paths on stdin, one per line; prints the areas to run, sorted. Given the event pull_request or push, leaves out
# those whose script has a line "# nightly": only the nightly and runs by hand run them.
set -eu -o pipefail
cd "$(dirname "$0")/.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT

nl='
'
selected=
# Selects the areas $1 and on.
select_areas() {
  for a; do selected=${selected}${a}${nl}; done
}
# Selects the areas that test the core.
select_core() {
  select_areas core core-no-default-features
}
# Selects the areas that test memory use.
select_memory() {
  select_areas memory memory-pages memory-save memory-split
}
# Selects the areas that check the documentation's code.
select_docs() {
  select_areas docs-javascript docs-python docs-rust
}
# Selects the areas that test the JavaScript package.
select_javascript() {
  select_areas javascript javascript-join javascript-main-thread javascript-main-thread-firefox \
    javascript-main-thread-safari javascript-node javascript-split javascript-worker javascript-worker-firefox \
    javascript-worker-safari
}
# Saves the area list once.
list_areas() {
  if ! [ -f "${tmp}/every" ]; then
    sh ci/check.sh --list >"${tmp}/list"
    awk '{ print $1 }' "${tmp}/list" >"${tmp}/every"
  fi
}
# Selects every area.
select_every() {
  list_areas
  selected=${selected}$(cat "${tmp}/every")${nl}
}
# Selects every fuzz area of ci/fuzz-areas.txt.
select_fuzz() {
  awk '!/^#/ && NF { print $1 }' ci/fuzz-areas.txt >"${tmp}/fuzz"
  selected=${selected}$(cat "${tmp}/fuzz")${nl}
}
# Corpus files changed, "0 PATH" under tests/corpus, for the fuzz areas they seed.
: >"${tmp}/corpus"
: >"${tmp}/named"
while IFS= read -r path || [ -n "${path}" ]; do
  select_areas licenses
  case ${path} in
    # ci-release checks every workflow's permissions and secrets; ci-checkout these two's check-out steps.
    .github/workflows/ci.yml | .github/workflows/release.yml) select_areas workflows ci-checkout ci-release ;;
    .github/workflows/*) select_areas workflows ci-release ;;
    .github/actionlint.yaml) select_areas workflows ;;
    .claude/settings.json | .claude/skills/build/hook.sh | .claude/skills/build/hook.test.sh) select_areas hook ;;
    .claude/mods/* | .claude-plugin/*) select_areas mods ;;
    Cargo.toml | core/Cargo.toml | bindings/javascript/Cargo.toml)
      select_areas audits dependencies dependency-licenses website
      ;;
    */Cargo.toml) select_areas audits dependencies dependency-licenses ;;
    *) ;;
  esac
  case ${path} in
    *.py | *.pyi | ci/licenses.sh | ci/mypy.sh | bindings/python/requirements-dev.txt | ruff.toml) select_areas ruff ;;
    *) ;;
  esac
  case ${path} in
    *.sh) select_areas shell ;;
    *) ;;
  esac
  case ${path} in
    bindings/python/requirements-dev.txt | tests/corpus-generators/* | tests/corpus/*) select_areas corpus ;;
    *) ;;
  esac
  # Corpus files fuzz targets compile in.
  case ${path} in
    tests/corpus/edit/fox.ttf) select_areas fuzz fuzz-edit fuzz-replace ;;
    tests/corpus/render/font-cff.cff) select_areas fuzz fuzz-2 ;;
    tests/corpus/render/font-truetype.ttf) select_areas fuzz ;;
    tests/corpus/render/image-grey-alpha.png) select_areas fuzz fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 ;;
    *) ;;
  esac
  # As the website's tests name the files they open: "DIRECTORY", "NAME".
  case ${path} in
    tests/corpus/*/* | tests/corpus-generators/*)
      directory=${path%/*}
      printf '"%s", "%s"\n' "${directory##*/}" "${path##*/}" >>"${tmp}/named"
      ;;
    *) ;;
  esac
  case ${path} in
    README.md) select_areas ci-dependencies dependencies website-dependencies ;;
    website/package.json) select_areas website website-dependencies ;;
    website/pnpm-lock.yaml) select_areas website website-advisories website-dependencies ;;
    website/src/docs/*)
      select_areas website
      select_docs
      ;;
    # ci-areas checks that the files they open select them.
    website/tests/*) select_areas ci-areas website ;;
    website/*) select_areas website ;;
    ruff.toml) select_areas docs-python ;;
    *.md | ci/bundled_data.py) ;;
    ci/licenses.sh | LICENSES/* | REUSE.toml) select_areas ci-licenses ;;
    ci/dependencies.sh) select_areas ci-dependencies dependencies ;;
    ci/python-dependencies.py) select_areas ci-python-dependencies dependencies ;;
    ci/website-dependencies.py) select_areas ci-website-dependencies website-dependencies ;;
    ci/check/corpus.sh) select_areas ci-areas ci-corpus ci-deploy corpus ;;
    ci/check/website-dependencies.sh) select_areas ci-areas ci-deploy ci-website-dependencies website-dependencies ;;
    ci/wasm-package.sh)
      select_areas docs-javascript website
      select_javascript
      ;;
    ci/notices.py)
      select_areas ci-notices docs-javascript docs-python python website
      select_javascript
      ;;
    ci/javascript-package.sh)
      select_areas docs-javascript
      select_javascript
      ;;
    ci/docs.py)
      select_areas ci-docs
      select_docs
      ;;
    ci/workflows.sh) select_areas ci-workflows workflows ;;
    ci/release.py) select_areas ci-release ;;
    ci/digests.py) select_areas ci-digests ;;
    ci/unit.py)
      select_areas python
      list_areas
      selected=${selected}$(grep '^ci-' "${tmp}/every")${nl}
      ;;
    ci/newest.sh) select_areas ci-deploy ;;
    ci/pypi.py) select_areas ci-pypi ;;
    ci/mypy.sh) select_areas corpus docs-python python ;;
    ci/memory-tests.sh)
      select_areas ci-memory-tests
      select_memory
      ;;
    ci/shellcheck.sh) select_areas shell workflows ;;
    ci/fuzz.sh)
      select_fuzz
      select_areas ci-fuzz
      ;;
    ci/fuzz-areas.txt)
      select_fuzz
      select_areas ci-areas ci-deploy
      ;;
    ci/lints.sh) select_areas core fuzz javascript memory python ;;
    clippy.toml)
      select_areas docs-rust fuzz javascript memory python
      select_core
      ;;
    # The area map, its areas and what every area runs.
    ci/areas.sh | ci/check.sh | ci/lib.sh | ci/setup.sh | .github/workflows/ci.yml) select_every ;;
    # ci-areas checks the area list they make; ci-deploy reads it.
    ci/check/*.sh)
      select_areas ci-areas ci-deploy
      if [ -f "${path}" ]; then
        path=${path#ci/check/}
        select_areas "${path%.sh}"
      fi
      ;;
    tests/ci/test_*.py)
      select_areas ci-areas
      if [ -f "${path}" ]; then
        path=${path#tests/ci/test_}
        name=$(printf '%s' "${path%.py}" | tr _ -)
        select_areas "ci-${name}"
      fi
      ;;
    Cargo.lock)
      select_areas advisories audits ci-dependencies dependencies dependency-licenses python website
      select_core
      select_memory
      select_javascript
      select_docs
      select_fuzz
      ;;
    deny.toml) select_areas advisories dependencies dependency-licenses tool-dependencies website-dependencies ;;
    ci/tools/*) select_areas tool-dependencies ;;
    supply-chain/*) select_areas audits ;;
    bindings/javascript/Cargo.toml | bindings/javascript/package.json | bindings/javascript/tsconfig.json | bindings/javascript/lib/* | bindings/javascript/node.d.ts | bindings/javascript/src/*)
      select_areas docs-javascript website
      select_javascript
      ;;
    bindings/javascript/tests/chrome.mts | bindings/javascript/tests/reporter.mts)
      select_areas website
      select_javascript
      ;;
    bindings/javascript/.prettierrc.json)
      select_areas docs-javascript
      select_javascript
      ;;
    bindings/javascript/*)
      select_javascript
      ;;
    bindings/python/requirements-dev.txt) select_areas dependencies docs-python python ;;
    bindings/python/tests/*) select_areas python ;;
    bindings/python/*) select_areas docs-python python ;;
    LICENSE)
      select_areas python website
      select_javascript
      ;;
    # The corpus generators the Python tests import.
    tests/corpus-generators/pdf.py | tests/corpus-generators/security.py | tests/corpus-generators/signatures.py | \
      tests/corpus-generators/xref.py)
      select_areas python
      ;;
    tests/ci/* | tests/corpus-generators/*) ;;
    core/tests/conformance/inflate.rs | core/tests/support/syntax.rs)
      select_areas fuzz fuzz-redact
      select_core
      ;;
    core/tests/support/pdf.rs)
      select_core
      select_memory
      ;;
    core/tests/* | tests/unicode/*) select_core ;;
    tests/memory/*) select_memory ;;
    core/*)
      select_areas python website
      select_core
      select_memory
      select_javascript
      select_docs
      select_fuzz
      ;;
    tests/corpus/*)
      select_areas python
      select_core
      select_memory
      select_javascript
      printf '0 %s\n' "${path#tests/corpus/}" >>"${tmp}/corpus"
      # A file the examples read.
      if grep -qF "\"${path#tests/corpus/}\"" ci/docs.py; then select_docs; fi
      ;;
    .cargo/*)
      select_areas audits dependency-licenses python website
      select_core
      select_memory
      select_javascript
      select_docs
      select_fuzz
      ;;
    tests/* | ci/*)
      select_areas python
      select_core
      select_memory
      select_javascript
      ;;
    fuzz/*) select_fuzz ;;
    # Need no area but those above.
    .architecture-decisions/* | .claude/* | .claude-plugin/* | .github/* | assets/* | .gitattributes | .gitignore | \
      .mcp.json | favicon.ico) ;;
    # Unknown: every area.
    */*) select_every ;;
    *.toml)
      select_areas python website
      select_core
      select_memory
      select_javascript
      select_docs
      select_fuzz
      ;;
    *) select_every ;;
  esac
done
if grep -qFf "${tmp}/named" website/tests/*.mts; then select_areas website; fi
awk '!/^#/ && NF { print $1, $2 }' ci/fuzz-areas.txt >"${tmp}/sets"
while read -r a seeds; do
  seeded "${seeds}" <"${tmp}/corpus" >"${tmp}/held"
  if [ -s "${tmp}/held" ]; then select_areas "${a}"; fi
done <"${tmp}/sets"
# Native and WebAssembly save digests meet in CI.
case ${nl}${selected} in
  *"${nl}core${nl}"* | *"${nl}javascript-node${nl}"*) select_areas core javascript-node ;;
  *) ;;
esac
: >"${tmp}/skipped"
case ${1-} in
  pull_request | push)
    awk '$0 == "# nightly" { a = FILENAME; gsub(/^.*\/|\.sh$/, "", a); print a }' ci/check/*.sh >"${tmp}/skipped"
    ;;
  *) ;;
esac
printf '%s' "${selected}" >"${tmp}/selected"
awk 'FILENAME == ARGV[1] { skipped[$0]; next } NF && !($0 in skipped)' "${tmp}/skipped" "${tmp}/selected" | LC_ALL=C sort -u
