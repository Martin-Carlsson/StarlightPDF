# shellcheck shell=sh
# Helpers for CI scripts, sourced from the repository root.

# Prints the first Python at 3.11 or newer.
python_311() {
  for p in python3 python; do
    if "${p}" -c 'import sys; sys.exit(sys.version_info < (3, 11))' >/dev/null 2>&1; then
      echo "${p}"
      return
    fi
  done
  echo 'Python 3.11 or newer not found' >&2
  exit 1
}

# Fails unless tool $1, a path or a command, is installed; ci/setup.sh installs it for area $2.
need() {
  case $1 in
    */*) if [ -x "$1" ]; then return; fi ;;
    *) if command -v "$1" >/dev/null 2>&1 || [ -x "${CARGO_HOME:-${HOME}/.cargo}/bin/$1" ]; then return; fi ;;
  esac
  echo "${1##*/} is missing: run sh ci/setup.sh $2" >&2
  exit 1
}

# Prints each line of stdin, "SIZE PATH" with PATH under tests/corpus, whose path a glob of seed set $1 of
# ci/fuzz-areas.txt matches.
seeded() {
  awk -v set="${1%:*}" '
    BEGIN {
      n = split(set, globs, ",")
      # Each glob as an anchored regular expression.
      for (i = 1; i <= n; i++) {
        re = "^"
        for (j = 1; j <= length(globs[i]); j++) {
          c = substr(globs[i], j, 1)
          if (c == "*") re = re ".*"
          else if (index("\\^$.[]|()+?{}", c)) re = re "\\" c
          else re = re c
        }
        globs[i] = re "$"
      }
    }
    {
      path = $0
      sub(/^[0-9]+ /, "", path)
      for (i = 1; i <= n; i++) if (path ~ globs[i]) { print; next }
    }'
}

# Fails unless Node.js is 24 or newer.
need_node_24() {
  node -e 'if (parseInt(process.versions.node, 10) < 24) process.exit(1)' || {
    echo 'Node.js 24 or newer not found' >&2
    exit 1
  }
}

# Prints "HOW NAME VERSION" for each crate ci/setup.sh installs: HOW is fetch, from a release archive its crate's own
# lockfile built, or build, from ci/tools/NAME/Cargo.lock.
tool_crates() {
  sed -nE 's/^ *(fetch|build) ([^ @]+)@([^ ]+).*/\1 \2 \3/p' ci/setup.sh
}
