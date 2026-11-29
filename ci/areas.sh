#!/bin/sh
# Changed paths on stdin, one per line; prints the areas to run, sorted.
set -eu

nl='
'
selected=
areas='advisories audits core dependencies dependency-licenses fuzz fuzz-files hook javascript licenses mods python ruff shell workflows'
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
    Cargo.toml | */Cargo.toml) select_areas audits dependencies dependency-licenses ;;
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
    README.md) select_areas dependencies ;;
    *.md | REUSE.toml | ci/licenses.sh | ci/areas.sh | ruff.toml) ;;
    ci/dependencies.sh) select_areas dependencies ;;
    ci/workflows.sh) select_areas workflows ;;
    ci/shellcheck.sh) select_areas shell workflows ;;
    ci/fuzz.sh) select_areas fuzz fuzz-files ;;
    ci/lints.sh) select_areas core javascript python ;;
    ci/check.sh | .github/workflows/ci.yml)
      for a in ${areas}; do select_areas "${a}"; done
      ;;
    ci/check/*.sh)
      path=${path#ci/check/}
      for a in ${areas}; do
        if [ "${a}" = "${path%.sh}" ]; then select_areas "${a}"; fi
      done
      ;;
    Cargo.lock) select_areas advisories audits core dependencies dependency-licenses fuzz fuzz-files javascript python ;;
    ci/setup.sh) select_areas advisories audits dependencies dependency-licenses fuzz fuzz-files javascript ;;
    deny.toml) select_areas advisories dependency-licenses ;;
    supply-chain/*) select_areas audits ;;
    bindings/javascript/*) select_areas javascript ;;
    bindings/python/*) select_areas python ;;
    LICENSE) select_areas javascript python ;;
    tests/ci/*) ;;
    tests/corpus/render/*.png | tests/corpus/render/*.jpg) select_areas core fuzz fuzz-files javascript python ;;
    tests/corpus/render/*) select_areas core fuzz javascript python ;;
    core/tests/* | tests/memory/*) select_areas core ;;
    core/* | tests/corpus/*) select_areas core fuzz fuzz-files javascript python ;;
    .cargo/*) select_areas audits core dependency-licenses fuzz fuzz-files javascript python ;;
    tests/* | ci/*) select_areas core javascript python ;;
    fuzz/*) select_areas fuzz fuzz-files ;;
    */*) ;;
    *.toml) select_areas core fuzz fuzz-files javascript python ;;
    *) ;;
  esac
done
printf '%s' "${selected}" | LC_ALL=C sort -u
