#!/bin/sh
# Installs the tools and fetches the data of the given CI areas, or of every area, so their checks need no network; CI runs this too.
set -eu
cd "$(dirname "$0")/.."
# shellcheck source=ci/lib.sh
. ci/lib.sh
if [ "$#" = 0 ]; then
  for a in $(echo ci/check.sh | sh ci/areas.sh); do set -- "$@" "${a}"; done
fi
os=$(uname -s)
machine=$(uname -m)
case "${os}-${machine}" in
  Linux-x86_64) platform=linux ;;
  Darwin-arm64) platform=mac ;;
  MINGW*-x86_64 | MSYS*-x86_64) platform=windows ;;
  *) platform= ;;
esac
bin=${CARGO_HOME:-${HOME}/.cargo}/bin
if command -v cygpath >/dev/null 2>&1; then bin=$(cygpath -u "${bin}"); fi
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT

# Fails unless file $1 has SHA-256 $2.
verify() {
  if command -v sha256sum >/dev/null 2>&1; then
    printf '%s  %s\n' "$2" "$1" | sha256sum -c -
  else
    printf '%s  %s\n' "$2" "$1" | shasum -a 256 -c -
  fi
}

# Moves the files of release archive $2, "path-under-github.com SHA-256", but documents, into directory $1.
unpack() {
  path=${2%% *}
  archive=${tmp}/${path##*/}
  curl -fsSL -o "${archive}" "https://github.com/${path}"
  verify "${archive}" "${2#* }"
  mkdir -p "${archive}.d"
  case ${archive} in
    *.zip) unzip -q "${archive}" -d "${archive}.d" ;;
    *) tar -xf "${archive}" -C "${archive}.d" ;;
  esac
  mkdir -p "$1"
  find "${archive}.d" -type f ! -name '*.md' ! -name 'LICENSE*' -exec mv {} "$1" ';'
}

# Unpacks crate@version $1 from crates.io, checked as cargo checks it, into target/tools/NAME-VERSION, a workspace of
# its own, with ci/tools/NAME/Cargo.lock, and fetches the crates that locks.
crate() {
  name=${1%@*}
  version=${1#*@}
  # The crates.io index path of the name.
  case ${#name} in
    1 | 2) index=${#name}/${name} ;;
    3) index=3/$(echo "${name}" | cut -c1)/${name} ;;
    *) index=$(echo "${name}" | sed 's|^\(..\)\(..\).*|\1/\2/&|') ;;
  esac
  sum=$(curl -fsSL "https://index.crates.io/${index}" | grep -F "\"vers\":\"${version}\"," |
    sed -n 's/.*"cksum":"\([0-9a-f]*\)".*/\1/p')
  dir=target/tools/${name}-${version}
  mkdir -p target/tools
  curl -fsSL -o "${dir}.crate" "https://static.crates.io/crates/${name}/${name}-${version}.crate"
  verify "${dir}.crate" "${sum:?no ${1} on crates.io}"
  rm -rf "${dir}"
  tar -xzf "${dir}.crate" -C target/tools
  printf '\n[workspace]\n' >>"${dir}/Cargo.toml"
  cp "ci/tools/${name}/Cargo.lock" "${dir}/Cargo.lock"
  cargo fetch --locked --manifest-path "${dir}/Cargo.toml"
}

# Builds and installs crate@version $1 from ci/tools/NAME/Cargo.lock.
build() {
  crate "$1"
  cargo install --locked --path "target/tools/${1%@*}-${1#*@}"
}

# Installs crate@version $1: on Linux, macOS or Windows from its release archive, $2 to $4 as for unpack, in seconds
# where building takes CI minutes; elsewhere built.
fetch() {
  case ${platform} in
    linux) unpack "${bin}" "$2" ;;
    mac) unpack "${bin}" "$3" ;;
    windows) unpack "${bin}" "$4" ;;
    *) build "$1" ;;
  esac
}

# Installs tool $1, not a crate, into target/bin from its Linux $2 or macOS $3 release archive, as for unpack.
tool() {
  case ${platform} in
    linux) unpack target/bin "$2" ;;
    mac) unpack target/bin "$3" ;;
    *)
      echo "no $1 for ${os} ${machine}" >&2
      exit 1
      ;;
  esac
}

# Runs the first Python at 3.11 or newer with arguments $@.
py() {
  "$(python_311)" "$@"
}

# The wheels of bindings/python/requirements-dev.txt, for pip install --no-index.
wheels() {
  py -m pip download -q -d target/python --require-hashes --only-binary :all: -r bindings/python/requirements-dev.txt
}

# Every npm package, by exact version, a check runs with npx --offline.
npx_cache() {
  for p; do npx -y -p "${p}" -c "exit 0" </dev/null; done
}

for area; do
  # A fuzz area of ci/fuzz-areas.txt sets up as fuzz.
  if awk -v a="${area}" '$1 == a { found = 1 } END { exit !found }' ci/fuzz-areas.txt; then area=fuzz; fi
  case ${area} in
    advisories | audits | ci-notices | core | dependencies | dependency-licenses | fuzz | javascript | javascript-* | \
      memory | memory-pages | python | tool-dependencies | website)
      # rust-toolchain.toml's.
      rustup toolchain install --no-self-update
      cargo fetch --locked
      ;;
    *) ;;
  esac
  case ${area} in
    advisories | dependency-licenses | tool-dependencies)
      fetch cargo-deny@0.22.3 \
        'EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-unknown-linux-musl.tar.gz f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c' \
        'EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-aarch64-apple-darwin.tar.gz be9bf38764d7b87998a27cd1897e507161bd6ac18fca12609cb292b6853ba4c9' \
        'EmbarkStudios/cargo-deny/releases/download/0.22.3/cargo-deny-0.22.3-x86_64-pc-windows-msvc.tar.gz 244ce1116e926a0c16dec32fffcaac92f6580c14768c8609c3be6861291d724c'
      # The advisory database, refreshed.
      case ${area} in
        advisories) cargo deny --locked fetch db ;;
        tool-dependencies)
          cargo deny --locked fetch db
          tool_crates | while read -r _ name version; do crate "${name}@${version}" </dev/null; done
          ;;
        *) ;;
      esac
      ;;
    audits)
      fetch cargo-vet@0.10.3 \
        'mozilla/cargo-vet/releases/download/v0.10.3/cargo-vet-x86_64-unknown-linux-gnu.tar.xz e83878b80913fbe43629c28768e14ab51f4e86a4ba8f9dd08cc25b8dbc503c19' \
        'mozilla/cargo-vet/releases/download/v0.10.3/cargo-vet-aarch64-apple-darwin.tar.xz a83f7d6f48a069890743ba61f7637660c8577f263efd64fee47e673632f0e423' \
        'mozilla/cargo-vet/releases/download/v0.10.3/cargo-vet-x86_64-pc-windows-msvc.zip 855fda4724dada8ba235aec7c0da7d3b28d1697c946627733143fe37444dd510'
      ;;
    dependencies)
      # This file's tool crates, which ci/dependencies.sh reads as it does the locked ones.
      tool_crates | while read -r _ name version; do cargo info "${name}@${version}" </dev/null >/dev/null; done
      py -I ci/python-dependencies.py fetch
      ;;
    fuzz)
      build cargo-fuzz@0.13.2
      # ci/fuzz.sh's nightly.
      nightly=$(sed -n "s/^nightly='\(.*\)'$/\1/p" ci/fuzz.sh)
      rustup toolchain install --no-self-update --profile minimal "${nightly:?}"
      ;;
    javascript | javascript-* | website)
      rustup target add wasm32-unknown-unknown
      fetch wasm-bindgen-cli@0.2.130 \
        'wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-unknown-linux-musl.tar.gz 9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f' \
        'wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-aarch64-apple-darwin.tar.gz b90ddb9357f584b1af897d58ad77e4cce2b48fc17e2a967bc249a87f72809444' \
        'wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-pc-windows-msvc.tar.gz 844d23f1b56097549b936dd2e0d561fadebc1e8c9e985d5068b6b919654104ad'
      # GitHub's Linux and Windows runners default to an older Node.js; their tool cache holds 24.
      if [ -n "${GITHUB_PATH-}" ] && ! node -e 'if (parseInt(process.versions.node, 10) < 24) process.exit(1)'; then
        cache=${RUNNER_TOOL_CACHE:?}
        if command -v cygpath >/dev/null 2>&1; then cache=$(cygpath -u "${cache}"); fi
        # The highest 24.x of any architecture, as "24.minor.patch dir" sorted by number.
        found=$(for dir in "${cache}"/node/24.*/*/bin "${cache}"/node/24.*/*; do
          if [ -f "${dir}/node" ] || [ -f "${dir}/node.exe" ]; then
            version=${dir#"${cache}/node/"}
            echo "${version%%/*} ${dir}"
          fi
        done | sort -t. -k2,2n -k3,3n | tail -n 1 | cut -d' ' -f2-)
        if [ -z "${found}" ]; then
          echo "no Node.js 24 in ${cache}/node" >&2
          exit 1
        fi
        # For this step too.
        PATH=${found}:${PATH}
        if command -v cygpath >/dev/null 2>&1; then found=$(cygpath -w "${found}"); fi
        echo "${found}" >>"${GITHUB_PATH}"
      fi
      npx_cache typescript@7.0.2
      case ${area} in
        javascript) npx_cache prettier@3.10.1 ;;
        website)
          npx_cache pnpm@12.23.0
          (cd website && npx --offline -y pnpm@12.23.0 install --frozen-lockfile)
          ;;
        *) ;;
      esac
      ;;
    mods) npx_cache prettier@3.10.1 ;;
    corpus | python) wheels ;;
    ruff)
      wheels
      tool ruff \
        'astral-sh/ruff/releases/download/0.17.5/ruff-x86_64-unknown-linux-gnu.tar.gz 7d261fc981a784668e19e9fa6ad437bfd95b67f2dc263fc1eab87d54d72fcc90' \
        'astral-sh/ruff/releases/download/0.17.5/ruff-aarch64-apple-darwin.tar.gz 4ffadabec5c5fee1ddb2eecac0787ffe6fa18c665b73da9258b84211f40c5829'
      ;;
    shell | workflows)
      tool shellcheck \
        'koalaman/shellcheck/releases/download/v0.11.0/shellcheck-v0.11.0.linux.x86_64.tar.xz 8c3be12b05d5c177a04c29e3c78ce89ac86f1595681cab149b65b97c4e227198' \
        'koalaman/shellcheck/releases/download/v0.11.0/shellcheck-v0.11.0.darwin.aarch64.tar.xz 56affdd8de5527894dca6dc3d7e0a99a873b0f004d7aabc30ae407d3f48b0a79'
      if [ "${area}" = workflows ]; then
        tool actionlint \
          'rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_linux_amd64.tar.gz 8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8' \
          'rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_darwin_arm64.tar.gz aba9ced2dee8d27fecca3dc7feb1a7f9a52caefa1eb46f3271ea66b6e0e6953f'
      fi
      ;;
    website-advisories)
      # pnpm audit has no offline mode: its report and status, refreshed, for the check.
      npx_cache pnpm@12.23.0
      mkdir -p target
      status=0
      (cd website && npx --offline -y pnpm@12.23.0 audit --audit-level low) >target/website-advisories.txt 2>&1 || status=$?
      echo "${status}" >target/website-advisories.status
      ;;
    website-dependencies) py -I ci/website-dependencies.py fetch ;;
    *) ;;
  esac
done
