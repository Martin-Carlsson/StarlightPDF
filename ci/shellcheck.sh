#!/bin/sh
# Writes the pinned shellcheck, run with every check on, to $1/shellcheck. The standard shell linter (GPL-3.0); CI only runs it.
set -eu
os=$(uname -s)
machine=$(uname -m)
case "${os}-${machine}" in
  Linux-x86_64) target=linux.x86_64 sum=8c3be12b05d5c177a04c29e3c78ce89ac86f1595681cab149b65b97c4e227198 ;;
  Darwin-arm64) target=darwin.aarch64 sum=56affdd8de5527894dca6dc3d7e0a99a873b0f004d7aabc30ae407d3f48b0a79 ;;
  *)
    echo "no shellcheck for ${os} ${machine}" >&2
    exit 1
    ;;
esac
dir='shellcheck-v0.11.0'
archive=${dir}.${target}.tar.xz
curl -fsSL -o "${1}/${archive}" "https://github.com/koalaman/shellcheck/releases/download/v0.11.0/${archive}"
printf '%s  %s\n' "${sum}" "${1}/${archive}" | shasum -a 256 -c -
tar -xJf "${1}/${archive}" -C "${1}" "${dir}/shellcheck"
# Every check on, and no rc file to turn one off.
printf '#!/bin/sh\nSHELLCHECK_OPTS="--norc --enable=all --severity=style" exec "%s/%s/shellcheck" "$@"\n' "${1}" "${dir}" >"${1}/shellcheck"
chmod +x "${1}/shellcheck"
