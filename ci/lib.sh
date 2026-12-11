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

# Fails unless Node.js is 24 or newer.
need_node_24() {
  node -e 'if (parseInt(process.versions.node, 10) < 24) process.exit(1)' || {
    echo 'Node.js 24 or newer not found' >&2
    exit 1
  }
}
