#!/bin/sh
# Changed paths on stdin, one per line; prints the areas to run, sorted.
set -eu

nl='
'
selected=
areas='advisories audits core corpus dependencies dependency-licenses fuzz fuzz-files fuzz-fonts fuzz-redact fuzz-render
  fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 fuzz-shading fuzz-structure hook javascript javascript-main-thread
  javascript-node javascript-worker licenses memory memory-pages mods python ruff shell website website-advisories
  website-dependencies workflows'
# Selects the areas $1 and on.
select_areas() {
  for a; do selected=${selected}${a}${nl}; done
}
while IFS= read -r path || [ -n "${path}" ]; do
  select_areas licenses
  case ${path} in
    .github/workflows/*) select_areas workflows ;;
    .claude/skills/build/hook.sh | .claude/skills/build/hook.test.sh) select_areas hook ;;
    .claude/mods/*) select_areas mods ;;
    Cargo.toml | core/Cargo.toml | bindings/javascript/Cargo.toml)
      select_areas audits dependencies dependency-licenses website
      ;;
    */Cargo.toml) select_areas audits dependencies dependency-licenses ;;
    *) ;;
  esac
  case ${path} in
    *.py | *.pyi | ci/licenses.sh | ruff.toml) select_areas ruff ;;
    *) ;;
  esac
  case ${path} in
    *.sh) select_areas shell ;;
    *) ;;
  esac
  case ${path} in
    bindings/python/requirements-dev.txt | tests/corpus-generators/* | tests/corpus/optimize/gray-mesh-* | \
      tests/corpus/optimize/gray-fn-* | tests/corpus/redact/* | tests/corpus/render/bundled-* | \
      tests/corpus/page-count/xref-stream-index-overlap.pdf | \
      tests/corpus/objects/header-malformed.pdf | tests/corpus/objects/object-stream-member-malformed.pdf | \
      tests/corpus/repair/rebuilt-malformed.pdf | tests/corpus/page-count/xref-subsection-past-u32.pdf | \
      tests/corpus/streams/length-in-object-stream.pdf | tests/corpus/header/*-before-eol.pdf | \
      tests/corpus/objects/xref-entries-*.pdf | tests/corpus/objects/xref-subsections-overlap.pdf | \
      tests/corpus/encryption/r3-rc4-128-signature.pdf | tests/corpus/encryption/r4-aes-128-long.pdf | \
      tests/corpus/encryption/r4-crypt-filter-*.pdf | tests/corpus/encryption/r6-aes-256*.pdf)
      select_areas corpus
      ;;
    *) ;;
  esac
  case ${path} in
    README.md) select_areas dependencies website-dependencies ;;
    website/package.json) select_areas website website-dependencies ;;
    website/pnpm-lock.yaml) select_areas website website-advisories website-dependencies ;;
    website/*) select_areas website ;;
    *.md | REUSE.toml | ci/licenses.sh | ci/areas.sh | ci/bundled_data.py | ruff.toml) ;;
    ci/dependencies.sh) select_areas dependencies ;;
    ci/website-dependencies.py) select_areas website-dependencies ;;
    ci/wasm-package.sh) select_areas javascript javascript-main-thread javascript-node javascript-worker website ;;
    ci/notices.py) select_areas javascript javascript-main-thread javascript-node javascript-worker python website ;;
    ci/javascript-package.sh) select_areas javascript javascript-main-thread javascript-node javascript-worker ;;
    ci/workflows.sh) select_areas workflows ;;
    ci/mypy.sh) select_areas corpus python ;;
    ci/shellcheck.sh) select_areas shell workflows ;;
    ci/fuzz.sh)
      select_areas fuzz fuzz-fonts fuzz-files fuzz-structure fuzz-redact fuzz-render fuzz-shading fuzz-save fuzz-save-2 \
        fuzz-save-3 fuzz-save-4
      ;;
    ci/lints.sh) select_areas core fuzz javascript memory python ;;
    ci/check.sh | ci/setup.sh | .github/workflows/ci.yml)
      for a in ${areas}; do select_areas "${a}"; done
      ;;
    ci/check/fuzz-save.sh) select_areas fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 ;;
    ci/check/*.sh)
      path=${path#ci/check/}
      for a in ${areas}; do
        if [ "${a}" = "${path%.sh}" ]; then select_areas "${a}"; fi
      done
      ;;
    Cargo.lock)
      select_areas advisories audits core memory memory-pages dependencies dependency-licenses fuzz fuzz-fonts \
        fuzz-files fuzz-structure fuzz-redact fuzz-render fuzz-shading fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 \
        javascript javascript-main-thread javascript-node javascript-worker python website
      ;;
    deny.toml) select_areas advisories dependency-licenses website-dependencies ;;
    supply-chain/*) select_areas audits ;;
    bindings/javascript/Cargo.toml | bindings/javascript/package.json | bindings/javascript/tsconfig.json | bindings/javascript/lib/* | bindings/javascript/node.d.ts | bindings/javascript/src/* | bindings/javascript/tests/api.mts | bindings/javascript/tests/harness.mts)
      select_areas javascript javascript-main-thread javascript-node javascript-worker website
      ;;
    bindings/javascript/*) select_areas javascript javascript-main-thread javascript-node javascript-worker ;;
    bindings/python/*) select_areas python ;;
    LICENSE) select_areas javascript javascript-main-thread javascript-node javascript-worker python website ;;
    tests/ci/test_notices.py) select_areas python ;;
    tests/ci/* | tests/corpus-generators/*) ;;
    tests/corpus/render/*.png | tests/corpus/render/*.jpg)
      select_areas core memory memory-pages fuzz fuzz-fonts fuzz-files fuzz-structure fuzz-redact fuzz-render \
        fuzz-shading javascript javascript-main-thread javascript-node javascript-worker python
      ;;
    tests/corpus/render/*)
      select_areas core memory memory-pages fuzz fuzz-fonts fuzz-redact fuzz-render fuzz-shading javascript \
        javascript-main-thread javascript-node javascript-worker python
      ;;
    core/tests/conformance/inflate.rs) select_areas core fuzz fuzz-redact ;;
    core/tests/*) select_areas core ;;
    tests/memory/*) select_areas memory memory-pages ;;
    core/*)
      select_areas core memory memory-pages fuzz fuzz-fonts fuzz-files fuzz-structure fuzz-redact fuzz-render \
        fuzz-shading fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 javascript javascript-main-thread javascript-node \
        javascript-worker python website
      ;;
    tests/corpus/*)
      select_areas core memory memory-pages fuzz fuzz-fonts fuzz-files fuzz-structure fuzz-redact fuzz-render \
        fuzz-shading fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 javascript javascript-main-thread javascript-node \
        javascript-worker python
      ;;
    .cargo/*)
      select_areas audits core memory memory-pages dependency-licenses fuzz fuzz-fonts fuzz-files fuzz-structure \
        fuzz-redact fuzz-render fuzz-shading fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 javascript \
        javascript-main-thread javascript-node javascript-worker python website
      ;;
    tests/* | ci/*)
      select_areas core memory memory-pages javascript javascript-main-thread javascript-node javascript-worker python
      ;;
    fuzz/*)
      select_areas fuzz fuzz-fonts fuzz-files fuzz-structure fuzz-redact fuzz-render fuzz-shading fuzz-save fuzz-save-2 \
        fuzz-save-3 fuzz-save-4
      ;;
    */*) ;;
    *.toml)
      select_areas core memory memory-pages fuzz fuzz-fonts fuzz-files fuzz-structure fuzz-redact fuzz-render \
        fuzz-shading fuzz-save fuzz-save-2 fuzz-save-3 fuzz-save-4 javascript javascript-main-thread javascript-node \
        javascript-worker python website
      ;;
    *) ;;
  esac
done
printf '%s' "${selected}" | LC_ALL=C sort -u
